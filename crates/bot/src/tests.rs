use super::*;
use std::{net::TcpListener, thread};

const NAME: &str = "PlayerTwo";

fn probe(reply: Clientbound) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let peer = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut server = Connection::from_stream(socket).unwrap();
        let (id, body) = server.recv().unwrap();
        assert!(matches!(handshake::Serverbound::decode(id, &body).unwrap(),
            handshake::Serverbound::Intention(p) if p.protocol == 777 && p.port == port && p.intent == handshake::LOGIN));
        let (id, body) = server.recv().unwrap();
        assert!(matches!(Serverbound::decode(id, &body).unwrap(),
            Serverbound::Hello(p) if p.name == NAME && p.uuid == offline_uuid(NAME)));
        server
            .send(&Clientbound::Compression(login::Compression { threshold: 1 }).encode())
            .unwrap();
        server.set_compression(1);
        server
            .send(
                &Clientbound::CookieRequest(login::CookieRequest {
                    key: "minecraft:test".into(),
                })
                .encode(),
            )
            .unwrap();
        let (id, body) = server.recv().unwrap();
        assert!(matches!(Serverbound::decode(id, &body).unwrap(),
            Serverbound::CookieResponse(p) if p.key == "minecraft:test" && p.payload.is_none()));
        server.send(&reply.encode()).unwrap();
        if matches!(reply, Clientbound::LoginFinished(ref p) if p.profile.uuid == offline_uuid(NAME))
        {
            let (id, body) = server.recv().unwrap();
            assert!(matches!(
                Serverbound::decode(id, &body).unwrap(),
                Serverbound::LoginAcknowledged(_)
            ));
        } else {
            assert!(server.recv().is_err());
        }
    });
    let result = login_local(port, NAME).map(drop);
    peer.join().unwrap();
    result
}

fn finished(uuid: u128) -> Clientbound {
    Clientbound::LoginFinished(login::LoginFinished {
        profile: login::GameProfile {
            uuid,
            name: NAME.into(),
            properties: vec![],
        },
        session: 1,
    })
}

#[test]
fn acknowledges_compressed_login() {
    probe(finished(offline_uuid(NAME))).unwrap();
}

#[test]
fn rejects_other_profile() {
    assert!(
        probe(finished(1))
            .unwrap_err()
            .to_string()
            .contains("profile")
    );
}

#[test]
fn stops_at_encryption_request() {
    let hello = Clientbound::Hello(login::Hello {
        server_id: String::new(),
        public_key: vec![1],
        challenge: vec![2],
        should_authenticate: true,
    });
    assert!(probe(hello).unwrap_err().to_string().contains("encrypted"));
}

#[test]
fn rejects_invalid_names_before_connecting() {
    for name in ["", "two words", "12345678901234567"] {
        assert!(
            login_local(0, name)
                .err()
                .unwrap()
                .to_string()
                .contains("ASCII")
        );
    }
}

#[test]
fn reports_server_refusal() {
    let refusal = Clientbound::Disconnect(login::Disconnect {
        reason_json: r#"{"text":"Server full"}"#.into(),
    });
    assert!(
        probe(refusal)
            .unwrap_err()
            .to_string()
            .contains("Server full")
    );
}
