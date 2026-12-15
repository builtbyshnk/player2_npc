mod client;
mod protocol;
mod server;

use mod_api::*;
use protocol::{ClientMessage, MAX_FRAME, ServerMessage};
use std::sync::{Arc, OnceLock};

const KIND: &str = "player2_npc:companion";
const NAMESPACE: &str = "player2_npc";

#[derive(PayloadCodec)]
struct Payload {
    bytes: Vec<u8>,
}

static TO_SERVER: OnceLock<ToServer<Payload>> = OnceLock::new();
static TO_CLIENT: OnceLock<ToClient<Payload>> = OnceLock::new();

#[derive(Default)]
struct CompanionMod;

#[mod_api::horizon_mod]
impl Hooks for CompanionMod {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        let _ = registrar.entity_capability_before_game(&ENTITY_ITEMS, KIND, |_, entity, ()| {
            server::inventory_for(entity)
                .map(|handler| Box::new(handler) as Box<dyn ResourceHandler<ItemResource>>)
        });
        let mut payloads = registrar.payload_handlers();
        let mut registration = payloads.registrar("1").optional();
        let input = registration.play_to_server_typed::<Payload>(
            PayloadId(format!("{NAMESPACE}:input")),
            |packet, cx| {
                if packet.bytes.len() <= MAX_FRAME
                    && let Ok(input) = ::serde_json::from_slice::<ClientMessage>(&packet.bytes)
                {
                    if !server::dedicated() {
                        return Ok(());
                    }
                    let player = cx.player().map_err(|e| format!("{e:?}"))?;
                    if matches!(input, ClientMessage::Ready { .. })
                        && let Some(token) = TO_CLIENT.get()
                        && let Ok(bytes) = ::serde_json::to_vec(&ServerMessage::Welcome)
                    {
                        let _ = token.reply(cx, &Payload { bytes });
                    }
                    server::receive(player, input);
                }
                Ok(())
            },
        );
        let _ = TO_SERVER.set(input);
        let output = registration.play_to_client_typed::<Payload>(
            PayloadId(format!("{NAMESPACE}:output")),
            |packet, _| {
                if packet.bytes.len() <= MAX_FRAME
                    && let Ok(message) = ::serde_json::from_slice::<ServerMessage>(&packet.bytes)
                {
                    client::CLIENT.lock().unwrap().desktop(message);
                }
                Ok(())
            },
        );
        let _ = TO_CLIENT.set(output);
    }

    fn register_commands(&self, _: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.extend([
            Command::new("companion summon"),
            Command::new("companion dismiss"),
            Command::new("companion inventory"),
            Command::new("companion stop"),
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
        server::dismiss(event.player);
    }

    fn server_started(&self, _: &mut dyn ServerHost, event: &mut ServerStartedEvent) {
        server::set_dedicated(event.dedicated);
    }

    fn server_stopped(&self, _: &mut dyn ServerHost, _: &mut ServerStoppedEvent) {
        server::set_dedicated(false);
    }

    fn entity_join_level(
        &self,
        _: &mut dyn ServerHost,
        event: &mut EntityJoinLevelEvent<'_>,
    ) -> Flow {
        if event.kind == KIND && event.loaded_from_disk {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        let messages = client::CLIENT.lock().unwrap().tick(host);
        if let Some(token) = TO_SERVER.get() {
            for message in messages {
                if let Ok(bytes) = ::serde_json::to_vec(&message) {
                    let _ = token.send(host, &Payload { bytes });
                }
            }
        }
    }

    fn client_level_unload(&self, _: &mut dyn ClientHost, _: &mut ClientLevelUnloadEvent<'_>) {
        client::CLIENT.lock().unwrap().leave();
    }

    fn input_key(&self, host: &mut dyn ClientHost, event: &mut InputKeyEvent<'_>) {
        client::CLIENT.lock().unwrap().key(host, event);
    }

    fn entity_size(&self, host: &dyn Host, event: &mut EntitySizeEvent<'_>) {
        if event
            .entity
            .kind(host)
            .is_some_and(|kind| kind.id(host) == KIND)
        {
            *event.size = [0.6, 1.95, 1.62];
        }
    }

    fn entity_interact(
        &self,
        _: HostSide,
        event: &mut EntityInteractEvent<'_>,
    ) -> Option<InteractionResult> {
        (event.kind == KIND).then_some(InteractionResult::Fail)
    }

    fn register_entity_renderers(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterEntityRenderersEvent<'_>,
    ) {
        event
            .renderers
            .register(KIND.into(), Arc::new(CompanionRenderer));
    }
}

fn send(host: &mut dyn ServerHost, player: PlayerRef, message: &ServerMessage) -> bool {
    let Some(token) = TO_CLIENT.get() else {
        return false;
    };
    let Ok(bytes) = ::serde_json::to_vec(message) else {
        return false;
    };
    token.send(host, player, &Payload { bytes }).is_ok()
}

struct CompanionRenderer;

impl EntityRenderer for CompanionRenderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        let Some(body) = &entity.living else {
            return Ok(());
        };
        draw.rotate_about([0.0, 1.0, 0.0], -body.body_rot, [0.0; 3]);
        // Skin UV coordinates are in pixels on a 64×64 image, scaled to the sprite's 16 units.
        let cube = |draw: &mut dyn BlockEntityDrawContext,
                    from: [f32; 3],
                    to: [f32; 3],
                    u: f32,
                    v: f32,
                    w: f32,
                    h: f32,
                    d: f32| {
            let face = |x0, y0, x1, y1| {
                Some(CubeFace::new("player2_npc:entity/skin").with_uv([
                    x0 / 4.0,
                    y0 / 4.0,
                    x1 / 4.0,
                    y1 / 4.0,
                ]))
            };
            draw.cube(
                from.map(|x| x * 16.0),
                to.map(|x| x * 16.0),
                [
                    face(u + d + w, v, u + d + w + w, v + d),
                    face(u + d, v, u + d + w, v + d),
                    face(u + d + w + d, v + d, u + d + w + d + w, v + d + h),
                    face(u + d, v + d, u + d + w, v + d + h),
                    face(u, v + d, u + d, v + d + h),
                    face(u + d + w, v + d, u + d + w + d, v + d + h),
                ],
                0xffffff,
            );
        };
        let walk = (body.walk_animation_pos * 0.6662).cos() * body.walk_animation_speed * 40.0;
        for (x, angle, u, v, outer_u, outer_v) in [
            (-0.125, walk, 0.0, 16.0, 0.0, 32.0),
            (0.125, -walk, 16.0, 48.0, 0.0, 48.0),
        ] {
            draw.push();
            draw.rotate_about([1.0, 0.0, 0.0], angle, [x, 0.75, 0.0]);
            cube(
                draw,
                [x - 0.125, 0.0, -0.125],
                [x + 0.125, 0.75, 0.125],
                u,
                v,
                4.0,
                12.0,
                4.0,
            );
            cube(
                draw,
                [x - 0.14, -0.015, -0.14],
                [x + 0.14, 0.765, 0.14],
                outer_u,
                outer_v,
                4.0,
                12.0,
                4.0,
            );
            draw.pop();
        }
        cube(
            draw,
            [-0.25, 0.75, -0.125],
            [0.25, 1.5, 0.125],
            16.0,
            16.0,
            8.0,
            12.0,
            4.0,
        );
        cube(
            draw,
            [-0.265, 0.735, -0.14],
            [0.265, 1.515, 0.14],
            16.0,
            32.0,
            8.0,
            12.0,
            4.0,
        );
        for (x, angle, u, v, outer_u, outer_v) in [
            (-0.375, -walk, 40.0, 16.0, 40.0, 32.0),
            (0.375, walk, 32.0, 48.0, 48.0, 48.0),
        ] {
            draw.push();
            draw.rotate_about([1.0, 0.0, 0.0], angle, [x, 1.375, 0.0]);
            cube(
                draw,
                [x - 0.125, 0.75, -0.125],
                [x + 0.125, 1.5, 0.125],
                u,
                v,
                4.0,
                12.0,
                4.0,
            );
            cube(
                draw,
                [x - 0.14, 0.735, -0.14],
                [x + 0.14, 1.515, 0.14],
                outer_u,
                outer_v,
                4.0,
                12.0,
                4.0,
            );
            draw.pop();
        }
        draw.push();
        draw.rotate_about([0.0, 1.0, 0.0], -body.y_rot, [0.0, 1.5, 0.0]);
        draw.rotate_about([1.0, 0.0, 0.0], body.x_rot, [0.0, 1.5, 0.0]);
        cube(
            draw,
            [-0.25, 1.5, -0.25],
            [0.25, 2.0, 0.25],
            0.0,
            0.0,
            8.0,
            8.0,
            8.0,
        );
        cube(
            draw,
            [-0.27, 1.48, -0.27],
            [0.27, 2.02, 0.27],
            32.0,
            0.0,
            8.0,
            8.0,
            8.0,
        );
        draw.pop();
        Ok(())
    }
}
