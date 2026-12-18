use crate::player_bot;
use crate::protocol::{
    ClientMessage, GameContext, Intent, MAX_PROMPT, Prompt, ServerMessage, valid_text,
};
use crate::{KIND, NAMESPACE, send};
use mod_api::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const MAX_MEMORY_NOTES: usize = 24;
const MAX_SAVED_PLACES: usize = 16;
const MAX_HISTORY_ENTRIES: usize = 10;

const RANGE: f64 = 16.0;
const ROWS: u8 = 3;
const SLOTS: usize = ROWS as usize * 9;
const DEADLINE: Duration = Duration::from_secs(22);
const FOLLOW_REPATH_TICKS: u8 = 10;
const CATCH_UP_DISTANCE: f64 = 32.0;
const STUCK_DISTANCE: f64 = 8.0;
const STUCK_CHECKS: u8 = 10;
const CATCH_UP_COOLDOWN: u8 = 20;

static OWNER: AttachmentType<bool> = AttachmentType {
    namespace: NAMESPACE,
    name: "enabled",
    default: || true,
    copy_on_death: true,
    sync: false,
    codec: Some(AttachmentCodec {
        encode: |enabled| Ok([("enabled".into(), Tag::Byte(i8::from(*enabled)))].into()),
        decode: |tag| match tag.get(&"enabled".into()) {
            Some(Tag::Byte(enabled)) => Ok(*enabled != 0),
            _ => Err(AttachmentError::Decode),
        },
    }),
};
static INVENTORY: AttachmentType<StackList<ItemResource>> = AttachmentType {
    namespace: NAMESPACE,
    name: "inventory",
    default: Vec::new,
    copy_on_death: true,
    sync: false,
    codec: Some(ITEM_STACKS),
};
static COMPANION_NAME: AttachmentType<String> = AttachmentType {
    namespace: NAMESPACE,
    name: "companion_name",
    default: String::new,
    copy_on_death: true,
    sync: false,
    codec: Some(AttachmentCodec {
        encode: |value| Ok([("value".into(), Tag::ByteArray(value.as_bytes().to_vec()))].into()),
        decode: |tag| match tag.get(&"value".into()) {
            Some(Tag::ByteArray(bytes)) => {
                String::from_utf8(bytes.clone()).map_err(|_| AttachmentError::Decode)
            }
            _ => Err(AttachmentError::Decode),
        },
    }),
};
static COMPANION_SKIN: AttachmentType<String> = AttachmentType {
    namespace: NAMESPACE,
    name: "companion_skin",
    default: String::new,
    copy_on_death: true,
    sync: false,
    codec: Some(AttachmentCodec {
        encode: |value| Ok([("value".into(), Tag::ByteArray(value.as_bytes().to_vec()))].into()),
        decode: |tag| match tag.get(&"value".into()) {
            Some(Tag::ByteArray(bytes)) => {
                String::from_utf8(bytes.clone()).map_err(|_| AttachmentError::Decode)
            }
            _ => Err(AttachmentError::Decode),
        },
    }),
};

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));
static DEDICATED: AtomicBool = AtomicBool::new(false);

pub fn set_dedicated(dedicated: bool) {
    DEDICATED.store(dedicated, Ordering::Relaxed);
    *STATE.lock().unwrap() = State::default();
}

pub fn dedicated() -> bool {
    DEDICATED.load(Ordering::Relaxed)
}

#[derive(Default)]
struct State {
    players: HashMap<u128, Session>,
    memory: HashMap<String, OwnerMemory>,
    memory_loaded: bool,
    next_request: u64,
    removal: Vec<(u128, Body)>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct OwnerMemory {
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default)]
    places: BTreeMap<String, [i32; 3]>,
}

#[derive(Default)]
struct Session {
    run: Option<crate::planner::Run>,
    timers: Vec<(Instant, String)>,
    ready: bool,
    body: Option<Body>,
    pending: Option<Pending>,
    input: Option<String>,
    last_prompt: Option<Instant>,
    name: Option<String>,
    name_dirty: bool,
    skin: Option<(String, Option<String>)>,
    appearance_dirty: bool,
    last_refresh: Option<Instant>,
    travel: Option<Order>,
    travel_retry: Option<Instant>,
    history: VecDeque<String>,
    hug_arms: bool,
}

#[derive(Clone, Copy)]
struct Body {
    entity: EntityRef,
    level: LevelRef,
    order: Order,
    menu: Option<i32>,
    open_inventory: bool,
    repath: u8,
    pickup_tick: u8,
    last_follow_pos: Option<[f64; 3]>,
    stuck_checks: u8,
    catch_up_cooldown: u8,
    missing_ticks: u8,
    configured: bool,
}

#[derive(Clone, Copy)]
enum Order {
    Stay,
    Follow,
    Attack(EntityRef, Instant),
    Defend,
}

struct Pending {
    request: u64,
    expires: Instant,
    targets: Vec<Target>,
    aimed: Option<EntityRef>,
    answer: Option<Result<Intent, ()>>,
}

struct Target {
    entity: EntityRef,
    kind: String,
}

fn inventory(owner: u128) -> AttachedItems {
    AttachedItems::new(&INVENTORY, Holder::Player(owner), SLOTS, 99, |_| true)
        .expect("three rows fit the attachment")
}

pub fn inventory_for(entity: EntityRef) -> Option<AttachedItems> {
    let state = STATE.lock().unwrap();
    state.players.iter().find_map(|(&owner, session)| {
        session
            .body
            .filter(|body| body.entity == entity)
            .map(|_| inventory(owner))
    })
}

pub fn is_companion(entity: EntityRef) -> bool {
    is_companion_id(entity.id())
}

pub fn is_companion_id(entity_id: u32) -> bool {
    STATE.lock().unwrap().players.values().any(|session| {
        session
            .body
            .is_some_and(|body| body.entity.id() == entity_id)
    })
}

pub fn receive_uuid(uuid: u128, input: ClientMessage) {
    let mut state = STATE.lock().unwrap();
    let session = state.players.entry(uuid).or_default();
    match input {
        ClientMessage::Ready { ready } => {
            let mut removed = None;
            if !ready {
                session.run = None;
                session.timers.clear();
                session.pending = None;
                session.input = None;
                session.travel = None;
                session.travel_retry = None;
                removed = session.body.take();
            }
            session.ready = ready;
            if let Some(body) = removed {
                state.removal.push((uuid, body));
            }
        }
        ClientMessage::SetName { name } if valid_text(&name, 32) => {
            if session.name.as_deref() != Some(name.as_str()) {
                session.name = Some(name);
                session.name_dirty = true;
                session.appearance_dirty = true;
            }
        }
        ClientMessage::SetSkin { value, signature }
            if crate::protocol::valid_skin(value.as_deref(), signature.as_deref()) =>
        {
            let skin = match value {
                Some(v) => (v, signature),
                None => (
                    crate::protocol::DEFAULT_SKIN_VALUE.into(),
                    Some(crate::protocol::DEFAULT_SKIN_SIGNATURE.into()),
                ),
            };
            if session.skin.as_ref() != Some(&skin) {
                session.skin = Some(skin);
                session.appearance_dirty = true;
            }
        }
        ClientMessage::SetHugArms { enabled } => {
            session.hug_arms = enabled;
            player_bot::set_hug_arms(uuid, enabled);
        }
        ClientMessage::Transcript { text }
            if session.ready
                && (session.body.is_some() || player_bot::active(uuid))
                && session.input.is_none()
                && valid_text(&text, MAX_PROMPT) =>
        {
            session.input = Some(text);
        }
        ClientMessage::Resolve { request, intent } if session.ready => {
            if let Some(pending) = pending_request(session, request) {
                pending.answer = Some(intent.validate().then_some(intent).ok_or(()));
            }
        }
        ClientMessage::Failed { request } if session.ready => {
            if let Some(pending) = pending_request(session, request) {
                pending.answer = Some(Err(()));
            }
        }
        _ => {}
    }
}

fn pending_request(session: &mut Session, request: u64) -> Option<&mut Pending> {
    session.pending.as_mut().filter(|pending| {
        pending.request == request && pending.expires > Instant::now() && pending.answer.is_none()
    })
}

fn select_target<'a>(pending: &'a Pending, mob: &str) -> Option<&'a Target> {
    let mut matches = pending
        .targets
        .iter()
        .filter(|target| mob.is_empty() || mob == target.kind);
    matches
        .clone()
        .find(|target| Some(target.entity) == pending.aimed)
        .or_else(|| {
            let target = matches.next()?;
            matches.next().is_none().then_some(target)
        })
}

pub fn command(host: &mut dyn ServerHost, event: &mut RunModCommandEvent<'_>) -> Flow {
    let [root, sub] = event.command.literals.as_slice() else {
        return Flow::Continue;
    };
    if root != "companion" {
        return Flow::Continue;
    }
    if !dedicated() {
        if let CommandSource::Player { player, .. } = *event.source {
            tell(
                host,
                player,
                "This version of Player 2 NPC supports dedicated Horizon servers.",
            );
        }
        return Flow::Cancel;
    }
    if matches!(sub.as_str(), "assign" | "disable") {
        if event.source.permission() >= PermissionLevel::Gamemasters
            && let Some(CommandArgumentValue::Player(owner)) = event.command.argument("owner")
        {
            let enabled = sub == "assign";
            if OWNER
                .set(host, Holder::Player(owner.uuid()), enabled)
                .is_ok()
            {
                if !enabled {
                    dismiss(owner.uuid());
                }
                tell(
                    host,
                    *owner,
                    if enabled {
                        "Your companion is available. Use /companion summon."
                    } else {
                        "An operator disabled your companion."
                    },
                );
            }
        }
        return Flow::Cancel;
    }
    let CommandSource::Player { player, .. } = *event.source else {
        return Flow::Cancel;
    };
    let player_name = player.name(host).unwrap_or_default();
    if !player_name.is_empty() {
        crate::bridge_server::register_player(player.uuid(), player_name.clone());
    }
    if !crate::bridge_server::is_allowed_player(&player_name) {
        tell(
            host,
            player,
            "Player 2 NPC is not enabled for your account.",
        );
        return Flow::Cancel;
    }
    let outcome = match sub.as_str() {
        "summon" => summon(host, player),
        "tp" if player_bot::active(player.uuid()) => summon(host, player),
        "tp" => Err("Use /companion summon to bring PlayerTwo online first."),
        "dismiss" => {
            dismiss(player.uuid());
            Ok("Companion put away.")
        }
        "stop" if player_bot::active(player.uuid()) => {
            if let Some(s) = STATE.lock().unwrap().players.get_mut(&player.uuid()) {
                s.timers.clear();
            }
            cancel_run(player.uuid());
            outcome(host, player, player_bot::order(player.uuid(), false));
            return Flow::Cancel;
        }
        "hug" => {
            let next = !hug_arms_for(player.uuid());
            set_hug_arms_for(player.uuid(), next);
            player_bot::set_hug_arms(player.uuid(), next);
            let msg = if next {
                "Open-arms hug walk enabled."
            } else {
                "Open-arms hug walk disabled."
            };
            outcome(host, player, msg.into());
            return Flow::Cancel;
        }
        "inventory" if player_bot::active(player.uuid()) => {
            cancel_run(player.uuid());
            outcome(
                host,
                player,
                player_bot::request(player.uuid(), crate::skills::Job::Menu),
            );
            return Flow::Cancel;
        }
        "stop" => {
            stop_order(host, player);
            Ok("Companion stopped.")
        }
        "inventory" => {
            if body(player.uuid()).is_some() {
                // Backed menus need the live guest, which the command's actor swap displaces.
                change_body(player.uuid(), |body| body.open_inventory = true);
                Ok("")
            } else {
                Err("Summon your companion first.")
            }
        }
        "say" => {
            if let Some(CommandArgumentValue::String(text)) = event.command.argument("message") {
                if let Err(error) = begin(host, player, text.clone()) {
                    tell(host, player, error);
                }
            }
            return Flow::Cancel;
        }
        "link" => {
            let name = player.name(host).unwrap_or_else(|| "Player".into());
            let code = crate::bridge_server::create_link_code(player.uuid(), name);
            tell(
                host,
                player,
                &format!(
                    "Link code: {code} (valid for 2 minutes). Enter your server address and this code in Player 2 NPC."
                ),
            );
            return Flow::Cancel;
        }
        _ => return Flow::Continue,
    };
    match outcome {
        Ok("") => {}
        Ok(text) | Err(text) => tell(host, player, text),
    }
    Flow::Cancel
}

fn summon(host: &mut dyn ServerHost, player: PlayerRef) -> Result<&'static str, &'static str> {
    if player_bot::enabled(&player.name(host).unwrap_or_default()) {
        if !OWNER
            .get_existing(host, Holder::Player(player.uuid()))
            .map_err(|_| "Companion settings unavailable.")?
            .unwrap_or(true)
        {
            return Err("An operator disabled your companion.");
        }
        return player_bot::summon(host, player);
    }
    let position = player
        .entity()
        .position(host)
        .ok_or("Your position is unavailable.")?;
    summon_at(host, player, position, Order::Follow)
}

fn summon_at(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    position: [f64; 3],
    order: Order,
) -> Result<&'static str, &'static str> {
    let owner = player.uuid();
    if !OWNER
        .get_existing(host, Holder::Player(owner))
        .map_err(|_| "Companion settings are unavailable.")?
        .unwrap_or(true)
    {
        return Err("An operator disabled your companion.");
    }
    if body(owner).is_some() {
        return Err("Your companion is already here.");
    }
    let level = player.level(host).ok_or("Your world is unavailable.")?;
    let entity = level
        .spawn_mob(host, KIND, position, SpawnReason::Command)
        .ok_or("Could not summon here. Move to an open area.")?;
    if OWNER.set(host, Holder::Player(owner), true).is_err() {
        entity.discard(host);
        return Err("Could not save your companion assignment.");
    }
    let mut state = STATE.lock().unwrap();
    let session = state.players.entry(owner).or_default();
    session.travel = None;
    session.travel_retry = None;
    session.body = Some(Body {
        entity,
        level,
        order,
        menu: None,
        open_inventory: false,
        repath: 0,
        pickup_tick: 0,
        last_follow_pos: None,
        stuck_checks: 0,
        catch_up_cooldown: 0,
        missing_ticks: 0,
        configured: false,
    });
    Ok("Companion summoned and following you. Use /companion say to talk.")
}

fn configure(host: &mut dyn ServerHost, player: PlayerRef, mob: MobRef) {
    let entity = mob.entity();
    let name = STATE
        .lock()
        .unwrap()
        .players
        .get(&player.uuid())
        .and_then(|session| session.name.clone())
        .unwrap_or_else(|| "Companion".to_string());
    let _ = entity.set_custom_name(host, Some(Text::literal(name)));
    entity.set_custom_name_visible(host, true);
    entity.set_silent(host, true);
    for goal in mob.goals(host).unwrap_or_default() {
        mob.remove_goal(host, goal.id);
    }
    for goal in mob.target_goals(host).unwrap_or_default() {
        mob.remove_target_goal(host, goal.id);
    }
    mob.set_can_pick_up_loot(host, false);
    mob.set_target(host, None);
    mob.add_goal(host, 0, &GoalSpec::Float);
    mob.add_goal(
        host,
        1,
        &GoalSpec::MeleeAttack {
            speed: 1.15,
            follow_unseen: false,
        },
    );
    change_body(player.uuid(), |body| body.configured = true);
}

pub fn dismiss(owner: u128) {
    player_bot::dismiss(owner);
    let mut state = STATE.lock().unwrap();
    if let Some(session) = state.players.get_mut(&owner) {
        session.run = None;
        session.timers.clear();
        session.pending = None;
        session.input = None;
        session.travel = None;
        session.travel_retry = None;
        if let Some(body) = session.body.take() {
            state.removal.push((owner, body));
        }
    }
}

fn travel_order(order: Order) -> Option<Order> {
    match order {
        Order::Follow | Order::Defend => Some(order),
        Order::Attack(..) => Some(Order::Follow),
        Order::Stay => None,
    }
}

/// Follow the owner across dimensions without reusing a stale entity handle.
pub fn change_dimension(owner: u128) {
    player_bot::dismiss(owner);
    let mut state = STATE.lock().unwrap();
    if let Some(session) = state.players.get_mut(&owner) {
        session.run = None;
        session.timers.clear();
        session.pending = None;
        session.input = None;
        if let Some(body) = session.body.take() {
            session.travel = travel_order(body.order);
            session.travel_retry = None;
            state.removal.push((owner, body));
        }
    }
}

pub fn login(host: &mut dyn ServerHost, uuid: u128) {
    if let Some(player) = host.player(uuid)
        && let Some(name) = player.name(host)
    {
        crate::bridge_server::register_player(uuid, name);
    }
}

pub fn logout(owner: u128) {
    crate::bridge_server::unregister_player(owner);
    dismiss(owner);
    STATE.lock().unwrap().players.remove(&owner);
}

fn body(owner: u128) -> Option<Body> {
    STATE
        .lock()
        .unwrap()
        .players
        .get(&owner)
        .and_then(|session| session.body)
}

fn change_body(owner: u128, change: impl FnOnce(&mut Body)) {
    if let Some(body) = STATE
        .lock()
        .unwrap()
        .players
        .get_mut(&owner)
        .and_then(|session| session.body.as_mut())
    {
        change(body);
    }
}

fn tell(host: &mut dyn ServerHost, player: PlayerRef, text: impl Into<String>) {
    let _ = player.tell(host, Text::literal(format!("[Companion] {}", text.into())));
}

fn memory_store_path() -> PathBuf {
    let data_dir = Path::new("/data");
    if data_dir.is_dir() {
        data_dir.join("player2-memory.json")
    } else {
        PathBuf::from("player2-memory.json")
    }
}

fn owner_memory_key(owner: u128) -> String {
    format!("{owner:032x}")
}

fn ensure_memory_loaded(state: &mut State) {
    if state.memory_loaded {
        return;
    }
    state.memory_loaded = true;
    let path = memory_store_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return;
    };
    if let Ok(loaded) = ::serde_json::from_str::<HashMap<String, OwnerMemory>>(&raw) {
        state.memory = loaded;
    }
}

fn save_memory_bank(memory: &HashMap<String, OwnerMemory>) {
    let path = memory_store_path();
    let Ok(encoded) = ::serde_json::to_string_pretty(memory) else {
        return;
    };
    let _ = std::fs::write(path, encoded);
}

fn clean_single_line(text: &str, max_chars: usize) -> String {
    let compact: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = compact.split_whitespace().collect::<Vec<_>>().join(" ");
    trimmed.chars().take(max_chars).collect()
}

fn clean_place_key(name: &str) -> String {
    clean_single_line(name, 32)
        .to_ascii_lowercase()
        .replace(' ', "_")
}

fn push_history(state: &mut State, owner: u128, speaker: &str, text: &str) {
    let cleaned = clean_single_line(text, 140);
    if cleaned.is_empty() {
        return;
    }
    let session = state.players.entry(owner).or_default();
    if session.history.len() >= MAX_HISTORY_ENTRIES {
        session.history.pop_front();
    }
    session.history.push_back(format!("{speaker}: {cleaned}"));
}

fn remember_note(owner: u128, note: &str) -> Result<String, &'static str> {
    let cleaned = clean_single_line(note, 160);
    if cleaned.is_empty() {
        return Err("Tell me what note to remember.");
    }
    let mut state = STATE.lock().unwrap();
    ensure_memory_loaded(&mut state);
    let entry = state.memory.entry(owner_memory_key(owner)).or_default();
    entry
        .notes
        .retain(|existing| !existing.eq_ignore_ascii_case(&cleaned));
    if entry.notes.len() >= MAX_MEMORY_NOTES {
        entry.notes.remove(0);
    }
    entry.notes.push(cleaned.clone());
    save_memory_bank(&state.memory);
    Ok(cleaned)
}

pub(crate) fn save_named_place(
    owner: u128,
    name: &str,
    pos: [i32; 3],
) -> Result<(String, [i32; 3]), &'static str> {
    let key = clean_place_key(name);
    if key.is_empty() {
        return Err("Give the place a short name like home, mine, or farm.");
    }
    let mut state = STATE.lock().unwrap();
    ensure_memory_loaded(&mut state);
    let entry = state.memory.entry(owner_memory_key(owner)).or_default();
    if !entry.places.contains_key(&key)
        && entry.places.len() >= MAX_SAVED_PLACES
        && let Some(oldest) = entry.places.keys().next().cloned()
    {
        entry.places.remove(&oldest);
    }
    entry.places.insert(key.clone(), pos);
    save_memory_bank(&state.memory);
    Ok((key, pos))
}

fn find_saved_place(owner: u128, query: &str) -> Option<(String, [i32; 3])> {
    let needle = clean_place_key(query);
    if needle.is_empty() {
        return None;
    }
    let mut state = STATE.lock().unwrap();
    ensure_memory_loaded(&mut state);
    let places = &state.memory.get(&owner_memory_key(owner))?.places;
    if let Some(&pos) = places.get(&needle) {
        return Some((needle, pos));
    }
    places
        .iter()
        .find(|(key, _)| key.contains(&needle) || needle.contains(key.as_str()))
        .map(|(key, &pos)| (key.clone(), pos))
}

fn reference_block_pos(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    owner: u128,
) -> Option<[i32; 3]> {
    let entity_pos = player_bot::bot_player(owner, host)
        .and_then(|bot| bot.entity().position(host))
        .or_else(|| body(owner).and_then(|b| b.entity.position(host)))
        .or_else(|| player.entity().position(host))?;
    Some([
        entity_pos[0].floor() as i32,
        entity_pos[1].floor() as i32,
        entity_pos[2].floor() as i32,
    ])
}

pub(crate) fn hug_arms_for(owner: u128) -> bool {
    STATE
        .lock()
        .unwrap()
        .players
        .get(&owner)
        .is_some_and(|s| s.hug_arms)
}

pub(crate) fn set_hug_arms_for(owner: u128, enabled: bool) {
    STATE
        .lock()
        .unwrap()
        .players
        .entry(owner)
        .or_default()
        .hug_arms = enabled;
}

fn handle_memory_intent(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    owner: u128,
    kind: &str,
    arg: &str,
) -> String {
    match kind {
        "remember" => match remember_note(owner, arg) {
            Ok(note) => format!("Remembered: {note}"),
            Err(err) => err.into(),
        },
        "save_place" => {
            let Some(pos) = reference_block_pos(host, player, owner) else {
                return "Could not determine our position right now.".into();
            };
            match save_named_place(owner, arg, pos) {
                Ok((key, [x, y, z])) => format!("Saved place '{key}' at {x} {y} {z}."),
                Err(err) => err.into(),
            }
        }
        "go_to_place" => {
            let Some((key, [x, y, z])) = find_saved_place(owner, arg) else {
                return format!(
                    "I don't have a saved place named '{}'.",
                    clean_single_line(arg, 32)
                );
            };
            if player_bot::active(owner) {
                let status = player_bot::request(owner, crate::skills::Job::goto([x, y, z]));
                format!("Heading to saved place '{key}' ({x} {y} {z}). {status}")
            } else {
                format!(
                    "Saved place '{key}' is at {x} {y} {z}. Summon PlayerTwo (/companion bot) so I can walk there."
                )
            }
        }
        _ => "Unsupported memory action.".into(),
    }
}

pub(crate) fn outcome(host: &mut dyn ServerHost, player: PlayerRef, text: String) {
    {
        let mut state = STATE.lock().unwrap();
        let speaker = state
            .players
            .get(&player.uuid())
            .and_then(|s| s.name.clone())
            .unwrap_or_else(|| "Companion".into());
        push_history(&mut state, player.uuid(), &speaker, &text);
    }
    tell(host, player, text.clone());
    send(host, player, &ServerMessage::Outcome { text });
}

fn open_menu(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    entity: EntityRef,
) -> Result<(), &'static str> {
    if !near(host, player, entity, 8.0) {
        return Err("Move closer to your companion.");
    }
    let window = host
        .open_menu(
            player.uuid(),
            ROWS,
            Text::literal("Companion inventory"),
            Vec::new(),
            MenuReplace::CloseFirst,
        )
        .ok()
        .flatten()
        .ok_or("Could not open the inventory.")?;
    let places = (0..SLOTS)
        .map(|slot| MenuSlotPlace::EntityItems { entity, slot })
        .collect();
    if player.back_mod_menu_slots(host, window, places).is_err() {
        host.close_menu(player.uuid());
        return Err("Could not link the inventory to its saved storage.");
    }
    change_body(player.uuid(), |body| body.menu = Some(window));
    Ok(())
}

fn close_menu(host: &mut dyn ServerHost, player: PlayerRef) {
    let owner = player.uuid();
    if let Some(window) = body(owner).and_then(|body| body.menu) {
        if host.menu(owner, window).is_some() {
            host.close_menu(owner);
        }
        change_body(owner, |body| body.menu = None);
    }
}

fn transfer(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    item: &str,
    count: u16,
) -> Result<u32, &'static str> {
    let taken = inventory(player.uuid());
    let received = player
        .entity()
        .capability(host, &ENTITY_ITEMS, ())
        .ok_or("Your inventory is unavailable.")?;
    host.transaction(|host, tx| {
        let mut sent = 0;
        for slot in 0..SLOTS {
            let Some(resource) = taken.resource(host, slot) else {
                continue;
            };
            if resource.item().id(host) != item {
                continue;
            }
            let amount = taken.amount(host, slot).min(u32::from(count) - sent);
            let moved = received.insert_any(host, tx, &resource, amount);
            if taken.extract(host, tx, slot, &resource, moved) != moved {
                return Err("The inventory changed. Try again.");
            }
            sent += moved;
            if sent == u32::from(count) {
                break;
            }
        }
        Ok(sent)
    })
}

fn collect_dropped_items(host: &mut dyn ServerHost, player: PlayerRef, body: Body) {
    let Some(position) = body.entity.position(host) else {
        return;
    };
    let entities = body
        .level
        .entities_in(host, position.map(|v| v - 2.0), position.map(|v| v + 2.0))
        .unwrap_or_default();
    let storage = inventory(player.uuid());
    for entity in entities {
        let Some(item) = host.item_entity(entity) else {
            continue;
        };
        if item.owner(host) != Some(player.entity())
            || item.pickup_delay(host).is_none_or(|delay| delay > 0)
        {
            continue;
        }
        if entity.position(host).is_none_or(|at| {
            at.into_iter()
                .zip(position)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                > 4.0
        }) {
            continue;
        }
        let place = ItemPlace::ItemEntity { id: entity.id() };
        let Some(stack) = place.stack(host) else {
            continue;
        };
        let resource = ItemResource::of(&stack);
        let _ = host.transaction(|host, tx| {
            let inserted = storage.insert_any(host, tx, &resource, stack.count());
            let extracted = place.extract(host, tx, &resource, inserted);
            if inserted != extracted || inserted == 0 {
                return Err(());
            }
            Ok(())
        });
    }
}

fn summarize_item_counts(
    entries: impl Iterator<Item = (String, u32)>,
    limit: usize,
) -> Vec<String> {
    let mut totals = std::collections::BTreeMap::<String, u32>::new();
    for (id, count) in entries {
        let name = id.trim_start_matches("minecraft:").replace('_', " ");
        *totals.entry(name).or_default() += count;
    }
    totals
        .into_iter()
        .take(limit)
        .map(|(name, count)| format!("{count} {name}"))
        .collect()
}

fn notable_block(id: &str) -> bool {
    let short = id.trim_start_matches("minecraft:");
    short.ends_with("_log")
        || short.ends_with("_ore")
        || short.ends_with("_bed")
        || short.ends_with("_door")
        || short.ends_with("_planks")
        || matches!(
            short,
            "crafting_table"
                | "furnace"
                | "blast_furnace"
                | "smoker"
                | "chest"
                | "trapped_chest"
                | "barrel"
                | "water"
                | "lava"
                | "wheat"
                | "carrots"
                | "potatoes"
                | "sugar_cane"
                | "farmland"
                | "torch"
                | "glass"
                | "cobblestone"
                | "anvil"
                | "enchanting_table"
        )
}

fn build_game_context(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
    companion_entity: Option<EntityRef>,
    bot_player: Option<PlayerRef>,
    companion_mode: Option<String>,
) -> GameContext {
    let owner = player.uuid();
    let (companion_name, saved_places, memories, recent_history) = {
        let mut state = STATE.lock().unwrap();
        ensure_memory_loaded(&mut state);
        let companion_name = state
            .players
            .get(&owner)
            .and_then(|session| session.name.clone())
            .unwrap_or_else(|| "Companion".into());
        let recent_history = state
            .players
            .get(&owner)
            .map(|session| session.history.iter().cloned().collect())
            .unwrap_or_default();
        let (saved_places, memories) = state
            .memory
            .get(&owner_memory_key(owner))
            .map(|mem| {
                let places = mem
                    .places
                    .iter()
                    .map(|(k, [x, y, z])| format!("{k}: {x}, {y}, {z}"))
                    .collect();
                (places, mem.notes.clone())
            })
            .unwrap_or_default();
        (companion_name, saved_places, memories, recent_history)
    };
    let player_name = player.name(host).unwrap_or_else(|| "Player".into());
    let owner_health = host
        .living(player.entity())
        .and_then(|living| living.health(host));
    let companion_holding = companion_entity
        .and_then(|entity| host.living(entity)?.hand_item(host, Hand::Main))
        .map(|stack| stack.item().id(host));
    let companion_game_mode = bot_player
        .or(Some(player))
        .and_then(|p| p.game_mode(host))
        .map(|gm| format!("{gm:?}").to_ascii_lowercase());
    let dimension = match host
        .levels()
        .list_levels()
        .iter()
        .position(|&lvl| lvl == level)
    {
        Some(0) => "minecraft:overworld".to_string(),
        Some(1) => "minecraft:the_nether".to_string(),
        Some(2) => "minecraft:the_end".to_string(),
        _ => "unknown".to_string(),
    };
    let to_block_pos = |pos: [f64; 3]| {
        [
            pos[0].floor() as i32,
            pos[1].floor() as i32,
            pos[2].floor() as i32,
        ]
    };
    let player_pos_f64 = player.entity().position(host);
    let player_pos = player_pos_f64.map(to_block_pos);
    let companion_pos_f64 = companion_entity.and_then(|e| e.position(host));
    let companion_pos = companion_pos_f64.map(to_block_pos);
    let biome = player_pos.and_then(|pos| level.biome_at(host, pos));
    let weather = match level.weather(host) {
        Some((_, thunder)) if thunder > 0.2 => "thunderstorm".to_string(),
        Some((rain, _)) if rain > 0.2 => "rain".to_string(),
        _ => "clear".to_string(),
    };
    let time_of_day = level.day_time(host).map(|ticks| {
        let day = ticks.div_euclid(24_000);
        let phase_tick = ticks.rem_euclid(24_000);
        let phase = match phase_tick {
            0..=2_000 => "morning",
            2_001..=9_000 => "day",
            9_001..=12_500 => "afternoon",
            12_501..=13_800 => "sunset",
            13_801..=22_000 => "night",
            _ => "dawn",
        };
        format!("{phase} (tick {phase_tick}, day {day})")
    });
    let online_players = host
        .players()
        .server_players()
        .into_iter()
        .filter_map(|p| p.name(host))
        .collect();
    let companion_inventory = if let Some(bot) = bot_player {
        let slots = bot.inventory_slots(host).unwrap_or_default();
        summarize_item_counts(
            slots
                .into_iter()
                .filter(|(slot, _)| *slot < 36)
                .map(|(_, s)| (s.item().id(host), s.count())),
            36,
        )
    } else if companion_entity.is_some() {
        let items = inventory(owner);
        let mut list = Vec::new();
        for slot in 0..SLOTS {
            if let Some(resource) = items.resource(host, slot) {
                list.push((resource.item().id(host), items.amount(host, slot)));
            }
        }
        summarize_item_counts(list.into_iter(), 36)
    } else {
        Vec::new()
    };
    let companion_health = companion_entity.and_then(|e| host.living(e)?.health(host));
    let companion_food = bot_player.and_then(|b| b.food(host).map(|f| f.level));
    let mut nearby_blocks = Vec::new();
    if let Some([cx, cy, cz]) = companion_pos.or(player_pos) {
        let mut counts = std::collections::BTreeMap::<String, u32>::new();
        for dy in -3..=5 {
            for dx in -8..=8 {
                for dz in -8..=8 {
                    if let Some(st) = level.block_state(host, [cx + dx, cy + dy, cz + dz]) {
                        let id = st.block().id(host);
                        if notable_block(&id) {
                            *counts.entry(id).or_default() += 1;
                        }
                    }
                }
            }
        }
        nearby_blocks = summarize_item_counts(counts.into_iter(), 20);
    }
    let mut nearby_entities = Vec::new();
    if let Some(origin) = companion_pos_f64.or(player_pos_f64) {
        let mut counts = std::collections::BTreeMap::<String, u32>::new();
        for entity in level
            .entities_in(host, origin.map(|v| v - RANGE), origin.map(|v| v + RANGE))
            .unwrap_or_default()
        {
            if Some(entity) == companion_entity || entity == player.entity() {
                continue;
            }
            if let Some(kind) = entity.kind(host).map(|k| k.id(host)) {
                *counts.entry(kind).or_default() += 1;
            }
        }
        nearby_entities = summarize_item_counts(counts.into_iter(), 20);
    }

    let (active_goal, active_modes) = if bot_player.is_some() {
        (
            STATE
                .lock()
                .unwrap()
                .players
                .get(&owner)
                .and_then(|s| s.run.as_ref().map(|r| r.goal.clone())),
            player_bot::active_modes(owner),
        )
    } else {
        (None, Vec::new())
    };
    GameContext {
        companion_name,
        player_name: player_name.clone(),
        dimension,
        biome,
        player_pos,
        companion_pos,
        weather,
        time_of_day,
        online_players,
        companion_inventory,
        companion_health,
        companion_food,
        companion_mode,
        nearby_blocks,
        nearby_entities,
        owner_name: player_name,
        owner_health,
        companion_holding,
        companion_game_mode,
        saved_places,
        memories,
        recent_history,
        active_goal,
        active_modes,
    }
}

fn game_context(host: &mut dyn ServerHost, player: PlayerRef, current: Body) -> GameContext {
    let mode = match current.order {
        Order::Follow => "following",
        Order::Stay => "staying",
        Order::Defend | Order::Attack(_, _) => "defending",
    };
    build_game_context(
        host,
        player,
        current.level,
        Some(current.entity),
        None,
        Some(mode.to_string()),
    )
}

fn bot_game_context(host: &mut dyn ServerHost, player: PlayerRef, level: LevelRef) -> GameContext {
    let owner = player.uuid();
    let bot = player_bot::bot_player(owner, host);
    let entity = bot.map(|b| b.entity());
    let mode = player_bot::mode_label(owner);
    build_game_context(host, player, level, entity, bot, Some(mode))
}

pub(crate) fn cancel_run(owner: u128) {
    if let Some(s) = STATE.lock().unwrap().players.get_mut(&owner) {
        s.run = None;
        s.pending = None;
        s.input = None;
    }
}

pub(crate) fn finish_step(owner: u128, result: &str) {
    if let Some(run) = STATE
        .lock()
        .unwrap()
        .players
        .get_mut(&owner)
        .and_then(|s| s.run.as_mut())
    {
        run.complete(result);
    }
}

fn start_run(owner: u128, goal: String) -> String {
    let mut state = STATE.lock().unwrap();
    let s = state.players.entry(owner).or_default();
    if !s.ready {
        return "Connect Player 2 to an AI provider to run a goal.".into();
    }
    s.run = Some(crate::planner::Run::new(goal.clone(), Instant::now()));
    drop(state);
    player_bot::order(owner, false);
    format!("Working on: {goal}")
}

fn advance(host: &mut dyn ServerHost, player: PlayerRef) {
    let owner = player.uuid();
    let now = Instant::now();
    let prompt = {
        let mut state = STATE.lock().unwrap();
        let Some(s) = state.players.get_mut(&owner) else {
            return;
        };
        if !s.ready || s.input.is_some() {
            return;
        }
        if s.run.is_none()
            && s.pending.is_none()
            && !player_bot::foreground(owner)
            && let Some(i) = s.timers.iter().position(|(due, _)| *due <= now)
        {
            let (_, goal) = s.timers.remove(i);
            s.run = Some(crate::planner::Run::new(goal, now));
        }
        let Some(run) = &s.run else { return };
        if let Some(reason) = run.stop_reason(now) {
            drop(state);
            cancel_run(owner);
            player_bot::order(owner, false);
            outcome(host, player, reason.into());
            return;
        }
        if run.waiting()
            || s.pending.is_some()
            || s.last_prompt
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(800))
        {
            return;
        }
        run.prompt()
    };
    if let Err(err) = ask_provider(host, player, prompt, true) {
        cancel_run(owner);
        outcome(host, player, err.into());
    }
}

fn begin(host: &mut dyn ServerHost, player: PlayerRef, text: String) -> Result<(), &'static str> {
    if !valid_text(&text, MAX_PROMPT) {
        return Err("Enter a short, single-line message.");
    }
    {
        let speaker = player.name(host).unwrap_or_else(|| "Owner".into());
        let mut state = STATE.lock().unwrap();
        push_history(&mut state, player.uuid(), &speaker, &text);
    }
    let owner = player.uuid();
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let network = player_bot::active(owner);
    if network {
        let running = STATE
            .lock()
            .unwrap()
            .players
            .get(&owner)
            .is_some_and(|s| s.run.is_some());
        if running
            || matches!(
                lower.as_str(),
                "stay" | "stop" | "wait" | "stay here" | "end goal" | "clear goal"
            )
        {
            cancel_run(owner);
            player_bot::order(owner, false);
        }
        if matches!(lower.as_str(), "stop" | "clear timers") {
            if let Some(s) = STATE.lock().unwrap().players.get_mut(&owner) {
                s.timers.clear();
            }
            if lower == "clear timers" {
                outcome(host, player, "Timers cleared.".into());
                return Ok(());
            }
        }
        if let Some(goal) = lower
            .strip_prefix("goal ")
            .or_else(|| lower.strip_prefix("set goal to "))
        {
            let goal = trimmed[trimmed.len() - goal.len()..].to_owned();
            outcome(host, player, start_run(owner, goal));
            return Ok(());
        }
        if crate::planner::compound(&lower) && !lower.starts_with("remember ") {
            outcome(host, player, start_run(owner, text));
            return Ok(());
        }
    }
    if let Some(note) = trimmed.strip_prefix("remember ") {
        let reply = handle_memory_intent(host, player, owner, "remember", note);
        outcome(host, player, reply);
        return Ok(());
    }
    if let Some(place) = trimmed.strip_prefix("save place ") {
        let reply = handle_memory_intent(host, player, owner, "save_place", place);
        outcome(host, player, reply);
        return Ok(());
    }
    if network {
        if let Some(place) = trimmed
            .strip_prefix("go to place ")
            .or_else(|| trimmed.strip_prefix("goto place "))
        {
            let reply = handle_memory_intent(host, player, owner, "go_to_place", place);
            outcome(host, player, reply);
            return Ok(());
        }
        if lower == "modes" {
            outcome(host, player, player_bot::modes_report(owner));
            return Ok(());
        }
        if lower == "end goal" || lower == "clear goal" {
            outcome(host, player, "Goal cleared.".into());
            return Ok(());
        }
        if let Some(job) = crate::skills::Job::parse(&text) {
            outcome(host, player, player_bot::request(owner, job?));
            return Ok(());
        }
        match lower.as_str() {
            "follow" | "follow me" | "come" | "come here" => {
                outcome(host, player, player_bot::order(owner, true));
                return Ok(());
            }
            "stay" | "stop" | "wait" | "stay here" => {
                outcome(host, player, player_bot::order(owner, false));
                return Ok(());
            }
            _ => {}
        }
    }
    ask_provider(host, player, text, network)
}

fn ask_provider(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    text: String,
    network: bool,
) -> Result<(), &'static str> {
    let current = body(player.uuid());
    if current.is_none() && !network {
        return Err("Summon your companion first.");
    }
    let now = Instant::now();
    let request = {
        let mut state = STATE.lock().unwrap();
        state.next_request = state.next_request.wrapping_add(1);
        let request = state.next_request;
        let session = state.players.entry(player.uuid()).or_default();
        if !session.ready {
            return Err("Open Player 2 NPC and test your provider.");
        }
        if session.pending.is_some()
            || session
                .last_prompt
                .is_some_and(|time| now.duration_since(time) < Duration::from_millis(750))
        {
            return Err("Wait for your companion's current reply.");
        }
        session.last_prompt = Some(now);
        request
    };
    let (aimed, targets, context) = if let Some(current) = current {
        let (aimed, targets) = targets(host, player, current.level);
        (aimed, targets, Some(game_context(host, player, current)))
    } else if network && let Some(level) = player.level(host) {
        let (aimed, targets) = targets(host, player, level);
        (aimed, targets, Some(bot_game_context(host, player, level)))
    } else {
        (None, Vec::new(), None)
    };
    let message = ServerMessage::Prompt(Prompt {
        request,
        text,
        aimed_mob: targets
            .iter()
            .find(|target| Some(target.entity) == aimed)
            .map(|target| target.kind.clone()),
        nearby_mobs: targets
            .iter()
            .take(48)
            .map(|target| target.kind.clone())
            .collect(),
        context,
    });
    if !send(host, player, &message) {
        return Err("Could not reach the Player 2 NPC client mod.");
    }
    if let Some(session) = STATE.lock().unwrap().players.get_mut(&player.uuid()) {
        session.pending = Some(Pending {
            request,
            expires: now + DEADLINE,
            targets,
            aimed,
            answer: None,
        });
    }
    Ok(())
}

fn targets(
    host: &dyn ServerHost,
    player: PlayerRef,
    level: LevelRef,
) -> (Option<EntityRef>, Vec<Target>) {
    let Some(origin) = player.entity().position(host) else {
        return (None, Vec::new());
    };
    let mut nearby: Vec<_> = level
        .entities_in(host, origin.map(|v| v - RANGE), origin.map(|v| v + RANGE))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entity| {
            if is_companion(entity) {
                return None;
            }
            let kind = entity.kind(host)?.id(host);
            (hostile(&kind)
                && near(host, player, entity, RANGE)
                && host.living(entity)?.alive(host) == Some(true))
            .then_some(Target { entity, kind })
        })
        .collect();
    nearby.sort_by_key(|target| target.entity.id());
    let aimed = (|| {
        let from = player.entity().eye_position(host)?;
        let [yaw, pitch] = player
            .entity()
            .rotation(host)?
            .map(|angle| f64::from(angle).to_radians());
        let direction = [
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        ];
        let to = std::array::from_fn(|axis| from[axis] + direction[axis] * RANGE);
        let block = level.clip(host, from, to, ClipBlock::Collider, ClipFluid::None)?;
        let end = if block.miss { to } else { block.location };
        let hit = level
            .ray_trace_entities(host, from, end, 0.15, Some(player.entity()))?
            .into_iter()
            .next()?;
        nearby
            .iter()
            .any(|target| target.entity == hit.entity)
            .then_some(hit.entity)
    })();
    (aimed, nearby)
}

pub(crate) fn hostile(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:zombie"
            | "minecraft:husk"
            | "minecraft:drowned"
            | "minecraft:zombie_villager"
            | "minecraft:skeleton"
            | "minecraft:stray"
            | "minecraft:bogged"
            | "minecraft:wither_skeleton"
            | "minecraft:creeper"
            | "minecraft:spider"
            | "minecraft:cave_spider"
            | "minecraft:phantom"
            | "minecraft:silverfish"
            | "minecraft:blaze"
            | "minecraft:pillager"
            | "minecraft:vindicator"
            | "minecraft:witch"
            | "minecraft:slime"
            | "minecraft:magma_cube"
            | "minecraft:ravager"
    )
}

pub(crate) fn near(
    host: &dyn ServerHost,
    player: PlayerRef,
    entity: EntityRef,
    distance: f64,
) -> bool {
    if player.level(host) != entity.level(host) {
        return false;
    }
    player
        .entity()
        .position(host)
        .zip(entity.position(host))
        .is_some_and(|(player, entity)| {
            player
                .into_iter()
                .zip(entity)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                <= distance.powi(2)
        })
}

pub(crate) fn squared_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn hazardous_block(id: &str) -> bool {
    matches!(
        id,
        "minecraft:lava"
            | "minecraft:fire"
            | "minecraft:soul_fire"
            | "minecraft:magma_block"
            | "minecraft:cactus"
            | "minecraft:campfire"
            | "minecraft:soul_campfire"
            | "minecraft:powder_snow"
            | "minecraft:sweet_berry_bush"
            | "minecraft:wither_rose"
            | "minecraft:pointed_dripstone"
    )
}

/// Find loaded, dry, supported space; never place the companion inside a block or in mid-air.
pub(crate) fn safe_catch_up_position(
    host: &dyn ServerHost,
    level: LevelRef,
    owner: [f64; 3],
) -> Option<[f64; 3]> {
    let [x, y, z] = owner.map(|v| v.floor() as i32);
    let [min_x, min_z, max_x, max_z] = level.world_border(host)?;
    for radius in [2i32, 3, 4, 1] {
        for dy in [0, 1, -1, 2, -2, 3, -3] {
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    if dx.abs().max(dz.abs()) != radius {
                        continue;
                    }
                    let feet = [x + dx, y + dy, z + dz];
                    let floor = [feet[0], feet[1] - 1, feet[2]];
                    let head = [feet[0], feet[1] + 1, feet[2]];
                    if [floor, feet, head]
                        .into_iter()
                        .any(|p| !level.is_loaded(host, p))
                    {
                        continue;
                    }
                    if [floor, feet, head].into_iter().any(|p| {
                        level
                            .block_state(host, p)
                            .is_none_or(|state| hazardous_block(&state.block().id(host)))
                    }) {
                        continue;
                    }
                    if [feet, head].into_iter().any(|p| {
                        level
                            .fluid_state(host, p)
                            .is_none_or(|fluid| !fluid.is_empty())
                    }) {
                        continue;
                    }
                    let px = f64::from(feet[0]) + 0.5;
                    let py = f64::from(feet[1]);
                    let pz = f64::from(feet[2]) + 0.5;
                    let body = [px - 0.3, py, pz - 0.3, px + 0.3, py + 1.95, pz + 0.3];
                    if body[0] < min_x || body[2] < min_z || body[3] > max_x || body[5] > max_z {
                        continue;
                    }
                    let ground = [px - 0.25, py - 0.08, pz - 0.25, px + 0.25, py, pz + 0.25];
                    if level.has_collisions(host, body) == Some(false)
                        && level.has_collisions(host, ground) == Some(true)
                        && level
                            .entities_in(
                                host,
                                [body[0], body[1], body[2]],
                                [body[3], body[4], body[5]],
                            )
                            .is_some_and(|entities| {
                                entities
                                    .into_iter()
                                    .all(|entity| host.living(entity).is_none())
                            })
                    {
                        return Some([px, py, pz]);
                    }
                }
            }
        }
    }
    None
}

fn recovery_check(
    distance: f64,
    previous: Option<[f64; 3]>,
    current: [f64; 3],
    stuck_checks: u8,
    cooldown: u8,
) -> (u8, u8, bool) {
    let moved = previous.is_none_or(|last| squared_distance(last, current) >= 0.16);
    let stuck = if distance > STUCK_DISTANCE * STUCK_DISTANCE && !moved {
        stuck_checks.saturating_add(1)
    } else {
        0
    };
    let remaining = cooldown.saturating_sub(1);
    (
        stuck,
        remaining,
        remaining == 0
            && (distance > CATCH_UP_DISTANCE * CATCH_UP_DISTANCE || stuck >= STUCK_CHECKS),
    )
}

fn follow_owner(host: &mut dyn ServerHost, player: PlayerRef, mob: MobRef, body: Body) {
    if body.repath != 0 {
        change_body(player.uuid(), |body| body.repath -= 1);
        return;
    }
    let Some((owner_pos, mob_pos)) = player
        .entity()
        .position(host)
        .zip(body.entity.position(host))
    else {
        return;
    };
    let distance = squared_distance(owner_pos, mob_pos);
    let (stuck, cooldown, attempted) = recovery_check(
        distance,
        body.last_follow_pos,
        mob_pos,
        body.stuck_checks,
        body.catch_up_cooldown,
    );
    let mut teleported = false;
    if attempted && let Some(destination) = safe_catch_up_position(host, body.level, owner_pos) {
        mob.stop(host);
        if body.entity.teleport_to(host, destination, None) {
            body.entity.set_velocity(host, [0.0; 3]);
            body.entity.reset_fall_distance(host);
            teleported = true;
        }
    }
    if !teleported {
        if distance <= 2.5f64.powi(2) {
            mob.stop(host);
        } else {
            mob.move_to(host, owner_pos, 1.15);
        }
    }
    change_body(player.uuid(), |body| {
        body.repath = FOLLOW_REPATH_TICKS - 1;
        body.last_follow_pos = (!teleported).then_some(mob_pos);
        body.stuck_checks = if teleported { 0 } else { stuck };
        body.catch_up_cooldown = if teleported {
            CATCH_UP_COOLDOWN
        } else if attempted {
            CATCH_UP_COOLDOWN / 2
        } else {
            cooldown
        };
    });
}

fn stop_order(host: &mut dyn ServerHost, player: PlayerRef) {
    let owner = player.uuid();
    if let Some(session) = STATE.lock().unwrap().players.get_mut(&owner) {
        session.run = None;
        session.timers.clear();
        session.pending = None;
        session.input = None;
    }
    set_order(host, owner, Order::Stay);
}

fn set_order(host: &mut dyn ServerHost, owner: u128, order: Order) {
    if let Some(body) = body(owner)
        && let Some(mob) = host.mob(body.entity)
    {
        if !matches!(order, Order::Attack(..)) {
            mob.set_target(host, None);
        }
        mob.stop(host);
    }
    change_body(owner, |body| {
        body.order = order;
        body.repath = 0;
        body.last_follow_pos = None;
        body.stuck_checks = 0;
    });
}

fn apply_weather(host: &mut dyn ServerHost, level: LevelRef, weather: &str) -> String {
    let ok = match weather {
        "clear" => {
            let a = level.set_weather(host, 12000, 0, false, false);
            let b = level.set_weather_levels(host, 0.0, 0.0);
            a || b
        }
        "rain" => {
            let a = level.set_weather(host, 0, 12000, true, false);
            let b = level.set_weather_levels(host, 1.0, 0.0);
            a || b
        }
        "thunder" => {
            let a = level.set_weather(host, 0, 12000, true, true);
            let b = level.set_weather_levels(host, 1.0, 1.0);
            a || b
        }
        _ => false,
    };
    if ok {
        match weather {
            "clear" => "Cleared the weather.".into(),
            "rain" => "Started rain.".into(),
            "thunder" => "Started a thunderstorm.".into(),
            _ => "Updated the weather.".into(),
        }
    } else {
        "Could not change the weather right now.".into()
    }
}

fn apply_time(host: &mut dyn ServerHost, time: &str) -> String {
    let cmd = match time {
        "day" => "time set day",
        "noon" => "time set noon",
        "sunset" => "time set sunset",
        "night" => "time set night",
        "midnight" => "time set midnight",
        _ => "",
    };
    if !cmd.is_empty() && host.commands().run_command(cmd) {
        format!("Set time to {time}.")
    } else {
        "Could not change the time right now.".into()
    }
}

fn apply(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    current: Body,
    pending: Pending,
    intent: Intent,
) -> String {
    if player.level(host) != Some(current.level)
        || host
            .living(current.entity)
            .and_then(|body| body.alive(host))
            != Some(true)
    {
        return "Your companion is no longer here.".into();
    }
    let owner = player.uuid();
    match intent {
        Intent::Chat { text } => text,
        Intent::Follow {} => {
            set_order(host, owner, Order::Follow);
            "Following you.".into()
        }
        Intent::Stay {} | Intent::Stop {} => {
            set_order(host, owner, Order::Stay);
            "Staying here.".into()
        }
        Intent::Inventory {} => {
            let items = inventory(owner);
            let mut totals = std::collections::BTreeMap::<String, u32>::new();
            for slot in 0..SLOTS {
                if let Some(resource) = items.resource(host, slot) {
                    let name = resource
                        .item()
                        .id(host)
                        .trim_start_matches("minecraft:")
                        .replace('_', " ");
                    *totals.entry(name).or_default() += items.amount(host, slot);
                }
            }
            if totals.is_empty() {
                "My inventory is empty.".into()
            } else {
                format!(
                    "I am carrying: {}.",
                    totals
                        .iter()
                        .map(|(name, count)| format!("{count} {name}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        Intent::GiveAll {} => {
            if !near(host, player, current.entity, 8.0) {
                return "Move closer to your companion.".into();
            }
            let carried = inventory(owner);
            let Some(received) = player.entity().capability(host, &ENTITY_ITEMS, ()) else {
                return "Your inventory is unavailable.".into();
            };
            let moved = host.transaction(|host, tx| {
                let mut total = 0u32;
                for slot in 0..SLOTS {
                    let Some(resource) = carried.resource(host, slot) else {
                        continue;
                    };
                    let amount = carried.amount(host, slot);
                    let inserted = received.insert_any(host, tx, &resource, amount);
                    if carried.extract(host, tx, slot, &resource, inserted) != inserted {
                        return Err(());
                    }
                    total += inserted;
                }
                Ok(total)
            });
            match moved {
                Ok(0) => {
                    "I have nothing I can give you; my inventory may be empty or yours full.".into()
                }
                Ok(n) => format!("Gave you {n} items from my inventory."),
                Err(()) => "The inventory changed; please try again.".into(),
            }
        }
        Intent::Defend {} => {
            set_order(host, owner, Order::Defend);
            "I will defend you from nearby hostile mobs.".into()
        }
        Intent::SetWeather { weather } => apply_weather(host, current.level, &weather),
        Intent::SetTime { time } => apply_time(host, &time),
        Intent::Transfer { item, count } => {
            if !near(host, player, current.entity, 8.0) {
                return "Move closer to your companion.".into();
            }
            match transfer(host, player, &item, count) {
                Ok(sent) => {
                    let missing = u32::from(count).saturating_sub(sent);
                    let created = if missing > 0 {
                        let Some(key) = Identifier::parse(&item)
                            .ok()
                            .and_then(|id| host.item_key(&id))
                        else {
                            return format!(
                                "I don't recognize {item}; gave you {sent} from my inventory."
                            );
                        };
                        let Some(received) = player.entity().capability(host, &ENTITY_ITEMS, ())
                        else {
                            return "Your inventory is unavailable.".into();
                        };
                        let resource = ItemResource::of(&ItemStack::of(key));
                        host.transaction(|host, tx| {
                            Ok::<_, ()>(received.insert_any(host, tx, &resource, missing))
                        })
                        .unwrap_or(0)
                    } else {
                        0
                    };
                    format!(
                        "Gave you {} of {count} {}: {sent} from my inventory and {created} created.",
                        sent + created,
                        item.trim_start_matches("minecraft:").replace('_', " ")
                    )
                }
                Err(error) => error.into(),
            }
        }
        Intent::Attack { mob } => {
            let Some(target) = select_target(&pending, &mob) else {
                return "Which mob? Look at a nearby hostile mob and ask again.".into();
            };
            let Some(victim) = host.living(target.entity).filter(|victim| {
                victim.alive(host) == Some(true) && near(host, player, target.entity, RANGE)
            }) else {
                return "That mob is no longer within reach.".into();
            };
            let enabled = host
                .mob(current.entity)
                .is_some_and(|mob| mob.set_target(host, Some(victim)));
            if !enabled {
                return "Could not reach that mob.".into();
            }
            set_order(
                host,
                owner,
                Order::Attack(target.entity, Instant::now() + Duration::from_secs(25)),
            );
            format!(
                "Going after the {}.",
                target
                    .kind
                    .trim_start_matches("minecraft:")
                    .replace('_', " ")
            )
        }
        Intent::Status {} => {
            let hp = host
                .living(current.entity)
                .and_then(|l| Some((l.health(host)?, l.max_health(host)?)))
                .map(|(h, m)| format!("{h:.1}/{m:.0} HP"))
                .unwrap_or_else(|| "unknown HP".into());
            format!("Companion status: {hp}.")
        }
        Intent::Remember { note } => handle_memory_intent(host, player, owner, "remember", &note),
        Intent::SavePlace { name } => handle_memory_intent(host, player, owner, "save_place", &name),
        Intent::GoToPlace { name } => handle_memory_intent(host, player, owner, "go_to_place", &name),
        Intent::Locate{..} |
        Intent::GoToTarget{..} |
        Intent::FollowTarget{..} |
        Intent::GivePlayer{..} |
        Intent::AttackPlayer{..} |
        Intent::BlockAt{..} |
        Intent::ScanBlocks{..} |
        Intent::FillBlocks{..} |
        Intent::CraftingPlan{..} |
        Intent::ClearFurnace{..} |
        Intent::UseOn{..} |
        Intent::Consume{..} |
        Intent::SetTimer{..} |
        Intent::MessageBot{..} |
        Intent::TendFarm{..} |
        Intent::ShowTrades{..} |
        Intent::Trade{..} |
        Intent::Quiet{..} |
        Intent::Restart{..} |
        Intent::CollectDrops {}
        | Intent::Hunt { .. }
        | Intent::Deposit { .. }
        | Intent::Mine { .. }
        | Intent::Place { .. }
        | Intent::Build { .. }
        | Intent::Activate { .. }
        | Intent::Explore { .. }
        | Intent::Craft { .. }
        | Intent::Smelt { .. }
        | Intent::Eat {}
        | Intent::Equip { .. }
        | Intent::GoTo { .. }
        | Intent::Sleep {}
        | Intent::Chest { .. }
        | Intent::MoveAway { .. }
        | Intent::Discard { .. }
        | Intent::DigDown { .. }
        | Intent::GoToSurface {}
        | Intent::ViewChest {}
        | Intent::SetMode { .. }
        | Intent::Goal { .. }
        | Intent::EndGoal {}
        | Intent::NearbyBlocks {}
        | Intent::Entities {}
        | Intent::Modes {}
        | Intent::LookAt { .. }
        | Intent::Craftable {} => {
            "Summon PlayerTwo (/companion bot) to mine, craft, build, smelt, eat, sleep, or use chests.".into()
        }
        Intent::ClearChat {} => {
            if let Some(session) = STATE.lock().unwrap().players.get_mut(&owner) {
                session.history.clear();
            }
            "Cleared conversation history.".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catch_up_waits_for_stuck_or_distance_and_respects_cooldown() {
        let start = [0.0, 64.0, 0.0];
        assert!(!recovery_check(16.0, Some(start), start, 20, 0).2);
        assert!(!recovery_check(100.0, Some(start), [1.0, 64.0, 0.0], 9, 0).2);
        assert!(recovery_check(100.0, Some(start), start, 9, 0).2);
        assert!(recovery_check(33.0 * 33.0, None, start, 0, 0).2);
        assert!(!recovery_check(33.0 * 33.0, None, start, 0, 2).2);
    }

    #[test]
    fn dimension_travel_preserves_follow_and_defend_but_respects_stay() {
        assert!(matches!(travel_order(Order::Follow), Some(Order::Follow)));
        assert!(matches!(travel_order(Order::Defend), Some(Order::Defend)));
        assert!(travel_order(Order::Stay).is_none());
    }

    #[test]
    fn dangerous_landing_blocks_are_rejected() {
        for block in [
            "minecraft:lava",
            "minecraft:cactus",
            "minecraft:magma_block",
            "minecraft:powder_snow",
        ] {
            assert!(hazardous_block(block));
        }
        assert!(!hazardous_block("minecraft:stone"));
    }

    #[test]
    fn stale_and_duplicate_provider_results_cannot_be_applied() {
        let mut session = Session {
            pending: Some(Pending {
                request: 8,
                expires: Instant::now() + DEADLINE,
                targets: vec![],
                aimed: None,
                answer: None,
            }),
            ..Session::default()
        };
        assert!(pending_request(&mut session, 7).is_none());
        pending_request(&mut session, 8).unwrap().answer = Some(Ok(Intent::Follow {}));
        assert!(pending_request(&mut session, 8).is_none());
        let pending = session.pending.as_mut().unwrap();
        pending.answer = None;
        pending.expires = Instant::now();
        assert!(pending_request(&mut session, 8).is_none());
    }

    #[test]
    fn player_and_passive_targets_are_excluded() {
        assert!(hostile("minecraft:zombie"));
        assert!(!hostile("minecraft:player"));
        assert!(!hostile("minecraft:villager"));
    }
}

pub(crate) fn apply_appearance(
    host: &mut dyn ServerHost,
    owner: u128,
    bot: PlayerRef,
    joined: bool,
) {
    let (mut name, mut skin) = {
        let mut state = STATE.lock().unwrap();
        let Some(session) = state.players.get_mut(&owner) else {
            return;
        };
        if !joined
            && (!session.appearance_dirty
                || session
                    .last_refresh
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2)))
        {
            return;
        }
        session.appearance_dirty = false;
        session.last_refresh = Some(Instant::now());
        (session.name.clone(), session.skin.clone())
    };
    if let Some(ref n) = name {
        let _ = COMPANION_NAME.set(host, Holder::Player(owner), n.clone());
    } else if joined
        && let Ok(Some(saved)) = COMPANION_NAME.get_existing(host, Holder::Player(owner))
        && !saved.trim().is_empty()
    {
        if let Some(session) = STATE.lock().unwrap().players.get_mut(&owner) {
            session.name = Some(saved.clone());
        }
        name = Some(saved);
    }
    if let Some(ref s) = skin {
        if let Ok(encoded) = ::serde_json::to_string(s) {
            let _ = COMPANION_SKIN.set(host, Holder::Player(owner), encoded);
        }
    } else if joined
        && let Ok(Some(saved)) = COMPANION_SKIN.get_existing(host, Holder::Player(owner))
        && let Ok(parsed) = ::serde_json::from_str::<(String, Option<String>)>(&saved)
    {
        if let Some(session) = STATE.lock().unwrap().players.get_mut(&owner) {
            session.skin = Some(parsed.clone());
        }
        skin = Some(parsed);
    }
    if let Some(name) = name {
        let clean = name.trim();
        if !clean.is_empty() {
            let label = format!("{clean} (Bot)");
            let _ = bot.set_nickname(host, Some(&label));
            let _ = bot
                .entity()
                .set_custom_name(host, Some(Text::literal(label)));
            let team_id = format!("p2_{:08x}", (owner & 0xffff_ffff) as u32);
            let team = host.team(&team_id).or_else(|| host.add_team(&team_id).ok());
            if let Some(team) = team {
                let _ = host.team_set_color(team.clone(), Some(TeamColor::Aqua));
                let _ = host.team_join(team, ScoreHolder::Player(bot));
                let prefix = if clean.eq_ignore_ascii_case("PlayerTwo")
                    || clean.eq_ignore_ascii_case("Companion")
                {
                    "\"\"".to_string()
                } else {
                    ::serde_json::json!({
                        "text": format!("[{clean}] "),
                        "color": "aqua"
                    })
                    .to_string()
                };
                let _ = host
                    .commands()
                    .run_command(&format!("team modify {team_id} prefix {prefix}"));
            }
        }
    }
    let (value, signature) = match skin {
        Some((v, s)) => (v, s),
        None if joined => (
            crate::protocol::DEFAULT_SKIN_VALUE.to_string(),
            Some(crate::protocol::DEFAULT_SKIN_SIGNATURE.to_string()),
        ),
        None => return,
    };
    if bot.set_profile_property(host, "textures", &value, signature.as_deref()) {
        bot.refresh(host);
    }
}

pub(crate) fn network_input(host: &mut dyn ServerHost, player: PlayerRef) {
    let owner = player.uuid();
    let (input, reply) = {
        let mut state = STATE.lock().unwrap();
        let Some(session) = state.players.get_mut(&owner) else {
            return;
        };
        let done = session
            .pending
            .as_ref()
            .is_some_and(|p| p.answer.is_some() || Instant::now() >= p.expires);
        (
            session.input.take(),
            if done { session.pending.take() } else { None },
        )
    };
    if let Some(input) = input {
        if let Err(error) = begin(host, player, input) {
            tell(host, player, error);
        }
        return;
    }
    if let Some(p) = reply {
        let answer = p.answer.filter(|_| Instant::now() < p.expires);
        let mut nested = false;
        if let Some(s) = STATE.lock().unwrap().players.get_mut(&owner)
            && let Some(run) = s.run.as_mut()
        {
            match &answer {
                Some(Ok(Intent::Goal { .. })) => {
                    nested = true;
                    s.run = None;
                }
                Some(Ok(
                    Intent::Chat { .. }
                    | Intent::EndGoal {}
                    | Intent::Stay {}
                    | Intent::Stop {}
                    | Intent::Follow {}
                    | Intent::Defend {},
                ))
                | None
                | Some(Err(_)) => s.run = None,
                Some(Ok(intent)) => run.start(intent.clone()),
            }
        }
        let text = match answer {
            Some(Ok(Intent::Follow {})) => player_bot::order(owner, true),
            Some(Ok(Intent::Stay {} | Intent::Stop {})) => player_bot::order(owner, false),
            Some(Ok(Intent::Chat { text })) => text,
            Some(Ok(Intent::Inventory {})) => player_bot::request(owner, crate::skills::Job::List),
            Some(Ok(Intent::Status {})) => player_bot::request(owner, crate::skills::Job::Status),
            Some(Ok(Intent::GiveAll {})) => player_bot::request(
                owner,
                crate::skills::Job::Transfer {
                    item: None,
                    limit: u32::MAX,
                    deposit: false,
                },
            ),
            Some(Ok(Intent::CollectDrops {})) => player_bot::request(
                owner,
                crate::skills::Job::Drops {
                    start: None,
                    remaining: 100,
                },
            ),
            Some(Ok(Intent::Transfer { item, count })) => player_bot::request(
                owner,
                crate::skills::Job::Transfer {
                    item: Some(item),
                    limit: u32::from(count),
                    deposit: false,
                },
            ),
            Some(Ok(Intent::Deposit { item, count })) => player_bot::request(
                owner,
                crate::skills::Job::Transfer {
                    item: Some(item),
                    limit: u32::from(count),
                    deposit: true,
                },
            ),
            Some(Ok(Intent::Defend {})) => {
                player_bot::request(owner, crate::skills::Job::combat_defend())
            }
            Some(Ok(Intent::Attack { mob })) => {
                player_bot::request(owner, crate::skills::Job::combat_attack(mob))
            }
            Some(Ok(Intent::Hunt { mob })) => {
                player_bot::request(owner, crate::skills::Job::combat_hunt(mob))
            }
            Some(Ok(Intent::Mine { block, count })) => {
                match crate::skills::Job::from_mine(&block, count) {
                    Ok(job) => player_bot::request(owner, job),
                    Err(e) => e.into(),
                }
            }
            Some(Ok(Intent::Place { block, count })) => {
                player_bot::request(owner, crate::skills::Job::place(&block, count))
            }
            Some(Ok(Intent::Build {
                structure,
                material,
            })) => player_bot::request(owner, crate::skills::Job::build(&structure, &material)),
            Some(Ok(Intent::Activate { block })) => {
                player_bot::request(owner, crate::skills::Job::activate(&block))
            }
            Some(Ok(Intent::Explore { distance })) => {
                player_bot::request(owner, crate::skills::Job::explore(distance))
            }
            Some(Ok(Intent::Craft { item, count })) => {
                player_bot::request(owner, crate::skills::Job::craft(&item, count))
            }
            Some(Ok(Intent::Smelt { item, count })) => {
                player_bot::request(owner, crate::skills::Job::smelt(&item, count))
            }
            Some(Ok(Intent::Eat {})) => player_bot::request(owner, crate::skills::Job::eat()),
            Some(Ok(Intent::Equip { item })) => {
                player_bot::request(owner, crate::skills::Job::equip(&item))
            }
            Some(Ok(Intent::GoTo { x, y, z })) => {
                player_bot::request(owner, crate::skills::Job::goto([x, y, z]))
            }
            Some(Ok(Intent::Sleep {})) => player_bot::request(owner, crate::skills::Job::sleep()),
            Some(Ok(Intent::Chest { mode, item, count })) => {
                player_bot::request(owner, crate::skills::Job::chest(&mode, &item, count))
            }
            Some(Ok(Intent::SetWeather { weather })) => player
                .level(host)
                .map(|lvl| apply_weather(host, lvl, &weather))
                .unwrap_or_else(|| "Weather unavailable.".into()),
            Some(Ok(Intent::SetTime { time })) => apply_time(host, &time),
            Some(Ok(Intent::MoveAway { distance })) => {
                player_bot::request(owner, crate::skills::Job::move_away(distance))
            }
            Some(Ok(Intent::Discard { item, count })) => {
                player_bot::request(owner, crate::skills::Job::discard(&item, count))
            }
            Some(Ok(Intent::DigDown { depth })) => {
                player_bot::request(owner, crate::skills::Job::dig_down(depth))
            }
            Some(Ok(Intent::GoToSurface {})) => {
                player_bot::request(owner, crate::skills::Job::go_to_surface())
            }
            Some(Ok(Intent::ViewChest {})) => {
                player_bot::request(owner, crate::skills::Job::view_chest())
            }
            Some(Ok(Intent::SetMode { mode, on })) => player_bot::set_mode(owner, &mode, on),
            Some(Ok(Intent::Goal { .. })) if nested => {
                "Stopped because the planner requested another goal.".into()
            }
            Some(Ok(Intent::Goal { goal })) => start_run(owner, goal),
            Some(Ok(Intent::EndGoal {})) => "Goal ended.".into(),
            Some(Ok(Intent::Remember { note })) => {
                handle_memory_intent(host, player, owner, "remember", &note)
            }
            Some(Ok(Intent::SavePlace { name })) => {
                handle_memory_intent(host, player, owner, "save_place", &name)
            }
            Some(Ok(Intent::GoToPlace { name })) => {
                handle_memory_intent(host, player, owner, "go_to_place", &name)
            }
            Some(Ok(Intent::NearbyBlocks {})) => {
                player_bot::request(owner, crate::skills::Job::nearby_blocks())
            }
            Some(Ok(Intent::Entities {})) => {
                player_bot::request(owner, crate::skills::Job::entities())
            }
            Some(Ok(Intent::Modes {})) => player_bot::modes_report(owner),
            Some(Ok(Intent::ClearChat {})) => {
                if let Some(session) = STATE.lock().unwrap().players.get_mut(&owner) {
                    session.history.clear();
                }
                "Cleared conversation history.".into()
            }
            Some(Ok(Intent::LookAt { target })) => {
                player_bot::request(owner, crate::skills::Job::look_at(&target))
            }
            Some(Ok(Intent::Craftable {})) => {
                player_bot::request(owner, crate::skills::Job::craftable())
            }
            Some(Ok(Intent::SetTimer { seconds, text })) => {
                let mut state = STATE.lock().unwrap();
                let s = state.players.entry(owner).or_default();
                if s.timers.len() >= 3 {
                    "Three timers are already scheduled.".into()
                } else {
                    s.timers
                        .push((Instant::now() + Duration::from_secs(seconds.into()), text));
                    format!("Scheduled a check in {seconds} seconds.")
                }
            }
            Some(Ok(Intent::MessageBot { name, text })) => message_bot(host, owner, &name, &text),
            Some(Ok(Intent::Quiet {})) => {
                cancel_run(owner);
                "Autonomous prompts stopped. Current action continues.".into()
            }
            Some(Ok(Intent::Restart {})) => {
                dismiss(owner);
                "Dismissed. Summon again to reconnect.".into()
            }
            Some(Ok(intent)) => player_bot::request(owner, crate::skills::Job::tool(intent)),
            _ => "No reply from the provider.".into(),
        };
        if !player_bot::foreground(owner) {
            finish_step(owner, &text);
        }
        outcome(host, player, text);
    }
    advance(host, player);
}

pub fn tick(host: &mut dyn ServerHost, level: LevelRef) {
    player_bot::tick(host, level);
    let (cleanup, owners) = {
        let mut state = STATE.lock().unwrap();
        let mut cleanup = Vec::new();
        state.removal.retain(|&(owner, body)| {
            if body.level == level {
                cleanup.push((owner, body));
                false
            } else {
                true
            }
        });
        let owners: Vec<_> = state
            .players
            .iter()
            .filter_map(|(&owner, session)| {
                session
                    .body
                    .filter(|body| body.level == level)
                    .map(|body| (owner, body))
            })
            .collect();
        (cleanup, owners)
    };
    let travelling: Vec<_> = {
        let state = STATE.lock().unwrap();
        let now = Instant::now();
        state
            .players
            .iter()
            .filter_map(|(&owner, session)| {
                let order = session.travel?;
                if session.body.is_some() || session.travel_retry.is_some_and(|next| next > now) {
                    return None;
                }
                Some((owner, order))
            })
            .collect()
    };
    for (owner, order) in travelling {
        let Some(player) = host
            .player(owner)
            .filter(|player| player.level(host) == Some(level))
        else {
            continue;
        };
        if let Some(session) = STATE.lock().unwrap().players.get_mut(&owner) {
            session.travel_retry = Some(Instant::now() + Duration::from_secs(1));
        }
        let Some(position) = player
            .entity()
            .position(host)
            .and_then(|pos| safe_catch_up_position(host, level, pos))
        else {
            continue;
        };
        if summon_at(host, player, position, order).is_ok() {
            if let Some(session) = STATE.lock().unwrap().players.get_mut(&owner) {
                session.travel = None;
                session.travel_retry = None;
            }
        }
    }
    for (owner, body) in cleanup {
        if let Some(window) = body.menu
            && host.menu(owner, window).is_some()
        {
            host.close_menu(owner);
        }
        body.entity.discard(host);
    }
    for (owner, current) in owners {
        let Some(player) = host
            .player(owner)
            .filter(|player| player.level(host) == Some(level))
        else {
            dismiss(owner);
            continue;
        };
        let Some(mob) = host.mob(current.entity) else {
            if matches!(current.order, Order::Follow | Order::Defend) && current.missing_ticks >= 40
            {
                let mut state = STATE.lock().unwrap();
                if let Some(session) = state.players.get_mut(&owner)
                    && let Some(body) = session.body.take()
                {
                    session.travel = Some(body.order);
                    session.travel_retry = None;
                    session.run = None;
                    session.timers.clear();
                    session.pending = None;
                    session.input = None;
                    state.removal.push((owner, body));
                }
            } else {
                change_body(owner, |body| {
                    body.missing_ticks = body.missing_ticks.saturating_add(1)
                });
            }
            continue;
        };
        match mob.living().alive(host) {
            Some(true) => {
                if current.missing_ticks != 0 {
                    change_body(owner, |body| body.missing_ticks = 0);
                }
            }
            Some(false) => {
                dismiss(owner);
                continue;
            }
            None => {
                continue;
            }
        }
        if !current.configured {
            configure(host, player, mob);
        }
        if current.pickup_tick == 0 {
            collect_dropped_items(host, player, current);
            change_body(owner, |body| body.pickup_tick = 9);
        } else {
            change_body(owner, |body| body.pickup_tick -= 1);
        }
        if current.menu.is_some() && !near(host, player, current.entity, 8.0) {
            close_menu(host, player);
        }
        if current.open_inventory {
            change_body(owner, |body| body.open_inventory = false);
            if let Err(error) = open_menu(host, player, current.entity) {
                tell(host, player, error);
            }
        }
        let (input, pending, rename) = {
            let mut state = STATE.lock().unwrap();
            let Some(session) = state.players.get_mut(&owner) else {
                continue;
            };
            let answer = if session
                .pending
                .as_ref()
                .is_some_and(|p| p.answer.is_some() || p.expires <= Instant::now())
            {
                session.pending.take()
            } else {
                None
            };
            let rename = if std::mem::take(&mut session.name_dirty) {
                session.name.clone()
            } else {
                None
            };
            (session.input.take(), answer, rename)
        };
        if let Some(name) = rename {
            let _ = current
                .entity
                .set_custom_name(host, Some(Text::literal(name)));
        }
        if let Some(mut pending) = pending {
            let answer = if pending.expires <= Instant::now() {
                "The provider timed out. Try again.".to_string()
            } else if let Some(Ok(intent)) = pending.answer.take() {
                apply(host, player, current, pending, intent)
            } else {
                "Could not get a provider reply. Check the desktop app.".into()
            };
            outcome(host, player, answer);
        }
        if let Some(input) = input
            && let Err(error) = begin(host, player, input)
        {
            tell(host, player, error);
        }
        let Some(next) = body(owner) else {
            continue;
        };
        match next.order {
            Order::Stay => {}
            Order::Defend => {
                let threatened = targets(host, player, level)
                    .1
                    .into_iter()
                    .filter(|target| {
                        host.mob(target.entity)
                            .and_then(|mob| mob.target(host))
                            .is_some_and(|victim| victim.entity() == player.entity())
                            || host
                                .living(player.entity())
                                .and_then(|living| living.last_attacker(host))
                                == Some(target.entity)
                    })
                    .min_by_key(|target| target.entity.id());
                if let Some(target) = threatened {
                    if let Some(victim) = host.living(target.entity) {
                        mob.set_target(host, Some(victim));
                    }
                } else {
                    mob.set_target(host, None);
                    follow_owner(host, player, mob, next);
                }
            }
            Order::Follow => follow_owner(host, player, mob, next),
            Order::Attack(target, expires) => {
                let target_alive =
                    host.living(target).and_then(|living| living.alive(host)) == Some(true);
                if !target_alive || expires <= Instant::now() || !near(host, player, target, RANGE)
                {
                    set_order(host, owner, Order::Stay);
                    tell(
                        host,
                        player,
                        if target_alive {
                            "Stopped chasing the mob."
                        } else {
                            "The mob is gone."
                        },
                    );
                }
            }
        }
    }
}

fn message_bot(host: &mut dyn ServerHost, owner: u128, name: &str, text: &str) -> String {
    let mut delivered = 0;
    for id in player_bot::recipients(owner, name) {
        if let Some(player) = host.player(id) {
            outcome(
                host,
                player,
                format!("Message from another companion: {text}"),
            );
            delivered += 1;
        }
    }
    format!("Delivered to {delivered} companion(s).")
}
