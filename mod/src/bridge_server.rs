use crate::protocol::{
    ClientMessage, DEFAULT_SERVER_BRIDGE_PORT, ServerMessage, VERSION, read_frame, write_frame,
};
use crate::server;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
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

fn token_store_path() -> std::path::PathBuf {
    if std::path::Path::new("/data").is_dir() {
        std::path::PathBuf::from("/data/player2-bridge-tokens.json")
    } else {
        std::path::PathBuf::from("player2-bridge-tokens.json")
    }
}

fn load_persisted_tokens() -> HashMap<String, (u128, String)> {
    let Ok(bytes) = std::fs::read(token_store_path()) else {
        return HashMap::new();
    };
    let Ok(entries) = serde_json::from_slice::<HashMap<String, (String, String)>>(&bytes) else {
        return HashMap::new();
    };
    entries
        .into_iter()
        .filter_map(|(token, (uuid_hex, player))| {
            u128::from_str_radix(&uuid_hex, 16)
                .ok()
                .map(|uuid| (token, (uuid, player)))
        })
        .collect()
}

fn save_persisted_tokens(tokens: &HashMap<String, (u128, String)>) {
    let encoded: HashMap<&str, (String, &str)> = tokens
        .iter()
        .map(|(token, (uuid, player))| (token.as_str(), (format!("{uuid:032x}"), player.as_str())))
        .collect();
    let Ok(bytes) = serde_json::to_vec_pretty(&encoded) else {
        return;
    };
    let path = token_store_path();
    let _ = std::fs::write(&path, bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
}

static BRIDGE: LazyLock<Mutex<BridgeState>> = LazyLock::new(|| {
    Mutex::new(BridgeState {
        tokens: load_persisted_tokens(),
        ..BridgeState::default()
    })
});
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum TransportKind {
    Raw,
    WebSocket,
}

struct Transport {
    stream: TcpStream,
    kind: TransportKind,
}

impl Transport {
    fn accept(mut stream: TcpStream) -> io::Result<Self> {
        let mut prefix = [0u8; 4];
        let mut tries = 0;
        let n = loop {
            let n = stream.peek(&mut prefix)?;
            if n == 0 || n == 4 || prefix[0] != b'G' || tries >= 10 {
                break n;
            }
            tries += 1;
            thread::sleep(Duration::from_millis(5));
        };
        if n == 4 && prefix.eq_ignore_ascii_case(b"GET ") {
            ws_handshake(&mut stream)?;
            Ok(Self {
                stream,
                kind: TransportKind::WebSocket,
            })
        } else {
            Ok(Self {
                stream,
                kind: TransportKind::Raw,
            })
        }
    }

    fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            stream: self.stream.try_clone()?,
            kind: self.kind,
        })
    }

    fn set_read_timeout(&self, dur: Option<Duration>) -> io::Result<()> {
        self.stream.set_read_timeout(dur)
    }

    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        self.stream.shutdown(how)
    }

    fn read_msg<T: DeserializeOwned>(&mut self) -> io::Result<T> {
        match self.kind {
            TransportKind::Raw => read_frame(&mut self.stream),
            TransportKind::WebSocket => read_ws_frame(&mut self.stream),
        }
    }

    fn write_msg<T: Serialize>(&mut self, msg: &T) -> io::Result<()> {
        match self.kind {
            TransportKind::Raw => write_frame(&mut self.stream, msg),
            TransportKind::WebSocket => write_ws_frame(&mut self.stream, msg),
        }
    }
}

fn handle_client(stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut transport = match Transport::accept(stream) {
        Ok(t) => t,
        Err(err) => {
            eprintln!("player2_npc bridge accept failed: {err}");
            return;
        }
    };
    let hello = match transport.read_msg::<ClientMessage>() {
        Ok(msg) => msg,
        Err(err) => {
            eprintln!("player2_npc bridge handshake read failed: {err}");
            return;
        }
    };
    // Older desktop builds send the manual entry as AuthPlayer, even for a link code.
    let hello = match hello {
        ClientMessage::AuthPlayer { version, player }
            if BRIDGE
                .lock()
                .unwrap()
                .codes
                .contains_key(&player.trim().to_ascii_uppercase()) =>
        {
            ClientMessage::Link {
                version,
                code: player,
            }
        }
        other => other,
    };
    let (uuid, reply) = match hello {
        ClientMessage::AuthPlayer { version, player } => {
            if version != VERSION {
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: "Protocol version mismatch. Update Player 2 NPC.".into(),
                });
                return;
            }
            let key = player.trim().to_ascii_lowercase();
            if key.is_empty() {
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: "Enter your Minecraft username first.".into(),
                });
                return;
            }
            if crate::player_bot::enabled(player.trim()) {
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: "Use /companion link and enter the code instead of your username."
                        .into(),
                });
                return;
            }
            if !is_allowed_player(&player) {
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: "Player 2 NPC is not enabled for your account.".into(),
                });
                return;
            }
            let mut bridge = BRIDGE.lock().unwrap();
            let Some((uuid, canonical)) = bridge.players_by_name.get(&key).cloned() else {
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: format!("Join the server as {player} first, then click Connect."),
                });
                return;
            };
            let token = generate_token();
            bridge.tokens.retain(|_, (owner, _)| *owner != uuid);
            bridge
                .tokens
                .insert(token.clone(), (uuid, canonical.clone()));
            save_persisted_tokens(&bridge.tokens);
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
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: "Protocol version mismatch. Update Player 2 NPC.".into(),
                });
                return;
            }
            let normalized = code.trim().to_ascii_uppercase();
            let mut bridge = BRIDGE.lock().unwrap();
            let now = Instant::now();
            bridge.codes.retain(|_, (_, _, expires)| *expires > now);
            let Some((uuid, player, _)) = bridge.codes.remove(&normalized) else {
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: "Invalid or expired link code. Run /companion link in-game.".into(),
                });
                return;
            };
            let token = generate_token();
            bridge.tokens.retain(|_, (owner, _)| *owner != uuid);
            bridge.tokens.insert(token.clone(), (uuid, player.clone()));
            save_persisted_tokens(&bridge.tokens);
            (uuid, ServerMessage::Linked { token, player })
        }
        ClientMessage::Auth { version, token } => {
            if version != VERSION {
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: "Protocol version mismatch. Update Player 2 NPC.".into(),
                });
                return;
            }
            let bridge = BRIDGE.lock().unwrap();
            let Some((uuid, _)) = bridge.tokens.get(token.trim()).cloned() else {
                let _ = transport.write_msg(&ServerMessage::AuthError {
                    message: "Session expired. Run /companion link in-game to reconnect.".into(),
                });
                return;
            };
            (uuid, ServerMessage::Welcome)
        }
        _ => return,
    };

    let _ = transport.set_read_timeout(None);
    if transport.write_msg(&reply).is_err() {
        return;
    }

    let Ok(mut writer_stream) = transport.try_clone() else {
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
            if writer_stream.write_msg(&msg).is_err() {
                break;
            }
        }
        let _ = writer_stream.shutdown(Shutdown::Both);
    });

    while let Ok(message) = transport.read_msg::<ClientMessage>() {
        server::receive_uuid(uuid, message);
    }

    let _ = transport.shutdown(Shutdown::Both);

    let mut bridge = BRIDGE.lock().unwrap();
    if bridge
        .connections
        .get(&uuid)
        .is_some_and(|(id, _)| *id == conn_id)
    {
        bridge.connections.remove(&uuid);
        server::receive_uuid(uuid, ClientMessage::Ready { ready: false });
    }
    drop(bridge);
    let _ = writer.join();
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

fn ws_handshake(stream: &mut TcpStream) -> io::Result<()> {
    let mut buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if buf.len() >= 8192 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WebSocket HTTP header too large",
            ));
        }
        stream.read_exact(&mut byte)?;
        buf.push(byte[0]);
    }
    let headers = std::str::from_utf8(&buf)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8 HTTP headers"))?;
    let key = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("sec-websocket-key")
                .then(|| value.trim())
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Sec-WebSocket-Key"))?;

    let mut accept_input = String::with_capacity(key.len() + 36);
    accept_input.push_str(key);
    accept_input.push_str("258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let accept = base64_encode(&sha1_digest(accept_input.as_bytes()));

    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

fn read_ws_frame<T: DeserializeOwned>(stream: &mut TcpStream) -> io::Result<T> {
    use crate::protocol::MAX_FRAME;
    let mut message = Vec::new();
    loop {
        let mut header = [0u8; 2];
        stream.read_exact(&mut header)?;
        let fin = (header[0] & 0x80) != 0;
        let opcode = header[0] & 0x0f;
        let masked = (header[1] & 0x80) != 0;
        let len_code = header[1] & 0x7f;
        let len = match len_code {
            126 => {
                let mut ext = [0u8; 2];
                stream.read_exact(&mut ext)?;
                u16::from_be_bytes(ext) as usize
            }
            127 => {
                let mut ext = [0u8; 8];
                stream.read_exact(&mut ext)?;
                let n = u64::from_be_bytes(ext);
                usize::try_from(n).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "WebSocket frame too large")
                })?
            }
            n => n as usize,
        };
        if len > MAX_FRAME || message.len() + len > MAX_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WebSocket frame exceeds limit",
            ));
        }
        let mut mask = [0u8; 4];
        if masked {
            stream.read_exact(&mut mask)?;
        }
        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload)?;
        if masked {
            for (idx, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[idx % 4];
            }
        }
        match opcode {
            0x8 => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "WebSocket closed",
                ));
            }
            0x9 => {
                write_ws_raw(stream, 0xA, &payload)?;
            }
            0xA => {}
            0x0 | 0x1 | 0x2 => {
                message.extend_from_slice(&payload);
                if fin {
                    return serde_json::from_slice(&message)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unsupported WebSocket opcode",
                ));
            }
        }
    }
}

fn write_ws_frame<T: Serialize>(stream: &mut TcpStream, value: &T) -> io::Result<()> {
    let bytes =
        serde_json::to_vec(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_ws_raw(stream, 0x1, &bytes)
}

fn write_ws_raw(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let len = payload.len();
    let mut frame = Vec::with_capacity(10 + len);
    frame.push(0x80 | (opcode & 0x0f));
    if len < 126 {
        frame.push(len as u8);
    } else if len <= u16::MAX as usize {
        frame.push(126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)?;
    stream.flush()
}

fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, h) in [h0, h1, h2, h3, h4].into_iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&h.to_be_bytes());
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_websocket_accept_vector() {
        let key = "dGhlIHNhbXBsZSBub25jZQ==258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
        assert_eq!(
            base64_encode(&sha1_digest(key.as_bytes())),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }
}
