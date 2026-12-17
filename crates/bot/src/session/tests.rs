use super::*;
use horizon_protocol::connection::Pipe;

fn position() -> play::PlayerPosition {
    play::PlayerPosition {
        teleport: 7,
        position: [-0.25, 64.0, -16.5],
        delta: [0.0; 3],
        yaw: 45.0,
        pitch: -10.0,
        relatives: 0,
    }
}

#[test]
fn spawn_waits_for_own_chunk_and_only_fires_once() {
    let mut spawn = Spawn::default();
    spawn.chunks.insert((0, -1));
    spawn.correct(position());
    assert!(!spawn.ready());
    spawn.player_id = Some(17);
    assert!(!spawn.ready());
    spawn.chunks.insert((-1, -2));
    assert!(spawn.ready());
    spawn.chunks.insert((-1, -2));
    assert!(!spawn.ready());
}

#[test]
fn teleport_resolves_relative_axes_before_acknowledging() {
    let mut spawn = Spawn::default();
    spawn.correct(position());
    let Out::AcceptTeleportation(p) = spawn.correct(play::PlayerPosition {
        teleport: 8,
        position: [1., 70., 2.],
        relatives: 1 | 4 | 8,
        yaw: 15.,
        pitch: 0.,
        ..position()
    }) else {
        panic!("missing teleport acknowledgement")
    };
    assert_eq!(p.id, 8);
    assert_eq!([p.x, p.y, p.z], [0.75, 70., -14.5]);
    assert_eq!([p.yaw, p.pitch], [60., 0.]);
}

#[test]
fn configuration_and_play_use_their_own_packet_states() -> Result<()> {
    use cfg::{Clientbound as C, Serverbound as S};
    let (left, right) = Pipe::pair();
    let mut peer = Connection::local(left);
    let bot = Connection::local(right);
    let ping = cfg::Ping { id: 52 };
    let heartbeat = cfg::KeepAlive { id: 321 };
    for message in [
        C::SelectKnownPacks(cfg::SelectKnownPacks {
            packs: vec![cfg::KnownPack {
                namespace: "test".into(),
                id: "extra".into(),
                version: "1".into(),
            }],
        }),
        C::Ping(ping.clone()),
        C::KeepAlive(heartbeat.clone()),
        C::FinishConfiguration(Empty),
    ] {
        peer.send(&message.encode())?;
    }
    for message in [
        In::PlayerPosition(position()),
        In::ChunkBatchFinished(play::ChunkBatchFinished { size: 2 }),
        In::Ping(ping.clone()),
        In::KeepAlive(heartbeat.clone()),
        In::StartConfiguration(Empty),
    ] {
        peer.send(&message.encode())?;
    }
    assert!(
        run(bot, "PlayerTwo", None)
            .unwrap_err()
            .to_string()
            .contains("world transition")
    );
    for expected in [
        S::ClientInformation(cfg::ClientInformation::new(4)),
        S::SelectKnownPacks(cfg::SelectKnownPacks { packs: vec![] }),
        S::Pong(ping.clone()),
        S::KeepAlive(heartbeat.clone()),
        S::FinishConfiguration(Empty),
    ] {
        let (id, body) = peer.recv()?;
        assert_eq!(S::decode(id, &body)?, expected);
    }
    for expected in [
        Spawn::default().correct(position()),
        Out::ChunkBatchReceived(play::ChunkBatchReceived {
            chunks_per_tick: 8.,
        }),
        Out::Pong(ping),
        Out::KeepAlive(heartbeat),
    ] {
        let (id, body) = peer.recv()?;
        assert_eq!(Out::decode(id, &body)?, expected);
    }
    Ok(())
}

#[test]
fn managed_updates_require_one_mode_and_three_finite_coordinates() {
    assert_eq!(
        parse_control("true -42.5 64 11"),
        Some((true, [-42.5, 64., 11.]))
    );
    assert_eq!(parse_control("false 1 2 3"), Some((false, [1., 2., 3.])));
    for input in [
        "true 0 NaN 0",
        "true 0 3",
        "stop 1 2 3",
        "true 1 2 3 4",
        "true 1 2 1e300",
    ] {
        assert_eq!(parse_control(input), None);
    }
}
