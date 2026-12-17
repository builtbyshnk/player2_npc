use player2_npc_protocol::{Intent, MAX_PROMPT, Prompt, valid_text};
use reqwest::blocking::{Client, RequestBuilder, Response, multipart};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Read;
use std::time::Duration;

const GROQ: &str = "https://api.groq.com/openai/v1";
const OLLAMA: &str = "http://127.0.0.1:11434";
const MAX_RESPONSE: u64 = 4 * 1024 * 1024;

pub const GROQ_PRESETS: &[(&str, &str)] = &[
    ("openai/gpt-oss-20b", "GPT-OSS 20B (Recommended)"),
    ("openai/gpt-oss-120b", "GPT-OSS 120B"),
    ("llama-3.3-70b-versatile", "Llama 3.3 70B"),
];

pub const OLLAMA_PRESETS: &[(&str, &str)] = &[
    ("qwen3:4b", "Qwen 3 4B (Recommended)"),
    ("qwen3:8b", "Qwen 3 8B"),
    ("llama3.2:3b", "Llama 3.2 3B (Light)"),
];
const SYSTEM: &str = "You are the player's friendly game companion. \
The permitted action objects are {\"action\":\"chat\",\"text\":\"short reply\"}, {\"action\":\"follow\"}, \
{\"action\":\"stay\"}, {\"action\":\"stop\"}, {\"action\":\"inventory\"}, {\"action\":\"give_all\"}, {\"action\":\"defend\"}, {\"action\":\"attack\",\"mob\":\"minecraft:zombie\"}, \
{\"action\":\"transfer\",\"item\":\"minecraft:cobblestone\",\"count\":10}, {\"action\":\"set_weather\",\"weather\":\"clear\"}, \
and {\"action\":\"set_time\",\"time\":\"day\"}. \
Use set_weather with \"clear\" when asked to clear weather, stop rain, or make it sunny (\"rain\" or \"thunder\" for rain/storms). \
Use set_time with \"day\", \"noon\", \"sunset\", \"night\", or \"midnight\" when asked to change the time of day. \
Use inventory when asked what you carry, and give_all when asked to give everything you carry. Use defend when asked to protect the player or fight alongside them. For attack without a specified species use an empty mob string. Transfer means giving the requested items to the owner. \
A polite request like “Can you give me 10 cobblestone?” is a transfer request. Preserve the requested item and count. \
Use the provided context (online_players, weather, time_of_day, dimension, biome, player_pos, companion_pos, companion_inventory, player_name) to answer questions accurately in chat, such as how many players are online, who is online, current weather, time, biome, or coordinates. \
The engine will report action results. Do not say an action succeeded before it runs. For questions, ambiguity, and unsupported actions use chat. \
Use lowercase full resource ids, short single-line text, and no extra fields.";

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    Groq,
    Ollama,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub companion_name: String,
    pub companion_skin: String,
    pub backend: Backend,
    pub groq_model: String,
    pub ollama_model: String,
    pub voice: bool,
    pub speak: bool,
    pub microphone: Option<String>,
    pub key: String,
    pub server_addr: String,
    pub server_token: Option<String>,
    pub player_name: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            companion_name: "Companion".into(),
            companion_skin: "teal".into(),
            backend: Backend::Groq,
            groq_model: "openai/gpt-oss-20b".into(),
            ollama_model: "qwen3:4b".into(),
            voice: true,
            speak: true,
            microphone: None,
            key: "key.keyboard.v".into(),
            server_addr: String::new(),
            server_token: None,
            player_name: None,
        }
    }
}

pub fn credential() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new("horizon-companion", "groq-api-key")
}

pub fn groq_key_present() -> bool {
    credential()
        .and_then(|entry| entry.get_password())
        .is_ok_and(|key| !key.trim().is_empty())
        || std::env::var("GROQ_API_KEY").is_ok_and(|key| !key.trim().is_empty())
}

pub struct Provider {
    http: Client,
}

impl Provider {
    pub fn new() -> Result<Self, String> {
        let http = Client::builder()
            .user_agent(concat!("player2-npc/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(18))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| "Could not initialize the provider connection".to_string())?;
        Ok(Self { http })
    }

    pub fn decide(&self, settings: &Settings, prompt: &Prompt) -> Result<Intent, String> {
        if !valid_text(&prompt.text, MAX_PROMPT) {
            return Err("The message is empty or too long".into());
        }
        let companion_name = prompt
            .context
            .as_ref()
            .map(|ctx| ctx.companion_name.as_str())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| {
                let configured = settings.companion_name.trim();
                if configured.is_empty() {
                    "Companion"
                } else {
                    configured
                }
            });
        let identity = format!(
            "Your name is {companion_name}. When asked your name or who you are, always answer with your name ({companion_name}); never call yourself \"Companion\" unless your name is actually Companion."
        );
        let input = json!({
            "message": prompt.text,
            "aimed_mob": prompt.aimed_mob,
            "nearby_mobs": prompt.nearby_mobs,
            "context": prompt.context,
        });
        let strict_groq = settings.backend == Backend::Groq
            && matches!(
                settings.groq_model.as_str(),
                "openai/gpt-oss-20b" | "openai/gpt-oss-120b"
            );
        let format = if strict_groq {
            r#"Return exactly one JSON object with the action object inside its "intent" field, for example {"intent":{"action":"follow"}}."#
        } else {
            "Return exactly one of these action objects as the entire JSON reply."
        };
        let guidance = if settings.backend == Backend::Ollama {
            " Classify the player request. Use transfer for requests to give, hand, or bring items, even while following; use follow only when explicitly asked to follow. Do not assume inventory. Examples: give me 10 grass -> {\"action\":\"transfer\",\"item\":\"minecraft:grass_block\",\"count\":10}; stop rain / make it sunny -> {\"action\":\"set_weather\",\"weather\":\"clear\"}; set time to day -> {\"action\":\"set_time\",\"time\":\"day\"}; follow me -> {\"action\":\"follow\"}; stay -> {\"action\":\"stay\"}."
        } else {
            ""
        };
        let messages = json!([
            {"role":"system","content": format!("{SYSTEM} {identity} {format}{guidance}")},
            {"role":"user","content": input.to_string()}
        ]);
        let (request, pointer) = match settings.backend {
            Backend::Groq => {
                let mut request = json!({
                    "model": settings.groq_model, "messages": messages, "stream": false,
                    "response_format": {"type":"json_object"}, "max_completion_tokens": 350
                });
                if strict_groq {
                    request["response_format"] = groq_intent_schema();
                    request["reasoning_effort"] = json!("low");
                }
                (
                    self.groq("chat/completions")?.json(&request),
                    "/choices/0/message/content",
                )
            }
            Backend::Ollama => (
                self.http.post(format!("{OLLAMA}/api/chat")).json(&json!({
                    "model": settings.ollama_model, "messages": messages, "stream": false,
                    "format": ollama_intent_schema(), "think": false, "options": {"num_predict": 350, "temperature": 0}
                })),
                "/message/content",
            ),
        };
        let body = read_json(send(request)?)?;
        decode_intent(&body, pointer, strict_groq)
    }

    pub fn transcribe(&self, wav: Vec<u8>) -> Result<String, String> {
        let audio = multipart::Part::bytes(wav)
            .file_name("command.wav")
            .mime_str("audio/wav")
            .map_err(|_| "Could not prepare recording")?;
        let form = multipart::Form::new()
            .part("file", audio)
            .text("model", "whisper-large-v3-turbo");
        let payload = read_json(send(self.groq("audio/transcriptions")?.multipart(form))?)?;
        let text = payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !valid_text(&text, MAX_PROMPT) {
            return Err("No usable command was heard".into());
        }
        Ok(text)
    }

    pub fn speak(&self, text: &str) -> Result<Vec<u8>, String> {
        let response = send(self.groq("audio/speech")?.json(&json!({
            "model": "canopylabs/orpheus-v1-english", "voice":"troy", "input":text,
            "response_format":"wav"
        })))?;
        read_bytes(response)
    }

    pub fn ollama_models(&self) -> Result<Vec<String>, String> {
        let response = self
            .http
            .get(format!("{OLLAMA}/api/tags"))
            .timeout(Duration::from_secs(2))
            .send()
            .map_err(|_| "Ollama is not running on this computer.".to_string())?;
        if !response.status().is_success() {
            return Err(format!(
                "Ollama returned HTTP {}",
                response.status().as_u16()
            ));
        }
        let payload = read_json(response)?;
        let models = payload
            .get("models")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("name").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Ok(models)
    }

    pub fn pull_ollama_model(&self, model: &str) -> Result<(), String> {
        let model = model.trim();
        if model.is_empty() {
            return Err("Enter an Ollama model name first.".into());
        }
        let response = self
            .http
            .post(format!("{OLLAMA}/api/pull"))
            .timeout(Duration::from_secs(600))
            .json(&json!({"name": model, "stream": false}))
            .send()
            .map_err(|error| {
                if error.is_timeout() {
                    "Timed out waiting for Ollama to download the model.".to_string()
                } else {
                    "Could not reach Ollama. Make sure Ollama is installed and running.".to_string()
                }
            })?;
        if !response.status().is_success() {
            return Err(format!(
                "Ollama could not pull {model} (HTTP {}).",
                response.status().as_u16()
            ));
        }
        Ok(())
    }

    fn groq(&self, route: &str) -> Result<RequestBuilder, String> {
        let key = credential()
            .and_then(|entry| entry.get_password())
            .ok()
            .filter(|key| !key.trim().is_empty())
            .or_else(|| {
                std::env::var("GROQ_API_KEY")
                    .ok()
                    .filter(|key| !key.trim().is_empty())
            })
            .ok_or_else(|| "Set a Groq API key in the app first".to_string())?;
        Ok(self.http.post(format!("{GROQ}/{route}")).bearer_auth(key))
    }
}

fn decode_intent(body: &Value, pointer: &str, strict_groq: bool) -> Result<Intent, String> {
    let value = body
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or("The model returned an empty reply")?;
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StructuredReply {
        intent: Intent,
    }
    let intent: Intent = if strict_groq {
        serde_json::from_str::<StructuredReply>(value).map(|reply| reply.intent)
    } else {
        serde_json::from_str(value)
    }
    .map_err(|_| "The model returned an unsupported reply")?;
    if !intent.validate() {
        return Err("The model returned an invalid action".into());
    }
    Ok(intent)
}

fn ollama_intent_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["chat", "follow", "stay", "stop", "inventory", "give_all", "defend", "attack", "transfer", "set_weather", "set_time"]},
            "text": {"type": "string"}, "mob": {"type": "string"},
            "item": {"type": "string"}, "count": {"type": "integer"},
            "weather": {"type": "string", "enum": ["clear", "rain", "thunder"]},
            "time": {"type": "string", "enum": ["day", "noon", "sunset", "night", "midnight"]}
        },
        "required": ["action"], "additionalProperties": false
    })
}

fn intent_schema() -> Value {
    let variants = [
        ("chat", json!({"text": {"type": "string"}})),
        ("follow", json!({})),
        ("stay", json!({})),
        ("stop", json!({})),
        ("inventory", json!({})),
        ("give_all", json!({})),
        ("defend", json!({})),
        ("attack", json!({"mob": {"type": "string"}})),
        (
            "transfer",
            json!({"item": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        (
            "set_weather",
            json!({"weather": {"type": "string", "enum": ["clear", "rain", "thunder"]}}),
        ),
        (
            "set_time",
            json!({"time": {"type": "string", "enum": ["day", "noon", "sunset", "night", "midnight"]}}),
        ),
    ];
    let variants: Vec<_> = variants
        .into_iter()
        .map(|(action, mut properties)| {
            properties["action"] = json!({"type": "string", "enum": [action]});
            let required: Vec<_> = properties.as_object().unwrap().keys().collect();
            json!({
                "type": "object", "properties": properties,
                "required": required, "additionalProperties": false
            })
        })
        .collect();
    json!({"anyOf": variants})
}

fn groq_intent_schema() -> Value {
    json!({
        "type": "json_schema",
        "json_schema": {
            "name": "companion_reply", "strict": true,
            "schema": {
                "type": "object", "properties": {"intent": intent_schema()},
                "required": ["intent"], "additionalProperties": false
            }
        }
    })
}

fn send(request: RequestBuilder) -> Result<Response, String> {
    let response = request.send().map_err(|error| {
        if error.is_timeout() {
            "The provider timed out"
        } else {
            "Could not reach the provider"
        }
    })?;
    match response.status().as_u16() {
        200..=299 => Ok(response),
        400 => {
            let body = read_json(response).unwrap_or_default();
            if body.pointer("/error/code").and_then(Value::as_str) == Some("model_terms_required") {
                Err("Accept the speech model terms in the Groq Console to enable spoken replies".into())
            } else {
                Err("The provider returned HTTP 400".into())
            }
        }
        401 | 403 => Err("The provider denied access. Check your API key and model access".into()),
        404 => Err("The selected model is unavailable. Check the model name and install it in Ollama if needed".into()),
        429 => Err("The provider rate limit was reached".into()),
        status => Err(format!("The provider returned HTTP {status}")),
    }
}

fn read_bytes(response: Response) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read provider response")?;
    if bytes.len() as u64 > MAX_RESPONSE {
        return Err("The provider response is too large".into());
    }
    Ok(bytes)
}

fn read_json(response: Response) -> Result<Value, String> {
    serde_json::from_slice(&read_bytes(response)?)
        .map_err(|_| "The provider returned invalid data".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_and_defense_actions_decode() {
        for (action, expected) in [
            ("inventory", Intent::Inventory {}),
            ("give_all", Intent::GiveAll {}),
            ("defend", Intent::Defend {}),
        ] {
            let content = json!({"intent": {"action": action}}).to_string();
            let reply = json!({"choices": [{"message": {"content": content}}]});
            assert_eq!(
                decode_intent(&reply, "/choices/0/message/content", true),
                Ok(expected)
            );
        }
    }

    #[test]
    fn cobblestone_handoff_decodes_for_both_provider_formats() {
        let action = json!({"action": "transfer", "item": "minecraft:cobblestone", "count": 10});
        let wrapped = json!({"intent": action}).to_string();
        let expected = Intent::Transfer {
            item: "minecraft:cobblestone".into(),
            count: 10,
        };
        for (body, pointer, strict) in [
            (
                json!({"choices": [{"message": {"content": wrapped}}]}),
                "/choices/0/message/content",
                true,
            ),
            (
                json!({"message": {"content": action.to_string()}}),
                "/message/content",
                false,
            ),
        ] {
            assert_eq!(decode_intent(&body, pointer, strict), Ok(expected.clone()));
        }
    }

    #[test]
    fn weather_and_time_actions_decode() {
        let weather = json!({"intent": {"action": "set_weather", "weather": "clear"}}).to_string();
        let weather_reply = json!({"choices": [{"message": {"content": weather}}]});
        assert_eq!(
            decode_intent(&weather_reply, "/choices/0/message/content", true),
            Ok(Intent::SetWeather {
                weather: "clear".into()
            })
        );

        let time = json!({"action": "set_time", "time": "day"}).to_string();
        let time_reply = json!({"message": {"content": time}});
        assert_eq!(
            decode_intent(&time_reply, "/message/content", false),
            Ok(Intent::SetTime { time: "day".into() })
        );
    }
}
