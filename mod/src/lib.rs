mod bridge_server;
mod planner;
mod player_bot;
mod protocol;
mod server;
mod skills;

use mod_api::*;
use protocol::ServerMessage;

const KIND: &str = "minecraft:husk";
const NAMESPACE: &str = "player2_npc";

#[derive(Default)]
struct CompanionMod;

#[mod_api::horizon_mod]
impl Hooks for CompanionMod {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        let _ = registrar.entity_capability_before_game(&ENTITY_ITEMS, KIND, |_, entity, ()| {
            server::inventory_for(entity)
                .map(|handler| Box::new(handler) as Box<dyn ResourceHandler<ItemResource>>)
        });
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
}

fn send(_: &mut dyn ServerHost, player: PlayerRef, message: &ServerMessage) -> bool {
    bridge_server::send(player.uuid(), message)
}
