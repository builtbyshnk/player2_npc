use serde::{Deserialize, Serialize};
use std::env;
use std::io::{self, Read, Write};
use std::path::PathBuf;

pub const VERSION: u8 = 2;
pub const DEFAULT_SERVER_BRIDGE_PORT: u16 = 25575;
pub const MAX_FRAME: usize = 16 * 1024;
pub const MAX_PROMPT: usize = 512;
pub const MAX_REPLY: usize = 512;
pub const MAX_COUNT: u16 = 1728;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Intent {
    Chat { text: String },
    Follow {},
    Stay {},
    Stop {},
    Inventory {},
    GiveAll {},
    Defend {},
    Attack { mob: String },
    Transfer { item: String, count: u16 },
    SetWeather { weather: String },
    SetTime { time: String },
}

impl Intent {
    pub fn validate(&self) -> bool {
        match self {
            Self::Chat { text } => valid_text(text, MAX_REPLY),
            Self::Attack { mob } => mob.is_empty() || resource_id(mob),
            Self::Transfer { item, count } => resource_id(item) && (1..=MAX_COUNT).contains(count),
            Self::SetWeather { weather } => {
                matches!(weather.as_str(), "clear" | "rain" | "thunder")
            }
            Self::SetTime { time } => {
                matches!(
                    time.as_str(),
                    "day" | "noon" | "sunset" | "night" | "midnight"
                )
            }
            Self::Follow {}
            | Self::Stay {}
            | Self::Stop {}
            | Self::Inventory {}
            | Self::GiveAll {}
            | Self::Defend {} => true,
        }
    }
}

pub fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn resource_id(value: &str) -> bool {
    let Some((namespace, path)) = value.split_once(':') else {
        return false;
    };
    let valid_byte =
        |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte);
    !namespace.is_empty()
        && !path.is_empty()
        && value.len() <= 96
        && namespace.bytes().all(valid_byte)
        && path.bytes().all(|byte| valid_byte(byte) || byte == b'/')
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameContext {
    pub companion_name: String,
    pub player_name: String,
    pub dimension: String,
    pub biome: Option<String>,
    pub player_pos: Option<[i32; 3]>,
    pub companion_pos: Option<[i32; 3]>,
    pub weather: String,
    pub time_of_day: Option<String>,
    pub online_players: Vec<String>,
    pub companion_inventory: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    pub request: u64,
    pub text: String,
    pub aimed_mob: Option<String>,
    pub nearby_mobs: Vec<String>,
    #[serde(default)]
    pub context: Option<GameContext>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerMessage {
    Welcome,
    Linked { token: String, player: String },
    AuthError { message: String },
    Prompt(Prompt),
    Outcome { text: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMessage {
    AuthPlayer { version: u8, player: String },
    Link { version: u8, code: String },
    Auth { version: u8, token: String },
    Ready { ready: bool },
    SetName { name: String },
    Transcript { text: String },
    Resolve { request: u64, intent: Intent },
    Failed { request: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToDesktop {
    Auth { version: u8, token: String },
    Game { world: u64, message: ServerMessage },
    VoiceStart { world: u64 },
    VoiceStop { world: u64 },
    VoiceCancel { world: u64 },
    WorldLeft { world: u64 },
}

impl ToDesktop {
    pub fn world(&self) -> Option<u64> {
        match *self {
            Self::Auth { .. } => None,
            Self::Game { world, .. }
            | Self::VoiceStart { world }
            | Self::VoiceStop { world }
            | Self::VoiceCancel { world }
            | Self::WorldLeft { world } => Some(world),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToGame {
    Settings {
        ready: bool,
        push_to_talk: Option<String>,
        companion_name: String,
    },
    Game {
        world: u64,
        message: ClientMessage,
    },
    Status {
        text: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
    pub version: u8,
}

pub fn data_dir() -> io::Result<PathBuf> {
    #[cfg(target_os = "windows")]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(target_os = "windows"))]
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    base.map(|path| path.join("horizon-companion"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "user configuration directory unavailable",
            )
        })
}

pub fn read_frame<R: Read, T: serde::de::DeserializeOwned>(reader: &mut R) -> io::Result<T> {
    let mut length = [0; 4];
    reader.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid frame length",
        ));
    }
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame exceeds size limit",
        ));
    }
    writer.write_all(&(bytes.len() as u32).to_be_bytes())?;
    writer.write_all(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn companion_name_crosses_the_client_server_protocol() {
        let mut bytes = Vec::new();
        write_frame(
            &mut bytes,
            &ClientMessage::SetName {
                name: "Mira".into(),
            },
        )
        .unwrap();
        assert!(
            matches!(read_frame::<_, ClientMessage>(&mut bytes.as_slice()).unwrap(), ClientMessage::SetName { name } if name == "Mira")
        );
        assert!(!valid_text("Bad\nName", 32));
        assert!(!valid_text(&"x".repeat(33), 32));
    }

    #[test]
    fn inventory_and_defense_requests_round_trip() {
        for intent in [Intent::Inventory {}, Intent::GiveAll {}, Intent::Defend {}] {
            let mut bytes = Vec::new();
            write_frame(&mut bytes, &intent).unwrap();
            let decoded: Intent = read_frame(&mut bytes.as_slice()).unwrap();
            assert_eq!(decoded, intent);
            assert!(decoded.validate());
        }
    }

    #[test]
    fn frame_round_trip_and_length_limits() {
        let intent = Intent::Transfer {
            item: "minecraft:diamond_sword".into(),
            count: 10,
        };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &intent).unwrap();
        assert_eq!(
            read_frame::<_, Intent>(&mut bytes.as_slice()).unwrap(),
            intent
        );
        let length = (MAX_FRAME as u32 + 1).to_be_bytes();
        assert!(read_frame::<_, Intent>(&mut length.as_slice()).is_err());
    }

    #[test]
    fn requests_and_resolutions_keep_their_own_discriminants_and_world() {
        let prompt = ToDesktop::Game {
            world: 4,
            message: ServerMessage::Prompt(Prompt {
                request: 21,
                text: "follow me".into(),
                aimed_mob: None,
                nearby_mobs: vec![],
                context: None,
            }),
        };
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &prompt).unwrap();
        let decoded: ToDesktop = read_frame(&mut bytes.as_slice()).unwrap();
        assert!(matches!(
            decoded,
            ToDesktop::Game {
                world: 4,
                message: ServerMessage::Prompt(Prompt { request: 21, .. })
            }
        ));

        let reply = ToGame::Game {
            world: 4,
            message: ClientMessage::Resolve {
                request: 21,
                intent: Intent::Follow {},
            },
        };
        bytes.clear();
        write_frame(&mut bytes, &reply).unwrap();
        let decoded: ToGame = read_frame(&mut bytes.as_slice()).unwrap();
        assert!(matches!(
            decoded,
            ToGame::Game {
                world: 4,
                message: ClientMessage::Resolve {
                    request: 21,
                    intent: Intent::Follow {}
                }
            }
        ));
    }

    #[test]
    fn only_bounded_structured_intents_are_accepted() {
        assert!(serde_json::from_str::<Intent>(r#"{"action":"command","text":"op me"}"#).is_err());
        assert!(
            serde_json::from_str::<Intent>(r#"{"action":"follow","owner":"somebody else"}"#)
                .is_err()
        );
        assert!(
            !Intent::Transfer {
                item: "minecraft:diamond_sword".into(),
                count: 0
            }
            .validate()
        );
        assert!(
            !Intent::Attack {
                mob: "minecraft:zombie /kill".into()
            }
            .validate()
        );
        assert!(
            Intent::Transfer {
                item: "minecraft:diamond_sword".into(),
                count: 10
            }
            .validate()
        );
    }
}
