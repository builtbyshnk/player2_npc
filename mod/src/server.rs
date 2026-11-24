use crate::protocol::{ClientMessage, Intent, MAX_PROMPT, Prompt, ServerMessage, valid_text};
use crate::{KIND, NAMESPACE, send};
use mod_api::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const RANGE: f64 = 16.0;
const ROWS: u8 = 3;
const SLOTS: usize = ROWS as usize * 9;
const DEADLINE: Duration = Duration::from_secs(22);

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
    next_request: u64,
    removal: Vec<(u128, Body)>,
}

#[derive(Default)]
struct Session {
    ready: bool,
    body: Option<Body>,
    pending: Option<Pending>,
    input: Option<String>,
    last_prompt: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Body {
    entity: EntityRef,
    level: LevelRef,
    order: Order,
    menu: Option<i32>,
    open_inventory: bool,
    repath: u8,
    configured: bool,
}

#[derive(Clone, Copy)]
enum Order {
    Stay,
    Follow,
    Attack(EntityRef, Instant),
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

pub fn receive(player: PlayerRef, input: ClientMessage) {
    let mut state = STATE.lock().unwrap();
    let session = state.players.entry(player.uuid()).or_default();
    match input {
        ClientMessage::Ready { ready } => {
            if !ready {
                session.pending = None;
                session.input = None;
            }
            session.ready = ready;
        }
        ClientMessage::Transcript { text }
            if session.ready
                && session.body.is_some()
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
                "This version of Horizon Companion supports dedicated Horizon servers.",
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
    let outcome = match sub.as_str() {
        "summon" => summon(host, player),
        "dismiss" => {
            dismiss(player.uuid());
            Ok("Companion put away.")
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
        _ => return Flow::Continue,
    };
    match outcome {
        Ok("") => {}
        Ok(text) | Err(text) => tell(host, player, text),
    }
    Flow::Cancel
}

fn summon(host: &mut dyn ServerHost, player: PlayerRef) -> Result<&'static str, &'static str> {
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
    let position = player
        .entity()
        .position(host)
        .ok_or("Your position is unavailable.")?;
    let entity = level
        .spawn_mob(host, KIND, position, SpawnReason::Command)
        .ok_or("Could not summon here. Move to an open area.")?;
    if OWNER.set(host, Holder::Player(owner), true).is_err() {
        entity.discard(host);
        return Err("Could not save your companion assignment.");
    }
    STATE.lock().unwrap().players.entry(owner).or_default().body = Some(Body {
        entity,
        level,
        order: Order::Stay,
        menu: None,
        open_inventory: false,
        repath: 0,
        configured: false,
    });
    Ok("Companion summoned. Use /companion say to talk.")
}

fn configure(host: &mut dyn ServerHost, player: PlayerRef, mob: MobRef) {
    let entity = mob.entity();
    let name = player.profile(host).map_or_else(
        || "Companion".to_string(),
        |profile| format!("{}'s companion", profile.name),
    );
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
    let mut state = STATE.lock().unwrap();
    if let Some(session) = state.players.get_mut(&owner) {
        session.pending = None;
        session.input = None;
        if let Some(body) = session.body.take() {
            state.removal.push((owner, body));
        }
    }
}

pub fn logout(owner: u128) {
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

fn outcome(host: &mut dyn ServerHost, player: PlayerRef, text: String) {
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

fn begin(host: &mut dyn ServerHost, player: PlayerRef, text: String) -> Result<(), &'static str> {
    if !valid_text(&text, MAX_PROMPT) {
        return Err("Enter a short, single-line message.");
    }
    let current = body(player.uuid()).ok_or("Summon your companion first.")?;
    let now = Instant::now();
    let request = {
        let mut state = STATE.lock().unwrap();
        state.next_request = state.next_request.wrapping_add(1);
        let request = state.next_request;
        let session = state.players.entry(player.uuid()).or_default();
        if !session.ready {
            return Err("Open Horizon Companion and test your provider.");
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
    let (aimed, targets) = targets(host, player, current.level);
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
    });
    if !send(host, player, &message) {
        return Err("Could not reach the Horizon Companion client mod.");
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

fn hostile(kind: &str) -> bool {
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

fn near(host: &dyn ServerHost, player: PlayerRef, entity: EntityRef, distance: f64) -> bool {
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

fn stop_order(host: &mut dyn ServerHost, player: PlayerRef) {
    let owner = player.uuid();
    if let Some(session) = STATE.lock().unwrap().players.get_mut(&owner) {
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
    });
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
        Intent::Transfer { item, count } => {
            if !near(host, player, current.entity, 8.0) {
                return "Move closer to your companion.".into();
            }
            match transfer(host, player, &item, count) {
                Ok(0) => {
                    "Transferred 0 items. I may be out of stock, or your inventory may be full."
                        .into()
                }
                Ok(sent) => format!(
                    "Transferred {sent} of {count} requested {}.",
                    item.trim_start_matches("minecraft:").replace('_', " ")
                ),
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!hostile(KIND));
    }
}

pub fn tick(host: &mut dyn ServerHost, level: LevelRef) {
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
        let Some(mob) = host
            .mob(current.entity)
            .filter(|mob| mob.living().alive(host) == Some(true))
        else {
            dismiss(owner);
            continue;
        };
        if !current.configured {
            configure(host, player, mob);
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
        let (input, pending) = {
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
            (session.input.take(), answer)
        };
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
            Order::Follow => {
                if next.repath == 0 {
                    if near(host, player, next.entity, 2.5) {
                        mob.stop(host);
                    } else if near(host, player, next.entity, 48.0)
                        && let Some(position) = player.entity().position(host)
                    {
                        mob.move_to(host, position, 1.15);
                    }
                    change_body(owner, |body| body.repath = 9);
                } else {
                    change_body(owner, |body| body.repath -= 1);
                }
            }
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
