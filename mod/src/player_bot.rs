//! Optional single-owner player slot for a dedicated, offline, whitelisted Overworld.
use crate::server::{outcome, safe_catch_up_position};
use crate::skills::{Job, Step};
use mod_api::{ClipBlock, ClipFluid, LevelRef, PlayerRef, ServerHost, Text};
use std::{
    io::Write,
    process::{Child, Command as Process, Stdio},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const NAME: &str = "PlayerTwo";
// Java UUID.nameUUIDFromBytes("OfflinePlayer:PlayerTwo")
pub const ID: u128 = 0xc4b25999677f39e1bd5e172e451bb84d;
#[derive(serde::Deserialize)]
struct Config {
    owner: String,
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
static RESPAWNED: AtomicBool = AtomicBool::new(false);
pub fn respawned() {
    RESPAWNED.store(true, Ordering::Release);
}
static ADMIT: AtomicBool = AtomicBool::new(false);
static SLOT: Mutex<Option<Bot>> = Mutex::new(None);
struct Bot {
    owner: u128,
    child: Child,
    controls: std::sync::mpsc::SyncSender<String>,
    job: Option<Job>,
    next_update: Instant,
    recovery: Recovery,
    started: Instant,
    placed: bool,
    walking: bool,
    listed: bool,
    closing: bool,
}
pub fn enabled(name: &str) -> bool {
    CONFIG
        .as_ref()
        .is_some_and(|c| c.owner.eq_ignore_ascii_case(name))
}
pub fn reserved(name: &str) -> bool {
    CONFIG.is_some() && name.eq_ignore_ascii_case(NAME)
}
pub fn admit(name: &str) -> bool {
    !reserved(name) || (name == NAME && ADMIT.swap(false, Ordering::AcqRel))
}
pub fn active(owner: u128) -> bool {
    SLOT.lock()
        .unwrap()
        .as_ref()
        .is_some_and(|b| b.owner == owner && !b.closing)
}

impl Bot {
    fn control(&mut self, walk: bool) {
        self.recovery = Recovery::default();
        self.walking = walk;
        self.job = None;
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
        ADMIT.store(false, Ordering::Release);
        self.closing = true;

        let _ = self.child.kill();
    }
    fn unlist(&mut self, host: &mut dyn ServerHost) {
        if self.listed && host.whitelist_remove(ID) {
            self.listed = false;
        }
    }
}
pub fn summon(host: &mut dyn ServerHost, player: PlayerRef) -> Result<&'static str, &'static str> {
    let config = CONFIG.as_ref().ok_or("Player bot not configured.")?;
    let mut slot = SLOT.lock().unwrap();
    if let Some(bot) = slot.as_mut() {
        if bot.owner == player.uuid() && !bot.closing {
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
    if host.player(ID).is_some() || !host.whitelist_add(ID, NAME) {
        return Err("PlayerTwo's slot is unavailable. Check the server whitelist.");
    }
    RESPAWNED.store(false, Ordering::Release);
    ADMIT.store(true, Ordering::Release);
    let child = Process::new(&config.executable)
        .arg(config.port.to_string())
        .arg(NAME)
        .arg(&config.owner)
        .arg(&config.resources)
        .env("PLAYER2_MANAGED", "1")
        .stdin(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            ADMIT.store(false, Ordering::Release);
            host.whitelist_remove(ID);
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
        recovery: Recovery::default(),
        owner: player.uuid(),
        child,
        started: Instant::now(),
        placed: false,
        walking: true,
        listed: true,
        closing: false,
    });
    Ok("PlayerTwo is joining.")
}
pub fn request(owner: u128, job: Job) -> String {
    if let Some(bot) = SLOT.lock().unwrap().as_mut()
        && bot.owner == owner
        && bot.placed
        && !bot.closing
    {
        if bot.job.is_some() {
            return "A task is running. Use /companion stop first.".into();
        }
        bot.job = Some(job);
        bot.next_update = Instant::now();
        return "On it.".into();
    }
    "Wait until PlayerTwo has joined.".into()
}
pub fn order(owner: u128, walk: bool) -> String {
    let mut slot = SLOT.lock().unwrap();
    if let Some(bot) = slot.as_mut()
        && bot.owner == owner
        && !bot.closing
    {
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
pub fn dismiss(owner: u128) {
    if let Some(bot) = SLOT.lock().unwrap().as_mut()
        && (bot.owner == owner || owner == ID)
    {
        bot.close();
    }
}
pub fn shutdown(host: &mut dyn ServerHost) {
    if let Some(mut bot) = SLOT.lock().unwrap().take() {
        bot.close();
        bot.unlist(host);
        let _ = bot.child.wait();
    }
}

pub fn tick(host: &mut dyn ServerHost, level: LevelRef) -> Option<PlayerRef> {
    let mut slot = SLOT.lock().unwrap();
    let bot = slot.as_mut()?;
    let owner = host
        .player(bot.owner)
        .filter(|p| p.level(host) == Some(level));
    if bot.child.try_wait().ok().flatten().is_some() {
        ADMIT.store(false, Ordering::Release);
        bot.unlist(host);
        let notify = !bot.closing;
        *slot = None;
        drop(slot);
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
    if RESPAWNED.swap(false, Ordering::AcqRel) {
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
        let entity = host.player(ID)?;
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
        bot.placed = true;
        bot.control(bot.walking);
        bot.update(target);
        drop(slot);
        outcome(host, player, "PlayerTwo is here.".into());
    } else if let Some(job) = bot.job.as_mut() {
        let entity = host.player(ID)?;
        match job.tick(host, player, entity, level) {
            Step::Control(line) => {
                let _ = bot.controls.try_send(line);
                bot.next_update = Instant::now() + Duration::from_millis(100);
            }
            Step::Done(message) => {
                bot.job = None;
                bot.recovery = Recovery::default();
                bot.update(target);
                drop(slot);
                outcome(host, player, message);
            }
        }
    } else {
        if bot.walking
            && let Some(body) = host.player(ID).map(|p| p.entity())
            && let Some(at) = body.position(host)
            && bot.recovery.needed(at, target, Instant::now())
            && let Some(safe) =
                safe_catch_up_position(host, level, ground_target(host, level, target))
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

const RECALL_DISTANCE: f64 = 128.0;

#[derive(Default)]
struct Recovery {
    retry: Option<Instant>,
}
impl Recovery {
    fn needed(&mut self, at: [f64; 3], goal: [f64; 3], now: Instant) -> bool {
        // Hovering overhead and getting stuck should never trigger a recall.
        if (at[0] - goal[0]).hypot(at[2] - goal[2]) < RECALL_DISTANCE
            || self.retry.is_some_and(|t| now < t)
        {
            return false;
        }
        self.retry = Some(now + Duration::from_secs(2));
        true
    }
    fn landed(&mut self, now: Instant) {
        self.retry = Some(now + Duration::from_secs(15));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stalls_and_altitude_never_trigger_recall() {
        let mut r = Recovery::default();
        let now = Instant::now();
        for seconds in [0, 3, 30, 300] {
            for x in [0., 7., 18., 100., 127.99] {
                assert!(!r.needed(
                    [0., 70., 0.],
                    [x, 310., 0.],
                    now + Duration::from_secs(seconds)
                ));
            }
        }
    }

    #[test]
    fn distant_recall_limits_retries_and_repeated_teleports() {
        let mut r = Recovery::default();
        let now = Instant::now();
        let at = [0., 70., 0.];
        let goal = [0., 70., -128.];
        assert!(r.needed(at, goal, now));
        assert!(!r.needed(at, goal, now + Duration::from_secs(1)));
        assert!(r.needed(at, goal, now + Duration::from_secs(2)));
        r.landed(now + Duration::from_secs(2));
        assert!(!r.needed(at, goal, now + Duration::from_secs(16)));
        assert!(r.needed(at, goal, now + Duration::from_secs(17)));
    }
}
