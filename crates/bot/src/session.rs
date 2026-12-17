use crate::Result;
use horizon_protocol::{
    buf::Reader,
    connection::Connection,
    ids::play::clientbound as id,
    packets::{
        Empty, configuration as cfg,
        play::{self, Clientbound as In, Serverbound as Out},
    },
};
use std::collections::{HashMap, HashSet};

fn configure(client: &mut Connection) -> Result<()> {
    use cfg::{Clientbound as C, Serverbound as S};
    client.send(&S::ClientInformation(cfg::ClientInformation::new(4)).encode())?;
    loop {
        let (id, data) = client.recv()?;
        let reply = match C::decode(id, &data)? {
            C::SelectKnownPacks(_) => S::SelectKnownPacks(cfg::SelectKnownPacks { packs: vec![] }),
            C::KeepAlive(p) => S::KeepAlive(p),
            C::Ping(p) => S::Pong(p),
            C::CookieRequest(p) => S::CookieResponse(cfg::CookieResponse {
                key: p.key,
                payload: None,
            }),
            C::Disconnect(p) => {
                return Err(horizon_protocol::text::plain(&p.reason, &Default::default()).into());
            }
            C::CodeOfConduct(_) => return Err("server requires manual rules acceptance".into()),
            C::FinishConfiguration(_) => {
                client.send(&S::FinishConfiguration(Empty).encode())?;
                return Ok(());
            }
            _ => continue,
        };
        client.send(&reply.encode())?;
    }
}

#[derive(Default)]
struct Spawn {
    player_id: Option<i32>,
    pose: Option<play::AcceptTeleportation>,
    chunks: HashSet<(i32, i32)>,
    loaded: bool,
}

impl Spawn {
    fn correct(&mut self, p: play::PlayerPosition) -> Out {
        let [mut x, mut y, mut z] = p.position;
        let (mut yaw, mut pitch) = (p.yaw, p.pitch);
        if let Some(last) = &self.pose {
            if p.relatives & 1 != 0 {
                x += last.x
            }
            if p.relatives & 2 != 0 {
                y += last.y
            }
            if p.relatives & 4 != 0 {
                z += last.z
            }
            if p.relatives & 8 != 0 {
                yaw += last.yaw
            }
            if p.relatives & 16 != 0 {
                pitch += last.pitch
            }
        }
        let ack = play::AcceptTeleportation {
            id: p.teleport,
            x,
            y,
            z,
            yaw,
            pitch,
        };
        self.pose = Some(ack.clone());
        Out::AcceptTeleportation(ack)
    }

    fn ready(&mut self) -> bool {
        let Some(p) = &self.pose else { return false };
        let chunk = ((p.x.floor() as i32) >> 4, (p.z.floor() as i32) >> 4);
        if self.loaded || self.player_id.is_none() || !self.chunks.contains(&chunk) {
            return false;
        }
        self.loaded = true;
        self.chunks.clear();
        true
    }
}

pub fn run(
    mut client: Connection,
    name: &str,
    mut follow: Option<crate::follow::Follow>,
) -> Result<()> {
    use std::{
        sync::mpsc::{RecvTimeoutError, sync_channel},
        time::{Duration, Instant},
    };
    configure(&mut client)?;
    let (mut reader, mut client) = client.split();
    let (tx, rx) = sync_channel(64);
    std::thread::spawn(move || {
        loop {
            let packet = reader.recv();
            let failed = packet.is_err();
            if tx.send(packet).is_err() || failed {
                break;
            }
        }
    });
    let period = Duration::from_millis(50);
    let mut next = Instant::now() + period;
    let mut spawn = Spawn::default();
    let mut names = HashMap::new();
    let mut players = HashMap::new();
    loop {
        if Instant::now() >= next {
            next = Instant::now() + period;
            if spawn.loaded
                && let Some(f) = follow.as_mut()
                && let Some(p) = spawn.pose.as_mut()
            {
                if let Some(m) = f.tick(p) {
                    client.send(&Out::MovePlayerPosRot(m).encode())?;
                }
                client.send(&Out::ClientTickEnd(Empty).encode())?;
            }
        }
        let (packet, data) = match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(result) => result?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(e) => return Err(e.into()),
        };
        if let Some(f) = follow.as_mut()
            && matches!(
                packet,
                id::LEVEL_CHUNK_WITH_LIGHT
                    | id::FORGET_LEVEL_CHUNK
                    | id::BLOCK_UPDATE
                    | id::SECTION_BLOCKS_UPDATE
                    | id::MOVE_ENTITY_POS
                    | id::MOVE_ENTITY_POS_ROT
                    | id::ENTITY_POSITION_SYNC
                    | id::TELEPORT_ENTITY
            )
        {
            f.observe(In::decode(packet, &data)?)?;
        }
        if packet == id::LEVEL_CHUNK_WITH_LIGHT {
            if !spawn.loaded {
                let mut r = Reader::new(&data);
                spawn.chunks.insert((r.i32()?, r.i32()?));
            }
        } else if matches!(
            packet,
            id::LOGIN
                | id::PLAYER_POSITION
                | id::KEEP_ALIVE
                | id::PING
                | id::CHUNK_BATCH_FINISHED
                | id::DISCONNECT
                | id::PLAYER_INFO_UPDATE
                | id::PLAYER_INFO_REMOVE
                | id::ADD_ENTITY
                | id::REMOVE_ENTITIES
                | id::SET_EQUIPMENT
                | id::START_CONFIGURATION
                | id::RESPAWN
        ) {
            match In::decode(packet, &data)? {
                In::Login(p) => {
                    if follow.is_some() && p.spawn.dimension != "minecraft:overworld" {
                        return Err("following requires the Overworld".into());
                    }
                    spawn.player_id = Some(p.player_id);
                }
                In::PlayerPosition(p) => {
                    if let Some(f) = follow.as_mut() {
                        f.reset();
                        println!("Server position {:?}", p.position);
                    }
                    client.send(&spawn.correct(p).encode())?;
                }
                In::KeepAlive(p) => client.send(&Out::KeepAlive(p).encode())?,
                In::Ping(p) => client.send(&Out::Pong(p).encode())?,
                In::ChunkBatchFinished(_) => client.send(
                    &Out::ChunkBatchReceived(play::ChunkBatchReceived {
                        chunks_per_tick: 8.0,
                    })
                    .encode(),
                )?,
                In::Disconnect(p) => {
                    return Err(
                        horizon_protocol::text::plain(&p.reason, &Default::default()).into(),
                    );
                }
                In::PlayerInfoUpdate(p) => {
                    for entry in p.entries {
                        if let Some(n) = entry.name {
                            println!("Roster: {n} listed={:?}", entry.listed);
                            names.insert(entry.uuid, n);
                        }
                    }
                }
                In::PlayerInfoRemove(p) => {
                    for uuid in p.uuids {
                        if let Some(n) = names.remove(&uuid) {
                            println!("Left roster: {n}")
                        }
                    }
                }
                In::AddEntity(p) => {
                    if let Some(n) = names.get(&p.uuid) {
                        println!(
                            "Spawned {n} entity={} kind={} position={:?}",
                            p.id, p.kind, p.position
                        );
                        if let Some(f) = follow.as_mut()
                            && *n == f.target
                        {
                            f.tracked = Some((p.id, p.position));
                        }
                        players.insert(p.id, n.clone());
                    }
                }
                In::RemoveEntities(p) => {
                    for entity in p.ids {
                        if let Some(f) = follow.as_mut() {
                            f.lost(entity);
                        }
                        if let Some(n) = players.remove(&entity) {
                            println!("Removed entity: {n}")
                        }
                    }
                }
                In::SetEquipment(p) => {
                    if let Some(n) = players.get(&p.id) {
                        for (slot, item) in p.slots {
                            println!("Equipment {n} slot={slot} item={:?}", item.map(|s| s.item));
                        }
                    }
                }
                _ => return Err("world transition not supported yet".into()),
            }
        }
        if spawn.ready() {
            client.send(&Out::PlayerLoaded(Empty).encode())?;
            println!(
                "{name} loaded: entity={:?} pose={:?}",
                spawn.player_id, spawn.pose
            );
        }
    }
}

#[cfg(test)]
mod tests;
