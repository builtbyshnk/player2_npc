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

pub const DEFAULT_SKIN_VALUE: &str = "ewogICJ0aW1lc3RhbXAiIDogMTc4OTIyMzg0ODY3MSwKICAicHJvZmlsZUlkIiA6ICIzN2VhNTQ5MTE3MTU0NDgzYmY0N2VmNGM3MzMwMWIzYiIsCiAgInByb2ZpbGVOYW1lIiA6ICJSeXV6bG4iLAogICJzaWduYXR1cmVSZXF1aXJlZCIgOiB0cnVlLAogICJ0ZXh0dXJlcyIgOiB7CiAgICAiU0tJTiIgOiB7CiAgICAgICJ1cmwiIDogImh0dHA6Ly90ZXh0dXJlcy5taW5lY3JhZnQubmV0L3RleHR1cmUvNzc5OTViNThmZjgxNzZiYjM0MGFkYTc3NzljMTg0MjU5Y2E3ZThlYzQ4ZTkwZDg2NTc1YWMyNjI0NTc5MWQ5MSIsCiAgICAgICJtZXRhZGF0YSIgOiB7CiAgICAgICAgIm1vZGVsIiA6ICJzbGltIgogICAgICB9CiAgICB9CiAgfQp9";
pub const DEFAULT_SKIN_SIGNATURE: &str = "ogRAtu6uhzE6U4h/YxN5NXvGI83ctCh371s44ev+iHsbX4SiWwcaTL9V7THm6mrNsq6XSysj3I7TxPo82AfgpxuZC/F9uBI3jDnr0YeJEgfHfTed13LhE1MdrX6mdFifDIJNXyvQ9mYKidbhF7m0mM2dZQrv/N6x0W8nMnb7iwGzhdYErGEq5iTNr10Dqw9g+YwURI9TDe3EsDGqeyYb6tf1x/BvHB8P9Zlrd0hcOQ3Cf95tI2XW/3vwYD339QiDN6jyXxztTEHRx+gBdYseM9YsIKIwlgYhX9uHo+Iw6PbA+BautryeONkGyf1fuXu3ZUliZabsN0KwKCWsAnkPXhLSPhAmtJlGutmorw3sk160DKMdCKTP57T2acx45nRSiF2ahpibcbl2H2rBCidtCM7Tbk+cdc7RLgp6tlhV8QUTUBDWgA/KbEdfr9/Idc2qq0zIlexLL5o3KR8fkeuHjxUCH62tauGeZvYOyo/E+yngNO6Cf79xdp6SCScZXdOsLJ5G2YNbcBh9PHkHZmSsahEftNSiHyLAdclzfNu9uutFKDyxYj5omFyLxpPV/Bk++3i+t679wsjrF9AcgyJ2A2u2Zm3lvEhlucf8jc4t/1p6AB74nkC+E5LMbLFkg1EtFbd3QqbdH4zsJEgOR+jmRHRsbO1alN2IFVm4Qhu5DRA=";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Intent {
    Locate {
        target: String,
    },
    GoToTarget {
        target: String,
    },
    FollowTarget {
        target: String,
        seconds: u16,
    },
    GivePlayer {
        name: String,
        item: String,
        count: u16,
    },
    AttackPlayer {
        name: String,
    },
    BlockAt {
        x: i32,
        y: i32,
        z: i32,
    },
    ScanBlocks {
        x: i32,
        y: i32,
        z: i32,
        x2: i32,
        y2: i32,
        z2: i32,
    },
    FillBlocks {
        block: String,
        x: i32,
        y: i32,
        z: i32,
        x2: i32,
        y2: i32,
        z2: i32,
    },
    CraftingPlan {
        item: String,
        count: u16,
    },
    ClearFurnace {},
    UseOn {
        item: String,
        target: String,
    },
    Consume {
        item: String,
    },
    SetTimer {
        seconds: u16,
        text: String,
    },
    MessageBot {
        name: String,
        text: String,
    },
    TendFarm {},
    ShowTrades {},
    Trade {
        index: u16,
        item: String,
        count: u16,
    },
    Quiet {},
    Restart {},
    Chat {
        text: String,
    },
    Follow {},
    Stay {},
    Stop {},
    Inventory {},
    GiveAll {},
    CollectDrops {},
    Defend {},
    Attack {
        mob: String,
    },
    Hunt {
        mob: String,
    },
    Transfer {
        item: String,
        count: u16,
    },
    Deposit {
        item: String,
        count: u16,
    },
    Mine {
        block: String,
        count: u16,
    },
    Place {
        block: String,
        count: u16,
    },
    Build {
        structure: String,
        #[serde(default)]
        material: String,
    },
    Activate {
        block: String,
    },
    Explore {
        distance: u16,
    },
    Craft {
        item: String,
        count: u16,
    },
    Smelt {
        item: String,
        count: u16,
    },
    Eat {},
    Equip {
        item: String,
    },
    GoTo {
        x: i32,
        y: i32,
        z: i32,
    },
    Sleep {},
    Chest {
        mode: String,
        item: String,
        count: u16,
    },
    Status {},
    SetWeather {
        weather: String,
    },
    SetTime {
        time: String,
    },
    MoveAway {
        distance: u16,
    },
    Discard {
        item: String,
        count: u16,
    },
    DigDown {
        depth: u16,
    },
    GoToSurface {},
    ViewChest {},
    SetMode {
        mode: String,
        on: bool,
    },
    Goal {
        goal: String,
    },
    EndGoal {},
    Remember {
        note: String,
    },
    SavePlace {
        name: String,
    },
    GoToPlace {
        name: String,
    },
    NearbyBlocks {},
    Entities {},
    Modes {},
    ClearChat {},
    LookAt {
        target: String,
    },
    Craftable {},
}

impl Intent {
    pub fn validate(&self) -> bool {
        match self {
            Self::Chat { text } => valid_text(text, MAX_REPLY),
            Self::Locate { target } | Self::GoToTarget { target } => valid_text(target, 64),
            Self::FollowTarget { target, seconds } => {
                valid_text(target, 64) && (1..=600).contains(seconds)
            }
            Self::GivePlayer { name, item, count } => {
                valid_text(name, 16) && resource_id(item) && (1..=MAX_COUNT).contains(count)
            }
            Self::AttackPlayer { name } => valid_text(name, 16),
            Self::BlockAt { x, y, z } => valid_pos([*x, *y, *z]),
            Self::ScanBlocks {
                x,
                y,
                z,
                x2,
                y2,
                z2,
            } => valid_box([*x, *y, *z], [*x2, *y2, *z2], 2048),
            Self::FillBlocks {
                block,
                x,
                y,
                z,
                x2,
                y2,
                z2,
            } => resource_id(block) && valid_box([*x, *y, *z], [*x2, *y2, *z2], 256),
            Self::CraftingPlan { item, count } => resource_id(item) && (1..=64).contains(count),
            Self::ClearFurnace {}
            | Self::TendFarm {}
            | Self::ShowTrades {}
            | Self::Quiet {}
            | Self::Restart {} => true,
            Self::UseOn { item, target } => {
                (item.is_empty() || resource_id(item)) && valid_text(target, 64)
            }
            Self::Consume { item } => resource_id(item),
            Self::SetTimer { seconds, text } => {
                (1..=3600).contains(seconds) && valid_text(text, 160)
            }
            Self::MessageBot { name, text } => valid_text(name, 32) && valid_text(text, 160),
            Self::Trade { index, item, count } => {
                *index < 128 && resource_id(item) && (1..=64).contains(count)
            }
            Self::Attack { mob } | Self::Hunt { mob } => mob.is_empty() || resource_id(mob),
            Self::Transfer { item, count } | Self::Deposit { item, count } => {
                resource_id(item) && (1..=MAX_COUNT).contains(count)
            }
            Self::Mine { block, count } | Self::Place { block, count } => {
                resource_id(block) && (1..=32).contains(count)
            }
            Self::Build {
                structure,
                material,
            } => {
                matches!(
                    structure.as_str(),
                    "shelter"
                        | "hut"
                        | "house"
                        | "tower"
                        | "farm"
                        | "pillar"
                        | "bridge"
                        | "wall"
                        | "platform"
                        | "staircase"
                        | "torch"
                ) && (material.is_empty() || resource_id(material))
            }
            Self::Activate { block } => block.is_empty() || resource_id(block),
            Self::Explore { distance } => (4..=32).contains(distance),
            Self::Craft { item, count } | Self::Smelt { item, count } => {
                resource_id(item) && (1..=64).contains(count)
            }
            Self::Equip { item } => item.is_empty() || resource_id(item),
            Self::GoTo { x, y, z } => {
                (-30_000_000..=30_000_000).contains(x)
                    && (-64..=320).contains(y)
                    && (-30_000_000..=30_000_000).contains(z)
            }
            Self::Chest { mode, item, count } => {
                matches!(mode.as_str(), "store" | "take")
                    && (item.is_empty() || resource_id(item))
                    && (1..=MAX_COUNT).contains(count)
            }
            Self::SetWeather { weather } => {
                matches!(weather.as_str(), "clear" | "rain" | "thunder")
            }
            Self::SetTime { time } => {
                matches!(
                    time.as_str(),
                    "day" | "noon" | "sunset" | "night" | "midnight"
                )
            }
            Self::MoveAway { distance } => (1..=32).contains(distance),
            Self::Discard { item, count } => resource_id(item) && (1..=MAX_COUNT).contains(count),
            Self::DigDown { depth } => (1..=16).contains(depth),
            Self::SetMode { mode, .. } => matches!(
                mode.as_str(),
                "self_defense"
                    | "cowardice"
                    | "hunting"
                    | "item_collecting"
                    | "torch_placing"
                    | "idle_staring"
                    | "elbow_room"
                    | "unstuck"
                    | "self_preservation"
                    | "hug_arms"
            ),
            Self::Goal { goal } => valid_text(goal, 160),
            Self::Remember { note } => valid_text(note, 160),
            Self::SavePlace { name } | Self::GoToPlace { name } => valid_text(name, 32),
            Self::LookAt { target } => valid_text(target, 64),
            Self::Follow {}
            | Self::Stay {}
            | Self::Stop {}
            | Self::Inventory {}
            | Self::GiveAll {}
            | Self::CollectDrops {}
            | Self::Defend {}
            | Self::Eat {}
            | Self::Sleep {}
            | Self::Status {}
            | Self::GoToSurface {}
            | Self::ViewChest {}
            | Self::EndGoal {}
            | Self::NearbyBlocks {}
            | Self::Entities {}
            | Self::Modes {}
            | Self::ClearChat {}
            | Self::Craftable {} => true,
        }
    }
}

pub fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

pub fn valid_skin(value: Option<&str>, signature: Option<&str>) -> bool {
    match (value, signature) {
        (None, None) => true,
        (Some(v), sig) => {
            !v.trim().is_empty()
                && v.len() <= 8192
                && !v.chars().any(char::is_control)
                && sig.is_none_or(|s| {
                    !s.trim().is_empty() && s.len() <= 1024 && !s.chars().any(char::is_control)
                })
        }
        (None, Some(_)) => false,
    }
}

fn valid_pos([x, y, z]: [i32; 3]) -> bool {
    (-30_000_000..=30_000_000).contains(&x)
        && (-64..=320).contains(&y)
        && (-30_000_000..=30_000_000).contains(&z)
}
fn valid_box(a: [i32; 3], b: [i32; 3], max: u64) -> bool {
    valid_pos(a)
        && valid_pos(b)
        && a.into_iter()
            .zip(b)
            .map(|(i, j)| u64::from(i.abs_diff(j)) + 1)
            .product::<u64>()
            <= max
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
    #[serde(default)]
    pub companion_health: Option<f32>,
    #[serde(default)]
    pub companion_food: Option<i32>,
    #[serde(default)]
    pub companion_mode: Option<String>,
    #[serde(default)]
    pub nearby_blocks: Vec<String>,
    #[serde(default)]
    pub nearby_entities: Vec<String>,
    #[serde(default)]
    pub owner_name: String,
    #[serde(default)]
    pub owner_health: Option<f32>,
    #[serde(default)]
    pub companion_holding: Option<String>,
    #[serde(default)]
    pub companion_game_mode: Option<String>,
    #[serde(default)]
    pub saved_places: Vec<String>,
    #[serde(default)]
    pub memories: Vec<String>,
    #[serde(default)]
    pub recent_history: Vec<String>,
    #[serde(default)]
    pub active_goal: Option<String>,
    #[serde(default)]
    pub active_modes: Vec<String>,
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
    AuthPlayer {
        version: u8,
        player: String,
    },
    Link {
        version: u8,
        code: String,
    },
    Auth {
        version: u8,
        token: String,
    },
    Ready {
        ready: bool,
    },
    SetName {
        name: String,
    },
    SetSkin {
        value: Option<String>,
        signature: Option<String>,
    },
    SetHugArms {
        enabled: bool,
    },
    Transcript {
        text: String,
    },
    Resolve {
        request: u64,
        intent: Intent,
    },
    Failed {
        request: u64,
    },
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
    fn companion_skin_crosses_the_client_server_protocol() {
        let mut bytes = Vec::new();
        write_frame(
            &mut bytes,
            &ClientMessage::SetSkin {
                value: Some("dGV4dHVyZXM=".into()),
                signature: Some("c2ln".into()),
            },
        )
        .unwrap();
        assert!(matches!(
            read_frame::<_, ClientMessage>(&mut bytes.as_slice()).unwrap(),
            ClientMessage::SetSkin {
                value: Some(v),
                signature: Some(s)
            } if v == "dGV4dHVyZXM=" && s == "c2ln"
        ));
        assert!(valid_skin(None, None));
        assert!(valid_skin(Some("abc"), Some("def")));
        assert!(!valid_skin(None, Some("def")));
        assert!(!valid_skin(Some(""), None));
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
        assert!(
            Intent::Mine {
                block: "minecraft:oak_log".into(),
                count: 8
            }
            .validate()
        );
        assert!(
            !Intent::Mine {
                block: "minecraft:stone".into(),
                count: 33
            }
            .validate()
        );
        assert!(
            Intent::Build {
                structure: "house".into(),
                material: "minecraft:oak_planks".into(),
            }
            .validate()
        );
        assert!(
            !Intent::Build {
                structure: "death_star".into(),
                material: String::new(),
            }
            .validate()
        );
        assert!(
            Intent::Activate {
                block: "minecraft:oak_door".into()
            }
            .validate()
        );
        assert!(Intent::Explore { distance: 12 }.validate());
        assert!(
            Intent::Craft {
                item: "minecraft:crafting_table".into(),
                count: 1
            }
            .validate()
        );
        assert!(
            Intent::Chest {
                mode: "store".into(),
                item: "minecraft:cobblestone".into(),
                count: 32
            }
            .validate()
        );
        assert!(
            Intent::Remember {
                note: "Base is next to the oak forest".into(),
            }
            .validate()
        );
        assert!(
            Intent::SavePlace {
                name: "home".into(),
            }
            .validate()
        );
        assert!(
            Intent::GoToPlace {
                name: "home".into(),
            }
            .validate()
        );
        assert!(
            !Intent::SavePlace {
                name: "bad\nname".into(),
            }
            .validate()
        );
        assert!(
            Intent::SetMode {
                mode: "torch_placing".into(),
                on: true,
            }
            .validate()
        );
        assert!(
            Intent::SetMode {
                mode: "elbow_room".into(),
                on: false,
            }
            .validate()
        );
        assert!(
            !Intent::SetMode {
                mode: "unknown_mode".into(),
                on: true,
            }
            .validate()
        );
        assert!(
            Intent::Goal {
                goal: "Gather wood and craft a crafting table".into(),
            }
            .validate()
        );
        assert!(Intent::EndGoal {}.validate());
        assert!(Intent::MoveAway { distance: 10 }.validate());
        assert!(
            Intent::Discard {
                item: "minecraft:dirt".into(),
                count: 16,
            }
            .validate()
        );
        assert!(Intent::DigDown { depth: 5 }.validate());
        assert!(Intent::GoToSurface {}.validate());
        assert!(Intent::ViewChest {}.validate());
        assert!(Intent::NearbyBlocks {}.validate());
        assert!(Intent::Entities {}.validate());
        assert!(Intent::Modes {}.validate());
        assert!(Intent::ClearChat {}.validate());
        assert!(
            Intent::LookAt {
                target: "owner".into(),
            }
            .validate()
        );
        assert!(Intent::Craftable {}.validate());
        assert!(
            Intent::SetMode {
                mode: "hug_arms".into(),
                on: true,
            }
            .validate()
        );
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &ClientMessage::SetHugArms { enabled: true }).unwrap();
        assert!(matches!(
            read_frame::<_, ClientMessage>(&mut bytes.as_slice()).unwrap(),
            ClientMessage::SetHugArms { enabled: true }
        ));
    }
}
