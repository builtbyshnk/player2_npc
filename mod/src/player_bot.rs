//! Optional per-owner player slots for a dedicated, offline, whitelisted Overworld.
use crate::server::{outcome, safe_catch_up_position};
use crate::skills::{Job, Step};
use mod_api::{ClipBlock, ClipFluid, HostTransaction, LevelRef, PlayerRef, ServerHost, Text};
use std::{
    io::Write,
    process::{Child, Command as Process, Stdio},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use md5::{Digest, Md5};

fn offline_id(name: &str) -> u128 {
    let mut hash = Md5::digest(format!("OfflinePlayer:{name}"));
    hash[6] = (hash[6] & 15) | 0x30;
    hash[8] = (hash[8] & 63) | 0x80;
    u128::from_be_bytes(hash.into())
}

struct Slot {
    owner: String,
    owner_id: u128,
    name: String,
    id: u128,
    admit: AtomicBool,
    respawned: AtomicBool,
    bot: Mutex<Option<Bot>>,
}

#[derive(serde::Deserialize)]
struct Config {
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    companions: std::collections::BTreeMap<String, String>,
    executable: String,
    resources: String,
    port: u16,
}
static CONFIG: LazyLock<Option<Config>> = LazyLock::new(|| {
    let path = "/data/player2-bot.json";
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| eprintln!("{path}: {e}"))
            .ok(),
        Err(_) => None,
    }
});
fn slots(config: &Config) -> Result<Vec<Slot>, &'static str> {
    let mut seen = std::collections::HashSet::new();
    let mut result = vec![];
    for (owner, name) in config
        .owner
        .iter()
        .map(|o| (o.as_str(), "PlayerTwo"))
        .chain(
            config
                .companions
                .iter()
                .map(|(o, n)| (o.as_str(), n.as_str())),
        )
    {
        for value in [owner, name] {
            if !(1..=16).contains(&value.len())
                || !value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || !seen.insert(value.to_ascii_lowercase())
            {
                return Err("Use distinct, valid player and bot usernames.");
            }
        }
        result.push(Slot {
            owner: owner.into(),
            owner_id: offline_id(owner),
            name: name.into(),
            id: offline_id(name),
            admit: AtomicBool::new(false),
            respawned: AtomicBool::new(false),
            bot: Mutex::new(None),
        });
    }
    Ok(result)
}
static SLOTS: LazyLock<Vec<Slot>> = LazyLock::new(|| {
    CONFIG
        .as_ref()
        .and_then(|c| {
            slots(c)
                .map_err(|e| eprintln!("player2-bot.json: {e}"))
                .ok()
        })
        .unwrap_or_default()
});
fn owned(owner: u128) -> Option<&'static Slot> {
    SLOTS.iter().find(|s| s.owner_id == owner)
}
pub fn is_bot(id: u128) -> bool {
    SLOTS.iter().any(|s| s.id == id)
}
pub fn respawned(id: u128) {
    if let Some(s) = SLOTS.iter().find(|s| s.id == id) {
        s.respawned.store(true, Ordering::Release);
    }
}
struct BotModes {
    self_defense: bool,
    cowardice: bool,
    hunting: bool,
    item_collecting: bool,
    torch_placing: bool,
    elbow_room: bool,
    idle_staring: bool,
    unstuck: bool,
    self_preservation: bool,
    hug_arms: bool,
}

impl Default for BotModes {
    fn default() -> Self {
        Self {
            self_defense: true,
            cowardice: false,
            hunting: false,
            item_collecting: true,
            torch_placing: false,
            elbow_room: false,
            idle_staring: true,
            unstuck: true,
            self_preservation: true,
            hug_arms: false,
        }
    }
}

impl BotModes {
    fn set(&mut self, mode: &str, on: bool) -> bool {
        match mode {
            "self_defense" => self.self_defense = on,
            "cowardice" => self.cowardice = on,
            "hunting" => self.hunting = on,
            "item_collecting" => self.item_collecting = on,
            "torch_placing" => self.torch_placing = on,
            "elbow_room" => self.elbow_room = on,
            "idle_staring" => self.idle_staring = on,
            "unstuck" => self.unstuck = on,
            "self_preservation" => self.self_preservation = on,
            "hug_arms" => self.hug_arms = on,
            _ => return false,
        }
        true
    }

    fn active_list(&self) -> Vec<String> {
        [
            ("self_defense", self.self_defense),
            ("cowardice", self.cowardice),
            ("hunting", self.hunting),
            ("item_collecting", self.item_collecting),
            ("torch_placing", self.torch_placing),
            ("elbow_room", self.elbow_room),
            ("idle_staring", self.idle_staring),
            ("unstuck", self.unstuck),
            ("self_preservation", self.self_preservation),
            ("hug_arms", self.hug_arms),
        ]
        .into_iter()
        .filter_map(|(k, on)| on.then(|| k.to_string()))
        .collect()
    }

    fn summary(&self) -> String {
        let pairs = [
            ("self_defense", self.self_defense),
            ("cowardice", self.cowardice),
            ("hunting", self.hunting),
            ("item_collecting", self.item_collecting),
            ("torch_placing", self.torch_placing),
            ("elbow_room", self.elbow_room),
            ("idle_staring", self.idle_staring),
            ("unstuck", self.unstuck),
            ("self_preservation", self.self_preservation),
            ("hug_arms", self.hug_arms),
        ];
        let items: Vec<String> = pairs
            .into_iter()
            .map(|(k, v)| format!("{k}: {}", if v { "on" } else { "off" }))
            .collect();
        format!("Modes: {}", items.join(", "))
    }
}

struct Bot {
    identity: &'static Slot,
    child: Child,
    controls: std::sync::mpsc::SyncSender<String>,
    job: Option<Job>,
    next_update: Instant,
    last_mode_tick: Instant,
    collect_cooldown_until: Instant,
    torch_cooldown_until: Instant,
    gear_check_at: Instant,
    silent_job: bool,
    recovery: Recovery,
    started: Instant,
    placed: bool,
    walking: bool,
    listed: bool,
    closing: bool,
    modes: BotModes,
}
pub fn enabled(name: &str) -> bool {
    SLOTS.iter().any(|s| s.owner.eq_ignore_ascii_case(name))
}
pub fn admit(name: &str) -> bool {
    SLOTS
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(name))
        .is_none_or(|s| s.name == name && s.admit.swap(false, Ordering::AcqRel))
}
pub fn active(owner: u128) -> bool {
    owned(owner).is_some_and(|s| s.bot.lock().unwrap().as_ref().is_some_and(|b| !b.closing))
}

impl Bot {
    fn control(&mut self, walk: bool) {
        self.recovery = Recovery::default();
        self.walking = walk;
        self.job = None;
        self.silent_job = false;
        self.next_update = Instant::now();
    }
    fn update(&mut self, position: [f64; 3]) {
        if self.next_update <= Instant::now() {
            // Never block the game thread on a stalled child.
            let [x, y, z] = position;
            if self
                .controls
                .try_send(format!("{} {x} {y} {z}", self.walking))
                .is_ok()
            {
                self.next_update = Instant::now() + Duration::from_millis(100);
            }
        }
    }
    fn close(&mut self) {
        self.identity.admit.store(false, Ordering::Release);
        self.closing = true;

        let _ = self.child.kill();
    }
    fn unlist(&mut self, host: &mut dyn ServerHost) {
        if self.listed && host.whitelist_remove(self.identity.id) {
            self.listed = false;
        }
    }
}
pub fn summon(host: &mut dyn ServerHost, player: PlayerRef) -> Result<&'static str, &'static str> {
    let config = CONFIG.as_ref().ok_or("Player bot not configured.")?;
    let identity = owned(player.uuid()).ok_or("Check the exact owner name in player2-bot.json.")?;
    let mut slot = identity.bot.lock().unwrap();
    if let Some(bot) = slot.as_mut() {
        if !bot.closing {
            bot.placed = false;
            bot.started = Instant::now();
            bot.walking = true;
            return Ok("Recalling PlayerTwo.");
        }
        return Err("PlayerTwo is busy. Try again shortly.");
    }
    if player.level(host) != host.levels().list_levels().first().copied() {
        return Err("Summon PlayerTwo in the Overworld.");
    }
    if host.player(identity.id).is_some() || !host.whitelist_add(identity.id, &identity.name) {
        return Err("PlayerTwo's slot is unavailable. Check the server whitelist.");
    }
    identity.respawned.store(false, Ordering::Release);
    identity.admit.store(true, Ordering::Release);
    let child = Process::new(&config.executable)
        .arg(config.port.to_string())
        .arg(&identity.name)
        .arg(&identity.owner)
        .arg(&config.resources)
        .env("PLAYER2_MANAGED", "1")
        .stdin(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            identity.admit.store(false, Ordering::Release);
            host.whitelist_remove(identity.id);
            eprintln!("PlayerTwo launch: {e}");
            return Err("PlayerTwo could not start.");
        }
    };
    let mut pipe = child.stdin.take().expect("piped bot stdin");
    let (controls, rx) = std::sync::mpsc::sync_channel::<String>(2);
    std::thread::spawn(move || {
        for line in rx {
            if writeln!(pipe, "{line}").is_err() {
                break;
            }
        }
    });
    *slot = Some(Bot {
        controls,
        job: None,
        next_update: Instant::now(),
        last_mode_tick: Instant::now(),
        collect_cooldown_until: Instant::now(),
        torch_cooldown_until: Instant::now(),
        gear_check_at: Instant::now(),
        silent_job: false,
        recovery: Recovery::default(),
        identity,
        child,
        started: Instant::now(),
        placed: false,
        walking: true,
        listed: true,
        closing: false,
        modes: BotModes::default(),
    });
    Ok("PlayerTwo is joining.")
}
pub fn bot_player(owner: u128, host: &dyn ServerHost) -> Option<PlayerRef> {
    let identity = owned(owner)?;
    let slot = identity.bot.lock().unwrap();
    slot.as_ref().filter(|b| b.placed && !b.closing)?;
    host.player(identity.id)
}
pub fn mode_label(owner: u128) -> String {
    let Some(identity) = owned(owner) else {
        return "idle".into();
    };
    let slot = identity.bot.lock().unwrap();
    let Some(bot) = slot.as_ref().filter(|b| !b.closing) else {
        return "idle".into();
    };
    if !bot.placed {
        return "joining".into();
    }
    if let Some(job) = bot.job.as_ref() {
        return job.label();
    }
    if bot.walking {
        "following".into()
    } else {
        "staying".into()
    }
}
pub fn request(owner: u128, job: Job) -> String {
    if let Some(identity) = owned(owner)
        && let Some(bot) = identity.bot.lock().unwrap().as_mut()
        && bot.placed
        && !bot.closing
    {
        bot.job = Some(job);
        bot.silent_job = false;
        bot.recovery = Recovery::default();
        bot.next_update = Instant::now();
        return "On it.".into();
    }
    "Wait until PlayerTwo has joined.".into()
}
pub fn order(owner: u128, walk: bool) -> String {
    if let Some(identity) = owned(owner)
        && let Some(bot) = identity.bot.lock().unwrap().as_mut()
        && !bot.closing
    {
        bot.job = None;
        bot.recovery = Recovery::default();
        bot.control(walk);
        return if walk {
            "PlayerTwo is following you."
        } else {
            "PlayerTwo stopped."
        }
        .into();
    }
    "Summon PlayerTwo first.".into()
}
pub fn set_mode(owner: u128, mode: &str, on: bool) -> String {
    if let Some(identity) = owned(owner)
        && let Some(bot) = identity.bot.lock().unwrap().as_mut()
        && !bot.closing
    {
        if bot.modes.set(mode, on) {
            if mode == "hug_arms" {
                crate::server::set_hug_arms_for(owner, on);
            }
            let state = if on { "on" } else { "off" };
            return format!("Mode {mode} turned {state}.");
        }
        return format!("Unknown mode {mode}.");
    }
    if mode == "hug_arms" {
        crate::server::set_hug_arms_for(owner, on);
        let state = if on { "on" } else { "off" };
        return format!("Mode hug_arms turned {state}.");
    }
    "Summon PlayerTwo first.".into()
}
pub fn set_hug_arms(owner: u128, enabled: bool) {
    if let Some(identity) = owned(owner)
        && let Some(bot) = identity.bot.lock().unwrap().as_mut()
        && !bot.closing
    {
        bot.modes.hug_arms = enabled;
    }
}
pub const HUG_MARKER_NAME: &str = "player2_hug_arms";

fn sync_hug_arms_marker(host: &mut dyn ServerHost, entity: PlayerRef, enabled: bool) {
    let place = mod_api::ItemPlace::PlayerSlot {
        player: entity.uuid(),
        slot: 40,
    };
    let current = place.stack(host);
    let is_marker = current
        .as_ref()
        .and_then(|s| s.display_name_plain(host))
        .as_deref()
        == Some(HUG_MARKER_NAME);
    if enabled {
        if current.is_none()
            && let Ok(id) = mod_api::Identifier::parse("minecraft:feather")
            && let Some(item) = host.item_key(&id)
        {
            let mut stack = mod_api::ItemStack::of(item);
            if stack
                .set_display(host, Some(&Text::literal(HUG_MARKER_NAME)), &[])
                .is_ok()
            {
                let resource = mod_api::ItemResource::of(&stack);
                let _ = host.transaction(|host, tx| {
                    place.insert(host, tx, &resource, 1);
                    Ok::<(), ()>(())
                });
            }
        }
    } else if is_marker && let Some(res) = place.resource(host) {
        let _ = host.transaction(|host, tx| {
            place.extract(host, tx, &res, 1);
            Ok::<(), ()>(())
        });
    }
}
pub fn modes_report(owner: u128) -> String {
    if let Some(identity) = owned(owner)
        && let Some(bot) = identity.bot.lock().unwrap().as_ref()
        && !bot.closing
    {
        return bot.modes.summary();
    }
    "Summon PlayerTwo first.".into()
}
pub fn active_modes(owner: u128) -> Vec<String> {
    owned(owner)
        .and_then(|slot| {
            slot.bot
                .lock()
                .unwrap()
                .as_ref()
                .map(|bot| bot.modes.active_list())
        })
        .unwrap_or_default()
}
pub fn foreground(owner: u128) -> bool {
    owned(owner).is_some_and(|slot| {
        slot.bot
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|bot| bot.job.is_some() && !bot.silent_job)
    })
}
pub fn dismiss(owner: u128) {
    if let Some(identity) = SLOTS.iter().find(|s| s.owner_id == owner || s.id == owner)
        && let Some(bot) = identity.bot.lock().unwrap().as_mut()
    {
        bot.close();
    }
}
pub fn shutdown(host: &mut dyn ServerHost) {
    for identity in SLOTS.iter() {
        if let Some(mut bot) = identity.bot.lock().unwrap().take() {
            bot.close();
            bot.unlist(host);
            let _ = bot.child.wait();
        }
    }
}
pub fn tick(host: &mut dyn ServerHost, level: LevelRef) {
    for identity in SLOTS.iter() {
        if let Some(owner) = tick_slot(host, level, identity) {
            if let Some(bot) = host.player(identity.id) {
                crate::server::apply_appearance(host, owner.uuid(), bot, false);
            }
            crate::server::network_input(host, owner);
        }
    }
}

fn tick_slot(host: &mut dyn ServerHost, level: LevelRef, identity: &Slot) -> Option<PlayerRef> {
    let mut slot = identity.bot.lock().unwrap();
    let bot = slot.as_mut()?;
    let owner = host
        .player(identity.owner_id)
        .filter(|p| p.level(host) == Some(level));
    if bot.child.try_wait().ok().flatten().is_some() {
        identity.admit.store(false, Ordering::Release);
        bot.unlist(host);
        let notify = !bot.closing;
        *slot = None;
        drop(slot);
        crate::server::cancel_run(identity.owner_id);
        if notify && let Some(p) = owner {
            outcome(
                host,
                p,
                "PlayerTwo disconnected. Summon again to retry.".into(),
            );
        }
        return None;
    }
    if bot.closing {
        return None;
    }
    let player = owner?;
    if identity.respawned.swap(false, Ordering::AcqRel) {
        bot.placed = false;
        bot.started = Instant::now();
    }
    if bot.placed && bot.next_update > Instant::now() {
        return Some(player);
    }
    let target = player.entity().position(host)?;
    if !bot.placed {
        if bot.started.elapsed() > Duration::from_secs(25) {
            bot.close();
            drop(slot);
            outcome(
                host,
                player,
                "PlayerTwo could not join nearby. Try open ground.".into(),
            );
            return None;
        }
        let entity = host.player(identity.id)?;
        bot.unlist(host);
        if !entity
            .address(host)?
            .parse::<std::net::IpAddr>()
            .is_ok_and(|a| a.is_loopback())
        {
            let _ = entity.disconnect(host, Text::literal("Reserved companion slot"));
            bot.close();
            return None;
        }
        if !host.living(entity.entity())?.alive(host)? {
            return None;
        }
        let pos = safe_catch_up_position(host, level, ground_target(host, level, target))?;
        if !entity.entity().teleport_to(host, pos, None) {
            return None;
        }
        entity.entity().set_velocity(host, [0.; 3]);
        entity.entity().reset_fall_distance(host);
        if let Some(gm) = player.game_mode(host) {
            let _ = entity.set_game_mode(host, gm);
        }
        bot.placed = true;
        bot.modes.hug_arms = crate::server::hug_arms_for(player.uuid());
        bot.control(bot.walking);
        bot.update(target);
        sync_hug_arms_marker(host, entity, bot.modes.hug_arms);
        drop(slot);
        crate::server::apply_appearance(host, player.uuid(), entity, true);
        outcome(host, player, "PlayerTwo is here.".into());
    } else if let Some(job) = bot.job.as_mut() {
        let entity = host.player(identity.id)?;
        sync_hug_arms_marker(host, entity, bot.modes.hug_arms);
        if let Some(owner_gm) = player.game_mode(host)
            && entity.game_mode(host) != Some(owner_gm)
        {
            let _ = entity.set_game_mode(host, owner_gm);
        }
        match job.tick(host, player, entity, level) {
            Step::Control(line) => {
                let _ = bot.controls.try_send(line);
                bot.next_update = Instant::now() + Duration::from_millis(100);
            }
            Step::Done(message) => {
                let was_silent = bot.silent_job;
                let was_drops = matches!(bot.job, Some(Job::Drops { .. }));
                if was_drops && message.starts_with("Collected 0 ") {
                    bot.collect_cooldown_until = Instant::now() + Duration::from_secs(12);
                }
                bot.job = None;
                bot.silent_job = false;
                bot.recovery = Recovery::default();
                bot.control(bot.walking);
                bot.update(target);
                drop(slot);
                if !was_silent {
                    crate::server::finish_step(player.uuid(), &message);
                }
                let suppress = was_silent
                    && (message.starts_with("Collected 0 ")
                        || message.starts_with("Moved ")
                        || message.starts_with("Could not ")
                        || message.starts_with("No "));
                if !message.is_empty() && !suppress {
                    outcome(host, player, message);
                }
            }
        }
    } else {
        if let Some(entity) = host.player(identity.id) {
            sync_hug_arms_marker(host, entity, bot.modes.hug_arms);
            if let Some(owner_gm) = player.game_mode(host)
                && entity.game_mode(host) != Some(owner_gm)
            {
                let _ = entity.set_game_mode(host, owner_gm);
            }
            if entity.is_creative(host) != Some(true) {
                let hp = host
                    .living(entity.entity())
                    .and_then(|l| l.health(host))
                    .unwrap_or(20.0);
                let food = entity.food(host).map(|f| f.level).unwrap_or(20);
                let need_food =
                    food <= 12 || (bot.modes.self_preservation && hp < 14.0 && food < 18);
                if need_food
                    && let Some(food_slot) = crate::skills::select_edible_slot(host, entity)
                {
                    let _ = bot.controls.try_send(format!("use_item {food_slot}"));
                    bot.next_update = Instant::now() + Duration::from_millis(200);
                    return Some(player);
                }
            }
            if bot.modes.self_preservation
                && entity.is_creative(host) != Some(true)
                && crate::skills::hazard_escape_needed(host, level, entity)
            {
                if let Some(safe) =
                    safe_catch_up_position(host, level, ground_target(host, level, target))
                    && entity.entity().teleport_to(host, safe, None)
                {
                    entity.entity().set_velocity(host, [0.; 3]);
                    entity.entity().reset_fall_distance(host);
                    bot.recovery.landed(Instant::now());
                    return Some(player);
                }
                bot.job = Some(Job::move_away(6));
                bot.silent_job = true;
                bot.next_update = Instant::now();
                return Some(player);
            }
            let threat =
                crate::skills::self_defense_threat(host, player, entity, level, bot.walking);
            if bot.modes.cowardice && threat {
                bot.job = Some(Job::move_away(12));
                bot.silent_job = true;
                bot.next_update = Instant::now();
                return Some(player);
            }
            if bot.modes.self_defense && threat {
                bot.job = Some(Job::combat_self_defense());
                bot.silent_job = true;
                bot.next_update = Instant::now();
                return Some(player);
            }
            if bot.modes.self_defense && bot.gear_check_at <= Instant::now() {
                bot.gear_check_at = Instant::now() + Duration::from_secs(10);
                let _ = crate::skills::equip_best_gear(host, entity);
            }
            if bot.last_mode_tick.elapsed() >= Duration::from_secs(3) {
                bot.last_mode_tick = Instant::now();
                if bot.modes.self_preservation
                    && host
                        .living(entity.entity())
                        .and_then(|l| l.health(host))
                        .is_some_and(|h| h < 6.0)
                    && threat
                {
                    bot.job = Some(Job::move_away(12));
                    bot.silent_job = true;
                    bot.next_update = Instant::now();
                    return Some(player);
                }
                if bot.modes.elbow_room
                    && let Some(bot_pos) = entity.entity().position(host)
                    && (bot_pos[0] - target[0]).hypot(bot_pos[2] - target[2]) < 2.2
                {
                    bot.job = Some(Job::move_away(4));
                    bot.silent_job = true;
                    bot.next_update = Instant::now();
                    return Some(player);
                }
                if bot.modes.item_collecting
                    && bot.walking
                    && Instant::now() >= bot.collect_cooldown_until
                    && entity.is_creative(host) != Some(true)
                    && crate::skills::has_room_for_drops(host, level, entity)
                {
                    bot.job = Some(Job::Drops {
                        start: None,
                        remaining: 8,
                    });
                    bot.silent_job = true;
                    bot.next_update = Instant::now();
                    return Some(player);
                }
                if bot.modes.torch_placing
                    && Instant::now() >= bot.torch_cooldown_until
                    && crate::skills::needs_torch(host, level, entity)
                {
                    bot.torch_cooldown_until = Instant::now() + Duration::from_secs(10);
                    bot.job = Some(Job::place("minecraft:torch", 1));
                    bot.silent_job = true;
                    bot.next_update = Instant::now();
                    return Some(player);
                }
                if bot.modes.hunting
                    && entity.is_creative(host) != Some(true)
                    && entity.food(host).is_some_and(|f| f.level < 18)
                {
                    bot.job = Some(Job::combat_hunt(String::new()));
                    bot.silent_job = true;
                    bot.next_update = Instant::now();
                    return Some(player);
                }
            }
        }
        if !bot.walking {
            bot.recovery.reset_far();
        }
        if bot.walking
            && let Some(body) = host.player(identity.id).map(|p| p.entity())
            && let Some(at) = body.position(host)
            && bot.modes.unstuck
            && bot.recovery.needed(at, target, Instant::now())
            && let Some(safe) = safe_catch_up_position(host, level, target)
                .or_else(|| safe_catch_up_position(host, level, ground_target(host, level, target)))
            && body.teleport_to(host, safe, None)
        {
            body.set_velocity(host, [0.; 3]);
            body.reset_fall_distance(host);
            bot.recovery.landed(Instant::now());
        }
        bot.update(target);
    }
    Some(player)
}

// Project onto the ground only when choosing a teleport landing.
fn ground_target(host: &dyn ServerHost, level: LevelRef, owner: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = owner;
    let Some(hit) = level.clip(
        host,
        [x, y + 0.05, z],
        [x, -64., z],
        ClipBlock::Collider,
        ClipFluid::None,
    ) else {
        return owner;
    };
    if hit.miss || hit.world_border || hit.inside {
        return owner;
    }
    [x, hit.location[1], z]
}

const RECALL_DISTANCE: f64 = 164.0;
const FAR_RECALL_DISTANCE: f64 = 16.0;
const FAR_RECALL_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Recovery {
    retry: Option<Instant>,
    far_since: Option<Instant>,
}
impl Recovery {
    fn reset_far(&mut self) {
        self.far_since = None;
    }

    fn needed(&mut self, at: [f64; 3], goal: [f64; 3], now: Instant) -> bool {
        let dist_sq =
            (at[0] - goal[0]).powi(2) + (at[1] - goal[1]).powi(2) + (at[2] - goal[2]).powi(2);
        if dist_sq < FAR_RECALL_DISTANCE * FAR_RECALL_DISTANCE {
            self.far_since = None;
            return false;
        }
        let far_since = *self.far_since.get_or_insert(now);
        let timed_out = now.duration_since(far_since) >= FAR_RECALL_TIMEOUT;
        let too_far = dist_sq >= RECALL_DISTANCE * RECALL_DISTANCE;
        if (!too_far && !timed_out) || self.retry.is_some_and(|t| now < t) {
            return false;
        }
        self.retry = Some(now + Duration::from_secs(2));
        true
    }
    fn landed(&mut self, now: Instant) {
        self.far_since = None;
        self.retry = Some(now + Duration::from_secs(15));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moderate_distance_waits_for_five_minute_timeout() {
        let mut r = Recovery::default();
        let now = Instant::now();
        // Close range resets and never triggers recall.
        assert!(!r.needed([0., 70., 0.], [10., 70., 0.], now));
        // 80 blocks deep in a cave (< 164): waits up to 5 minutes, then auto-teleports.
        let deep_cave = [20., -10., 0.];
        assert!(!r.needed([0., 70., 0.], deep_cave, now));
        assert!(!r.needed([0., 70., 0.], deep_cave, now + Duration::from_secs(299)));
        assert!(r.needed([0., 70., 0.], deep_cave, now + Duration::from_secs(300)));
        // Returning within follow range clears the 5-minute timer.
        r.landed(now + Duration::from_secs(300));
        assert!(!r.needed([0., 70., 0.], deep_cave, now + Duration::from_secs(320)));
        assert!(!r.needed([0., 70., 0.], [5., 70., 0.], now + Duration::from_secs(321)));
        assert!(!r.needed([0., 70., 0.], deep_cave, now + Duration::from_secs(322)));
        assert!(!r.needed([0., 70., 0.], deep_cave, now + Duration::from_secs(621)));
        assert!(r.needed([0., 70., 0.], deep_cave, now + Duration::from_secs(622)));
    }

    #[test]
    fn distant_recall_triggers_at_164_blocks_3d_and_rate_limits() {
        let mut r = Recovery::default();
        let now = Instant::now();
        let at = [0., 70., 0.];
        assert!(!r.needed(at, [0., 70., -163.9], now));
        let goal = [0., 70., -164.];
        assert!(r.needed(at, goal, now));
        assert!(!r.needed(at, goal, now + Duration::from_secs(1)));
        assert!(r.needed(at, goal, now + Duration::from_secs(2)));
        r.landed(now + Duration::from_secs(2));
        assert!(!r.needed(at, goal, now + Duration::from_secs(16)));
        assert!(r.needed(at, goal, now + Duration::from_secs(17)));
        // Vertical cave/mountain separation >= 164 blocks also triggers immediate recall.
        assert!(r.needed([0., 70., 0.], [0., 234., 0.], now + Duration::from_secs(40)));
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;
    #[test]
    fn distinct_logins_preserve_existing_inventory_identity() {
        let mut config:Config=serde_json::from_str(r#"{"owner":"Alice","companions":{"Bob":"BobBot"},"port":25565,"executable":"bot","resources":"."}"#).unwrap();
        let entries = slots(&config).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, 0xc4b25999677f39e1bd5e172e451bb84d);
        assert_ne!(entries[0].id, entries[1].id);
        assert_ne!(entries[0].owner_id, entries[1].owner_id);
        for name in ["ALICE", "playertwo", "Bob", "invalid name"] {
            config.companions.insert("Bob".into(), name.into());
            assert!(slots(&config).is_err());
        }
    }
}

pub fn recipients(owner: u128, name: &str) -> Vec<u128> {
    SLOTS
        .iter()
        .filter(|s| {
            s.owner_id != owner
                && (name == "all" || s.name.eq_ignore_ascii_case(name))
                && active(s.owner_id)
        })
        .map(|s| s.owner_id)
        .collect()
}
