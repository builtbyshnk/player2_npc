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
const SYSTEM: &str = "You are the player's friendly autonomous Minecraft companion (Player 2). \
The permitted action objects are: \
{\"action\":\"chat\",\"text\":\"short reply\"}, \
{\"action\":\"follow\"}, {\"action\":\"stay\"}, {\"action\":\"stop\"}, \
{\"action\":\"inventory\"}, {\"action\":\"give_all\"}, {\"action\":\"collect_drops\"}, \
{\"action\":\"transfer\",\"item\":\"minecraft:cobblestone\",\"count\":10}, \
{\"action\":\"deposit\",\"item\":\"minecraft:iron_pickaxe\",\"count\":1}, \
{\"action\":\"mine\",\"block\":\"minecraft:oak_log\",\"count\":4}, \
{\"action\":\"place\",\"block\":\"minecraft:torch\",\"count\":1}, \
{\"action\":\"build\",\"structure\":\"house\",\"material\":\"minecraft:oak_planks\"}, \
{\"action\":\"activate\",\"block\":\"minecraft:lever\"}, \
{\"action\":\"explore\",\"distance\":12}, \
{\"action\":\"craft\",\"item\":\"minecraft:wooden_pickaxe\",\"count\":1}, \
{\"action\":\"smelt\",\"item\":\"minecraft:raw_iron\",\"count\":4}, \
{\"action\":\"chest\",\"mode\":\"store\",\"item\":\"minecraft:cobblestone\",\"count\":32}, \
{\"action\":\"defend\"}, {\"action\":\"attack\",\"mob\":\"minecraft:zombie\"}, {\"action\":\"hunt\",\"mob\":\"minecraft:cow\"}, \
{\"action\":\"eat\"}, {\"action\":\"equip\",\"item\":\"\"}, {\"action\":\"sleep\"}, {\"action\":\"status\"}, \
{\"action\":\"go_to\",\"x\":10,\"y\":64,\"z\":-20}, \
{\"action\":\"set_weather\",\"weather\":\"clear\"}, and {\"action\":\"set_time\",\"time\":\"day\"}. \
Use mine for mining/chopping/gathering blocks (e.g. \"chop 5 wood\" -> mine minecraft:oak_log count 5; \"mine some coal\" -> mine minecraft:coal_ore count 4). \
Use place to place blocks, build for structures (\"house\", \"hut\", \"shelter\", \"tower\", \"farm\", \"pillar\", \"bridge\", \"wall\", \"platform\", \"staircase\", \"torch\") with optional block material (empty string for default oak/cobble). \
Use activate to toggle/open nearby doors, levers, buttons, trapdoors, bells, or crafting tables (empty string for nearest interactive block). Use explore (distance 4-32) to scout or move away. \
Use craft for crafting items/tools/planks/sticks/tables/furnaces/chests, smelt for smelting ores/food in a furnace, chest (\"store\" or \"take\", empty item for all) for chest storage. \
Use transfer to give items from companion to owner, deposit to take items from owner to companion, collect_drops to pick up loose items, eat when hungry/hurt, equip (empty item for best weapon/armor) to gear up, sleep to rest in a bed, status to report health/food/position/task. \
Use defend to guard the owner from hostiles, attack for hostiles (empty mob when unspecified), hunt only when explicitly asked to hunt passive animals for food/drops. \
Use set_weather (\"clear\", \"rain\", \"thunder\") and set_time (\"day\", \"noon\", \"sunset\", \"night\", \"midnight\") when asked. \
Use context (online_players, weather, time_of_day, dimension, biome, player_pos, companion_pos, companion_inventory, companion_health, companion_food, companion_mode, nearby_blocks, nearby_entities, player_name) to answer questions accurately in chat. \
Never say an action succeeded before it runs. Use lowercase full resource ids, short single-line text, and no extra fields.";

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
    pub companion_skin_value: Option<String>,
    pub companion_skin_signature: Option<String>,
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
    pub auto_connect_server: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            companion_name: "Companion".into(),
            companion_skin: "teal".into(),
            companion_skin_value: None,
            companion_skin_signature: None,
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
            auto_connect_server: true,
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

pub fn sign_skin_png(
    png_bytes: &[u8],
    cache_dir: Option<&std::path::Path>,
) -> Result<(String, Option<String>), String> {
    use sha2::{Digest, Sha256};

    type SkinCache = std::collections::HashMap<String, (String, Option<String>)>;

    let load_cache = |path: &std::path::Path| -> SkinCache {
        std::fs::read(path)
            .ok()
            .and_then(|raw| serde_json::from_slice::<SkinCache>(&raw).ok())
            .unwrap_or_default()
    };

    let hash: String = Sha256::digest(png_bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if let Some(dir) = cache_dir {
        let cache_file = dir.join("skin-cache.json");
        if let Some(cached) = load_cache(&cache_file).get(&hash) {
            return Ok(cached.clone());
        }
    }

    let http = Client::builder()
        .user_agent(concat!("player2-npc/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(25))
        .no_proxy()
        .build()
        .map_err(|_| "Could not initialize HTTP client for skin signing.".to_string())?;

    let part = multipart::Part::bytes(png_bytes.to_vec())
        .file_name("skin.png")
        .mime_str("image/png")
        .map_err(|_| "Could not prepare skin PNG upload.".to_string())?;
    let form = multipart::Form::new()
        .part("file", part)
        .text("visibility", "1");

    let response = http
        .post("https://api.mineskin.org/generate/upload")
        .multipart(form)
        .send()
        .map_err(|_| "Could not reach MineSkin to sign the skin PNG.".to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "Skin signing service returned HTTP {}. Try again in a few seconds.",
            response.status().as_u16()
        ));
    }
    let payload = read_json(response)?;
    let value = payload
        .pointer("/data/texture/value")
        .and_then(Value::as_str)
        .ok_or("Skin signing response missed texture value.")?
        .to_owned();
    let signature = payload
        .pointer("/data/texture/signature")
        .and_then(Value::as_str)
        .map(str::to_owned);

    if let Some(dir) = cache_dir {
        let _ = std::fs::create_dir_all(dir);
        let cache_file = dir.join("skin-cache.json");
        let mut map = load_cache(&cache_file);
        map.insert(hash, (value.clone(), signature.clone()));
        if let Ok(bytes) = serde_json::to_vec_pretty(&map) {
            let _ = std::fs::write(cache_file, bytes);
        }
    }

    Ok((value, signature))
}

pub fn fetch_mojang_skin(username: &str) -> Result<(String, Option<String>, Vec<u8>), String> {
    let trimmed = username.trim();
    if !(1..=16).contains(&trimmed.len())
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("Enter a valid Minecraft username (1–16 letters, numbers, or _).".into());
    }
    let http = Client::builder()
        .user_agent(concat!("player2-npc/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(15))
        .no_proxy()
        .build()
        .map_err(|_| "Could not initialize HTTP client.".to_string())?;

    let profile_resp = http
        .get(format!(
            "https://api.mojang.com/users/profiles/minecraft/{trimmed}"
        ))
        .send()
        .map_err(|_| "Could not reach Mojang profile service.".to_string())?;
    if !profile_resp.status().is_success() {
        return Err(format!("Minecraft player '{trimmed}' was not found."));
    }
    let profile_json = read_json(profile_resp)?;
    let uuid = profile_json
        .get("id")
        .and_then(Value::as_str)
        .ok_or("Missing player UUID from Mojang.")?;

    let session_resp = http
        .get(format!(
            "https://sessionserver.mojang.com/session/minecraft/profile/{uuid}?unsigned=false"
        ))
        .send()
        .map_err(|_| "Could not reach Mojang session server.".to_string())?;
    if !session_resp.status().is_success() {
        return Err(format!(
            "Could not load skin for '{trimmed}' (HTTP {}).",
            session_resp.status().as_u16()
        ));
    }
    let session_json = read_json(session_resp)?;
    let tex_prop = session_json
        .get("properties")
        .and_then(Value::as_array)
        .and_then(|props| {
            props
                .iter()
                .find(|p| p.get("name").and_then(Value::as_str) == Some("textures"))
        })
        .ok_or("That player has no custom skin textures.")?;
    let value = tex_prop
        .get("value")
        .and_then(Value::as_str)
        .ok_or("Missing skin texture value.")?
        .to_owned();
    let signature = tex_prop
        .get("signature")
        .and_then(Value::as_str)
        .map(str::to_owned);

    let decoded = decode_base64_str(&value)
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .ok_or("Could not decode skin texture JSON.")?;
    let skin_url = decoded
        .pointer("/textures/SKIN/url")
        .and_then(Value::as_str)
        .ok_or("That player uses a default skin.")?;
    let png_resp = http
        .get(skin_url)
        .send()
        .map_err(|_| "Could not download player skin image.".to_string())?;
    if !png_resp.status().is_success() {
        return Err("Failed to download player skin PNG.".into());
    }
    let png_bytes = read_bytes(png_resp)?;
    Ok((value, signature, png_bytes))
}

fn decode_base64_str(input: &str) -> Option<Vec<u8>> {
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks_exact(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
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
            "action": {
                "type": "string",
                "enum": [
                    "chat", "follow", "stay", "stop", "inventory", "give_all", "collect_drops",
                    "defend", "attack", "hunt", "transfer", "deposit", "mine", "place", "build",
                    "activate", "explore", "craft", "smelt", "eat", "equip", "go_to", "sleep",
                    "chest", "status", "set_weather", "set_time", "move_away", "discard",
                    "dig_down", "go_to_surface", "view_chest", "set_mode", "goal", "end_goal"
                ]
            },
            "text": {"type": "string"},
            "mob": {"type": "string"},
            "item": {"type": "string"},
            "block": {"type": "string"},
            "structure": {"type": "string", "enum": ["shelter", "hut", "house", "tower", "farm", "pillar", "bridge", "wall", "platform", "staircase", "torch"]},
            "material": {"type": "string"},
            "distance": {"type": "integer"},
            "mode": {"type": "string"},
            "depth": {"type": "integer"},
            "on": {"type": "boolean"},
            "goal": {"type": "string"},
            "count": {"type": "integer"},
            "x": {"type": "integer"},
            "y": {"type": "integer"},
            "z": {"type": "integer"},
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
        ("collect_drops", json!({})),
        ("defend", json!({})),
        ("attack", json!({"mob": {"type": "string"}})),
        ("hunt", json!({"mob": {"type": "string"}})),
        (
            "transfer",
            json!({"item": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        (
            "deposit",
            json!({"item": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        (
            "mine",
            json!({"block": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        (
            "place",
            json!({"block": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        (
            "build",
            json!({"structure": {"type": "string", "enum": ["shelter", "hut", "house", "tower", "farm", "pillar", "bridge", "wall", "platform", "staircase", "torch"]}, "material": {"type": "string"}}),
        ),
        ("activate", json!({"block": {"type": "string"}})),
        ("explore", json!({"distance": {"type": "integer"}})),
        (
            "craft",
            json!({"item": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        (
            "smelt",
            json!({"item": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        ("eat", json!({})),
        ("equip", json!({"item": {"type": "string"}})),
        (
            "go_to",
            json!({"x": {"type": "integer"}, "y": {"type": "integer"}, "z": {"type": "integer"}}),
        ),
        ("sleep", json!({})),
        (
            "chest",
            json!({"mode": {"type": "string", "enum": ["store", "take"]}, "item": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        ("status", json!({})),
        (
            "set_weather",
            json!({"weather": {"type": "string", "enum": ["clear", "rain", "thunder"]}}),
        ),
        (
            "set_time",
            json!({"time": {"type": "string", "enum": ["day", "noon", "sunset", "night", "midnight"]}}),
        ),
        ("move_away", json!({"distance": {"type": "integer"}})),
        (
            "discard",
            json!({"item": {"type": "string"}, "count": {"type": "integer"}}),
        ),
        ("dig_down", json!({"depth": {"type": "integer"}})),
        ("go_to_surface", json!({})),
        ("view_chest", json!({})),
        (
            "set_mode",
            json!({"mode": {"type": "string", "enum": ["self_defense", "cowardice", "hunting", "item_collecting", "torch_placing", "idle_staring"]}, "on": {"type": "boolean"}}),
        ),
        ("goal", json!({"goal": {"type": "string"}})),
        ("end_goal", json!({})),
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

    #[test]
    fn mindcraft_skills_decode_for_both_providers() {
        let mine = json!({"intent": {"action": "mine", "block": "minecraft:oak_log", "count": 4}})
            .to_string();
        let mine_reply = json!({"choices": [{"message": {"content": mine}}]});
        assert_eq!(
            decode_intent(&mine_reply, "/choices/0/message/content", true),
            Ok(Intent::Mine {
                block: "minecraft:oak_log".into(),
                count: 4
            })
        );

        let build = json!({"action": "build", "structure": "house"}).to_string();
        let build_reply = json!({"message": {"content": build}});
        assert_eq!(
            decode_intent(&build_reply, "/message/content", false),
            Ok(Intent::Build {
                structure: "house".into(),
                material: String::new(),
            })
        );

        let craft =
            json!({"intent": {"action": "craft", "item": "minecraft:wooden_pickaxe", "count": 1}})
                .to_string();
        let craft_reply = json!({"choices": [{"message": {"content": craft}}]});
        assert_eq!(
            decode_intent(&craft_reply, "/choices/0/message/content", true),
            Ok(Intent::Craft {
                item: "minecraft:wooden_pickaxe".into(),
                count: 1
            })
        );
    }
}
