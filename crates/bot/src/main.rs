//! Loopback-only Horizon player client.
mod actions;
mod follow;
mod mining;
mod session;
mod terrain;
use horizon_protocol::{
    PROTOCOL_VERSION,
    connection::Connection,
    crypto::offline_uuid,
    packets::{
        Empty, handshake,
        login::{self, Clientbound, Serverbound},
    },
};
use std::{
    env,
    net::{Ipv4Addr, TcpStream},
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let (port, name, follow) = match args.as_slice() {
        [port, name] => (port, name, None),
        [port, name, target, root] if target != name => (
            port,
            name,
            Some(follow::Follow::new(
                target.clone(),
                terrain::Terrain::load(std::path::Path::new(root))?,
            )),
        ),
        _ => {
            return Err("usage: player2-bot PORT NAME [PLAYER_TO_FOLLOW HORIZON_RESOURCES]".into());
        }
    };
    session::run(login_local(port.parse()?, name)?, name, follow)
}

fn login_local(port: u16, name: &str) -> Result<Connection> {
    if !(1..=16).contains(&name.len())
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("expected 1–16 ASCII letters, digits or underscores".into());
    }
    let timeout = Duration::from_secs(5);
    let socket = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), timeout)?;
    socket.set_read_timeout(Some(Duration::from_secs(45)))?;
    socket.set_write_timeout(Some(timeout))?;
    let mut client = Connection::from_stream(socket)?;
    client.send(
        &handshake::Serverbound::Intention(handshake::Intention {
            protocol: PROTOCOL_VERSION,
            host: "127.0.0.1".into(),
            port,
            intent: handshake::LOGIN,
        })
        .encode(),
    )?;
    let uuid = offline_uuid(name);
    client.send(
        &Serverbound::Hello(login::ServerHello {
            name: name.into(),
            uuid,
        })
        .encode(),
    )?;
    for _ in 0..64 {
        let (id, data) = client.recv()?;
        let response = match Clientbound::decode(id, &data)? {
            Clientbound::Hello(_) => {
                return Err("encrypted login requires a separate supported session".into());
            }
            Clientbound::Disconnect(reason) => {
                return Err(format!("login rejected: {:?}", reason.reason_json).into());
            }
            Clientbound::Compression(packet) => {
                client.set_compression(packet.threshold);
                continue;
            }
            Clientbound::CookieRequest(request) => {
                Serverbound::CookieResponse(login::CookieResponse {
                    key: request.key,
                    payload: None,
                })
            }
            Clientbound::CustomQuery(query) => {
                Serverbound::CustomQueryAnswer(login::CustomQueryAnswer {
                    transaction: query.transaction,
                    payload: None,
                })
            }
            Clientbound::LoginFinished(packet) => {
                if packet.profile.uuid != uuid || packet.profile.name != name {
                    return Err("unexpected offline profile".into());
                }
                client.send(&Serverbound::LoginAcknowledged(Empty).encode())?;
                return Ok(client);
            }
            Clientbound::Unknown(..) => return Err(format!("unsupported login packet {id}").into()),
        };
        client.send(&response.encode())?;
    }
    Err("login packet limit exceeded".into())
}

#[cfg(test)]
mod tests;
