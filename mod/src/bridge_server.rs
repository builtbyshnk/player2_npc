use crate::protocol::{
    ClientMessage, DEFAULT_SERVER_BRIDGE_PORT, ServerMessage, VERSION, read_frame, write_frame,
};
use crate::server;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CODE_TTL: Duration = Duration::from_secs(120);

struct BridgeState {
    codes: HashMap<String, (u128, String, Instant)>,
    tokens: HashMap<String, (u128, String)>,
    players_by_name: HashMap<String, (u128, String)>,
    connections: HashMap<u128, (u64, mpsc::Sender<ServerMessage>)>,
}

impl Default for BridgeState {
    fn default() -> Self {
        Self {
            codes: HashMap::new(),
            tokens: HashMap::new(),
            players_by_name: HashMap::new(),
            connections: HashMap::new(),
        }
    }
}

pub fn is_allowed_player(name: &str) -> bool {
    let Ok(raw) = std::env::var("PLAYER2_ALLOWED_PLAYERS") else {
        return true;
    };
    let entries: Vec<_> = raw
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .collect();
    if entries.is_empty() {
        return true;
    }
    let target = name.trim();
    entries
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case(target))
}

pub fn register_player(uuid: u128, name: String) {
    let key = name.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    BRIDGE
        .lock()
        .unwrap()
        .players_by_name
        .insert(key, (uuid, name));
}

pub fn unregister_player(uuid: u128) {
    BRIDGE
        .lock()
        .unwrap()
        .players_by_name
        .retain(|_, (owner, _)| *owner != uuid);
}

static BRIDGE: LazyLock<Mutex<BridgeState>> = LazyLock::new(|| Mutex::new(BridgeState::default()));
static RUNNING: AtomicBool = AtomicBool::new(false);
static NEXT_CONN: AtomicU64 = AtomicU64::new(1);

pub fn start() {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let addr = std::env::var("PLAYER2_BRIDGE_ADDR")
        .unwrap_or_else(|_| format!("0.0.0.0:{DEFAULT_SERVER_BRIDGE_PORT}"));
    thread::spawn(move || {
        let Ok(listener) = TcpListener::bind(&addr) else {
            RUNNING.store(false, Ordering::SeqCst);
            return;
        };
        let _ = listener.set_nonblocking(true);
        while RUNNING.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    thread::spawn(move || handle_client(stream));
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(_) => break,
            }
        }
    });
}

pub fn stop() {
    RUNNING.store(false, Ordering::SeqCst);
    let mut bridge = BRIDGE.lock().unwrap();
    bridge.codes.clear();
    bridge.connections.clear();
}

pub fn create_link_code(uuid: u128, player_name: String) -> String {
    let mut bridge = BRIDGE.lock().unwrap();
    let now = Instant::now();
    bridge.codes.retain(|_, (_, _, expires)| *expires > now);
    bridge.codes.retain(|_, (owner, _, _)| *owner != uuid);
    let code = loop {
        let candidate = generate_code();
        if !bridge.codes.contains_key(&candidate) {
            break candidate;
        }
    };
    bridge
        .codes
        .insert(code.clone(), (uuid, player_name, now + CODE_TTL));
    code
}

pub fn send(uuid: u128, message: &ServerMessage) -> bool {
    let bridge = BRIDGE.lock().unwrap();
    bridge
        .connections
        .get(&uuid)
        .is_some_and(|(_, tx)| tx.send(message.clone()).is_ok())
}

fn handle_client(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Ok(hello) = read_frame::<_, ClientMessage>(&mut stream) else {
        return;
    };
    let (uuid, reply) = match hello {
        ClientMessage::AuthPlayer { version, player } => {
            if version != VERSION {
                let _ = write_frame(
                    &mut stream,
                    &ServerMessage::AuthError {
                        message: "Protocol version mismatch. Update Player 2 NPC.".into(),
                    },
                );
                return;
            }
            let key = player.trim().to_ascii_lowercase();
            if key.is_empty() {
                let _ = write_frame(
                    &mut stream,
                    &ServerMessage::AuthError {
                        message: "Enter your Minecraft username first.".into(),
                    },
                );
                return;
            }
            if !is_allowed_player(&player) {
                let _ = write_frame(
                    &mut stream,
                    &ServerMessage::AuthError {
                        message: "Player 2 NPC is not enabled for your account.".into(),
                    },
                );
                return;
            }
            let mut bridge = BRIDGE.lock().unwrap();
            let Some((uuid, canonical)) = bridge.players_by_name.get(&key).cloned() else {
                let _ = write_frame(
                    &mut stream,
                    &ServerMessage::AuthError {
                        message: format!("Join the server as {player} first, then click Connect."),
                    },
                );
                return;
            };
            let token = generate_token();
            bridge.tokens.retain(|_, (owner, _)| *owner != uuid);
            bridge
                .tokens
                .insert(token.clone(), (uuid, canonical.clone()));
            (
                uuid,
                ServerMessage::Linked {
                    token,
                    player: canonical,
                },
            )
        }
        ClientMessage::Link { version, code } => {
            if version != VERSION {
                let _ = write_frame(
                    &mut stream,
                    &ServerMessage::AuthError {
                        message: "Protocol version mismatch. Update Player 2 NPC.".into(),
                    },
                );
                return;
            }
            let normalized = code.trim().to_ascii_uppercase();
            let mut bridge = BRIDGE.lock().unwrap();
            let now = Instant::now();
            bridge.codes.retain(|_, (_, _, expires)| *expires > now);
            let Some((uuid, player, _)) = bridge.codes.remove(&normalized) else {
                let _ = write_frame(
                    &mut stream,
                    &ServerMessage::AuthError {
                        message: "Invalid or expired link code. Run /companion link in-game."
                            .into(),
                    },
                );
                return;
            };
            let token = generate_token();
            bridge.tokens.retain(|_, (owner, _)| *owner != uuid);
            bridge.tokens.insert(token.clone(), (uuid, player.clone()));
            (uuid, ServerMessage::Linked { token, player })
        }
        ClientMessage::Auth { version, token } => {
            if version != VERSION {
                let _ = write_frame(
                    &mut stream,
                    &ServerMessage::AuthError {
                        message: "Protocol version mismatch. Update Player 2 NPC.".into(),
                    },
                );
                return;
            }
            let bridge = BRIDGE.lock().unwrap();
            let Some((uuid, _)) = bridge.tokens.get(token.trim()).cloned() else {
                let _ = write_frame(
                    &mut stream,
                    &ServerMessage::AuthError {
                        message: "Session expired. Run /companion link in-game to reconnect."
                            .into(),
                    },
                );
                return;
            };
            (uuid, ServerMessage::Welcome)
        }
        _ => return,
    };

    let _ = stream.set_read_timeout(None);
    if write_frame(&mut stream, &reply).is_err() {
        return;
    }

    let Ok(mut writer_stream) = stream.try_clone() else {
        return;
    };
    let conn_id = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel::<ServerMessage>();
    {
        let mut bridge = BRIDGE.lock().unwrap();
        bridge.connections.insert(uuid, (conn_id, tx));
    }
    server::receive_uuid(uuid, ClientMessage::Ready { ready: true });

    let writer = thread::spawn(move || {
        while let Ok(msg) = rx.recv() {
            if write_frame(&mut writer_stream, &msg).is_err() {
                break;
            }
        }
        let _ = writer_stream.shutdown(Shutdown::Both);
    });

    while let Ok(message) = read_frame::<_, ClientMessage>(&mut stream) {
        server::receive_uuid(uuid, message);
    }

    let _ = stream.shutdown(Shutdown::Both);
    let _ = writer.join();

    let mut bridge = BRIDGE.lock().unwrap();
    if bridge
        .connections
        .get(&uuid)
        .is_some_and(|(id, _)| *id == conn_id)
    {
        bridge.connections.remove(&uuid);
        drop(bridge);
        server::receive_uuid(uuid, ClientMessage::Ready { ready: false });
    }
}

fn entropy_bytes() -> [u8; 32] {
    let mut out = [0u8; 32];
    #[cfg(unix)]
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if file.read_exact(&mut out).is_ok() {
            return out;
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for (idx, chunk) in out.chunks_exact_mut(8).enumerate() {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(now);
        h.write_usize(idx);
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    out
}

fn generate_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let bytes = entropy_bytes();
    (0..6)
        .map(|i| ALPHABET[bytes[i] as usize % ALPHABET.len()] as char)
        .collect()
}

fn generate_token() -> String {
    entropy_bytes().iter().map(|b| format!("{b:02x}")).collect()
}
