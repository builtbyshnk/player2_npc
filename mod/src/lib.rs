mod bridge_server;
mod player_bot;
mod protocol;
mod server;
mod skills;

use mod_api::*;
use protocol::ServerMessage;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

const KIND: &str = "minecraft:husk";
const NAMESPACE: &str = "player2_npc";

static HUG_POSE: OnceLock<CustomArmPose> = OnceLock::new();
static HUG_ENTITIES: LazyLock<Mutex<HashMap<u32, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static WALK_STATE: LazyLock<Mutex<HashMap<u32, (f32, f32)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static LAST_HUG_WALK: LazyLock<Mutex<(f32, f32)>> = LazyLock::new(|| Mutex::new((0.0, 0.0)));

#[derive(Default)]
struct CompanionMod;

#[mod_api::horizon_mod]
impl Hooks for CompanionMod {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        let _ = registrar.entity_capability_before_game(&ENTITY_ITEMS, KIND, |_, entity, ()| {
            server::inventory_for(entity)
                .map(|handler| Box::new(handler) as Box<dyn ResourceHandler<ItemResource>>)
        });
        let pose = registrar.register_arm_pose("player2_npc:hug_arms", true, true);
        if pose.slot() != u32::MAX {
            let _ = HUG_POSE.set(pose);
        }
    }

    fn register_commands(&self, _: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.extend([
            Command::new("companion summon"),
            Command::new("companion tp"),
            Command::new("companion dismiss"),
            Command::new("companion inventory"),
            Command::new("companion stop"),
            Command::new("companion hug"),
            Command::new("companion link"),
            Command::new("companion say <message:text>"),
            Command::op("companion assign <owner:player>", 2),
            Command::op("companion disable <owner:player>", 2),
        ]);
    }

    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        server::command(host, event)
    }

    fn level_tick_post(&self, side: HostSide, event: &mut LevelTickPostEvent) {
        if let HostSide::Server(host) = side {
            server::tick(host, event.level);
        }
    }

    fn player_login_start(&self, event: &mut PlayerLoginStartEvent<'_>) -> Flow {
        if player_bot::admit(event.name) {
            Flow::Continue
        } else {
            Flow::Cancel
        }
    }

    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        server::login(host, event.player);
    }

    fn player_logged_out(&self, _: &mut dyn ServerHost, event: &mut PlayerLoggedOutEvent<'_>) {
        server::logout(event.player);
    }

    fn player_changed_dimension(
        &self,
        _: &mut dyn ServerHost,
        event: &mut PlayerChangedDimensionEvent<'_>,
    ) {
        server::change_dimension(event.player);
    }

    fn player_died(&self, _: &mut dyn ServerHost, event: &mut PlayerDiedEvent<'_>) {
        if !player_bot::is_bot(event.player) {
            server::dismiss(event.player);
        }
    }

    fn player_respawned(&self, _: &mut dyn ServerHost, event: &mut PlayerRespawnedEvent<'_>) {
        player_bot::respawned(event.player);
    }

    fn server_started(&self, _: &mut dyn ServerHost, event: &mut ServerStartedEvent) {
        server::set_dedicated(event.dedicated);
        if event.dedicated {
            bridge_server::start();
        }
    }

    fn server_stopped(&self, host: &mut dyn ServerHost, _: &mut ServerStoppedEvent) {
        player_bot::shutdown(host);
        bridge_server::stop();
        server::set_dedicated(false);
    }

    fn entity_join_level(
        &self,
        _: &mut dyn ServerHost,
        event: &mut EntityJoinLevelEvent<'_>,
    ) -> Flow {
        if event.loaded_from_disk && server::is_companion_id(event.entity) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn render_player_pre(&self, _: &dyn ClientHost, event: &mut RenderPlayerPreEvent<'_>) -> Flow {
        let state = (event.player.walk_speed, event.player.age);
        WALK_STATE.lock().unwrap().insert(event.player.id, state);
        let is_hug = HUG_ENTITIES
            .lock()
            .unwrap()
            .get(&event.player.id)
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if is_hug {
            *LAST_HUG_WALK.lock().unwrap() = state;
        }
        Flow::Continue
    }

    fn get_arm_pose(
        &self,
        host: &dyn ClientHost,
        event: &mut GetArmPoseEvent<'_>,
    ) -> Option<ArmPose> {
        let is_hug_bot = event
            .humanoid
            .off_hand
            .as_ref()
            .and_then(|s| s.display_name_plain(host))
            .as_deref()
            == Some(player_bot::HUG_MARKER_NAME);
        if !is_hug_bot {
            return None;
        }
        HUG_ENTITIES
            .lock()
            .unwrap()
            .insert(event.entity_id, Instant::now());
        if let Some(state) = WALK_STATE.lock().unwrap().get(&event.entity_id).copied() {
            *LAST_HUG_WALK.lock().unwrap() = state;
        }
        HUG_POSE.get().copied().map(ArmPose::Custom)
    }

    fn arm_pose_transform(&self, _: &dyn ClientHost, event: &mut ArmPoseTransformEvent<'_>) {
        if HUG_POSE.get().is_none_or(|p| *p != event.pose) {
            return;
        }
        let (walk_speed, age) = *LAST_HUG_WALK.lock().unwrap();
        let bob = (age * 0.09).cos() * 0.05;
        let walk_lift = walk_speed.clamp(0.0, 1.0) * 0.14;
        let pitch = -1.46 - walk_lift;
        if event.right_arm {
            event.angles.right = [pitch + bob, -0.16, 0.05 + bob];
        } else {
            event.angles.left = [pitch - bob, 0.16, -0.05 - bob];
        }
    }

    fn render_worn_equipment(&self, _: &dyn ClientHost, event: &mut RenderWornEquipmentEvent<'_>) {
        let hide_marker = HUG_ENTITIES
            .lock()
            .unwrap()
            .get(&event.entity.id)
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if hide_marker {
            event
                .equipment
                .hide(EquipmentRenderSlot::OffHand, EquipmentRenderPart::Base);
            event
                .equipment
                .hide(EquipmentRenderSlot::OffHand, EquipmentRenderPart::Glint);
        }
    }
}

fn send(_: &mut dyn ServerHost, player: PlayerRef, message: &ServerMessage) -> bool {
    bridge_server::send(player.uuid(), message)
}
