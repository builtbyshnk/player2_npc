use crate::audio::{self, Recording};
use crate::provider::{Provider, Settings};
use player2_npc_protocol::{
    ClientMessage, DEFAULT_SERVER_BRIDGE_PORT, Endpoint, ServerMessage, ToDesktop, ToGame, VERSION,
    read_frame, write_frame,
};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tungstenite::Message as WsMessage;
use tungstenite::stream::MaybeTlsStream;

#[derive(Clone, Default)]
pub struct State {
    pub settings: Settings,
    pub ready: bool,
    pub generation: u64,
    pub connected: usize,
    pub activity: String,
}

pub type Shared = Arc<Mutex<State>>;

pub fn start(directory: &Path, shared: Shared) -> io::Result<()> {
    let mut directories = vec![directory.to_path_buf()];
    if let Some(free) = horizon_free_directory()
        && free != directory
    {
        directories.push(free);
    }
    start_in_directories(&directories, shared)
}

fn horizon_free_directory() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let root = PathBuf::from(std::env::var_os("HOME")?).join(".local/share/horizon-free");
        root.is_dir().then(|| root.join("config/horizon-companion"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn start_in_directories(directories: &[PathBuf], shared: Shared) -> io::Result<()> {
    for directory in directories {
        fs::create_dir_all(directory)?;
        let endpoint_path = directory.join("endpoint.json");
        if let Ok(bytes) = fs::read(&endpoint_path)
            && let Ok(endpoint) = serde_json::from_slice::<Endpoint>(&bytes)
            && TcpStream::connect_timeout(
                &(Ipv4Addr::LOCALHOST, endpoint.port).into(),
                Duration::from_millis(150),
            )
            .is_ok()
        {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another companion app is already running",
            ));
        }
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let endpoint = Endpoint {
        port: listener.local_addr()?.port(),
        token: token.clone(),
        version: VERSION,
    };
    for directory in directories {
        let endpoint_path = directory.join("endpoint.json");
        let mut file = OpenOptions::new();
        file.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            file.mode(0o600);
        }
        let temp = directory.join(format!("endpoint.{}.tmp", &token[..16]));
        let mut db = file.open(&temp)?;
        db.write_all(&serde_json::to_vec(&endpoint).map_err(io::Error::other)?)?;
        drop(db);
        if let Err(error) = fs::rename(&temp, endpoint_path) {
            let _ = fs::remove_file(temp);
            return Err(error);
        }
    }

    thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let shared = shared.clone();
            let token = token.clone();
            thread::spawn(move || {
                let _ = connection(stream, &token, shared);
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishes_the_same_private_endpoint_for_both_launchers() {
        let root = std::env::temp_dir().join(format!("player2-bridge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = vec![root.join("standard"), root.join("free")];
        let shared = Arc::new(Mutex::new(State::default()));
        start_in_directories(&dirs, shared.clone()).unwrap();
        let first = std::fs::read(dirs[0].join("endpoint.json")).unwrap();
        let second = std::fs::read(dirs[1].join("endpoint.json")).unwrap();
        assert_eq!(first, second);
        let endpoint: Endpoint = serde_json::from_slice(&first).unwrap();
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, endpoint.port)).is_ok());
        assert_eq!(
            start_in_directories(&dirs, shared).unwrap_err().kind(),
            io::ErrorKind::AddrInUse
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(dirs[1].join("endpoint.json"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_dns_txt_bridge_record() {
        let doh = serde_json::json!({
            "Status": 0,
            "Answer": [
                {"name": "_player2npc.play.example.com.", "type": 16, "data": "\"wss://npc.example.com\""}
            ]
        });
        assert_eq!(
            parse_doh_txt_target(&doh),
            Some("wss://npc.example.com".to_string())
        );
        let tcp_doh = serde_json::json!({
            "Status": 0,
            "Answer": [
                {"name": "_player2npc.play.example.com.", "type": 16, "data": "\"bridge.example.com:25576\""}
            ]
        });
        assert_eq!(
            parse_doh_txt_target(&tcp_doh),
            Some("bridge.example.com:25576".to_string())
        );
    }

    #[test]
    fn resolves_tunnel_and_websocket_addresses() {
        assert_eq!(
            normalize_server_addr("https://bridge.example.com"),
            "wss://bridge.example.com"
        );
        assert_eq!(
            normalize_server_addr("wss://bridge.example.com"),
            "wss://bridge.example.com"
        );
        assert_eq!(
            normalize_server_addr("play.example.com"),
            "play.example.com:25575"
        );
        let ws = resolve_bridge_targets("wss://bridge.example.com");
        assert_eq!(ws.len(), 1);
        assert!(matches!(
            &ws[0],
            BridgeTarget::WebSocket(url) if url == "wss://bridge.example.com"
        ));
        let tcp = resolve_bridge_targets("play.example.com");
        assert_eq!(tcp.len(), 1);
        assert!(matches!(
            &tcp[0],
            BridgeTarget::Tcp(addr) if addr == "play.example.com:25575"
        ));
    }

    #[test]
    fn local_bridge_requires_the_endpoint_token_and_sends_settings() {
        let shared = Arc::new(Mutex::new(State::default()));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server_state = shared.clone();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            assert_eq!(
                connection(stream, "secret", server_state.clone())
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::PermissionDenied
            );
            let (stream, _) = listener.accept().unwrap();
            connection(stream, "secret", server_state).unwrap();
        });

        let mut client = TcpStream::connect(address).unwrap();
        write_frame(
            &mut client,
            &ToDesktop::Auth {
                version: VERSION,
                token: "wrong".into(),
            },
        )
        .unwrap();
        assert!(read_frame::<_, ToGame>(&mut client).is_err());
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write_frame(
            &mut client,
            &ToDesktop::Auth {
                version: VERSION,
                token: "secret".into(),
            },
        )
        .unwrap();
        assert!(matches!(
            read_frame::<_, ToGame>(&mut client).unwrap(),
            ToGame::Settings { ready: false, companion_name, .. } if companion_name == "Companion"
        ));
        write_frame(
            &mut client,
            &ToDesktop::Game {
                world: 2,
                message: ServerMessage::Prompt(player2_npc_protocol::Prompt {
                    request: 5,
                    text: "stay here".into(),
                    aimed_mob: None,
                    nearby_mobs: vec![],
                    context: None,
                }),
            },
        )
        .unwrap();
        assert!(matches!(
            read_frame::<_, ToGame>(&mut client).unwrap(),
            ToGame::Game {
                world: 2,
                message: ClientMessage::Failed { request: 5 }
            }
        ));
        drop(client);
        server.join().unwrap();
        assert_eq!(shared.lock().unwrap().connected, 0);
    }
}

enum Job {
    Game {
        request: u64,
        result: Result<player2_npc_protocol::Intent, String>,
    },
    Voice {
        result: Result<String, String>,
    },
}

fn connection(mut writer: TcpStream, token: &str, shared: Shared) -> io::Result<()> {
    writer.set_read_timeout(Some(Duration::from_secs(3)))?;
    writer.set_write_timeout(Some(Duration::from_secs(3)))?;
    let auth = read_frame::<_, ToDesktop>(&mut writer)?;
    if !matches!(auth, ToDesktop::Auth { version: VERSION, token: peer } if peer.as_bytes().ct_eq(token.as_bytes()).into())
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "local bridge authorization failed",
        ));
    }
    writer.set_read_timeout(None)?;
    {
        let mut state = shared.lock().unwrap();
        if state.connected >= 4 {
            return Err(io::Error::other("too many connected Horizon clients"));
        }
        state.connected += 1;
    }
    let result = serve(&mut writer, &shared);
    let _ = writer.shutdown(Shutdown::Both);
    shared.lock().unwrap().connected -= 1;
    result
}

fn serve(writer: &mut TcpStream, shared: &Shared) -> io::Result<()> {
    let mut reader = writer.try_clone()?;
    let (incoming, receive) = mpsc::sync_channel(12);
    thread::spawn(move || {
        while let Ok(message) = read_frame::<_, ToDesktop>(&mut reader) {
            if incoming.send(message).is_err() {
                break;
            }
        }
    });
    let (results, jobs) = mpsc::channel();
    let mut generation = None;
    let mut world = 0u64;
    let mut job_epoch = 0u64;
    let mut pending = None;
    let mut transcribing = false;
    let mut recording: Option<(Recording, Instant)> = None;
    let mut speaking = None;
    loop {
        let state = shared.lock().unwrap().clone();
        if generation != Some(state.generation) {
            generation = Some(state.generation);
            recording = None;
            pending = None;
            transcribing = false;
            job_epoch = job_epoch.wrapping_add(1);
            write_frame(
                writer,
                &ToGame::Settings {
                    ready: state.ready,
                    push_to_talk: state.settings.voice.then_some(state.settings.key.clone()),
                    companion_name: state.settings.companion_name.clone(),
                },
            )?;
        }
        let mut events = Vec::new();
        match receive.recv_timeout(Duration::from_millis(20)) {
            Ok(event) => {
                events.push(event);
                while let Ok(event) = receive.try_recv() {
                    events.push(event);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
        for event in events {
            if let Some(next_world) = event.world()
                && next_world != world
            {
                world = next_world;
                job_epoch = job_epoch.wrapping_add(1);
                recording = None;
                pending = None;
                transcribing = false;
            }
            match event {
                ToDesktop::Auth { .. } => return Err(io::Error::other("duplicate authorization")),
                ToDesktop::Game {
                    message: ServerMessage::Prompt(prompt),
                    ..
                } => {
                    let request = prompt.request;
                    if !state.ready || pending.is_some() {
                        write_frame(
                            writer,
                            &ToGame::Game {
                                world,
                                message: ClientMessage::Failed { request },
                            },
                        )?;
                        continue;
                    }
                    let results = results.clone();
                    pending = Some(request);
                    let epoch = job_epoch;
                    let settings = state.settings.clone();
                    thread::spawn(move || {
                        let result = Provider::new()
                            .and_then(|provider| provider.decide(&settings, &prompt));
                        let _ = results.send((epoch, Job::Game { request, result }));
                    });
                }
                ToDesktop::Game {
                    message: ServerMessage::Outcome { text },
                    ..
                } => {
                    if state.settings.speak
                        && player2_npc_protocol::valid_text(&text, player2_npc_protocol::MAX_REPLY)
                        && speaking
                            .as_ref()
                            .is_none_or(thread::JoinHandle::is_finished)
                    {
                        let shared = shared.clone();
                        speaking = Some(thread::spawn(move || {
                            if let Err(error) = Provider::new()
                                .and_then(|provider| provider.speak(&text))
                                .and_then(audio::play)
                            {
                                shared.lock().unwrap().activity = error;
                            }
                        }));
                    }
                }
                ToDesktop::Game {
                    message:
                        ServerMessage::Welcome
                        | ServerMessage::Linked { .. }
                        | ServerMessage::AuthError { .. },
                    ..
                } => {}
                ToDesktop::VoiceStart { .. }
                    if state.ready && state.settings.voice && !transcribing =>
                {
                    match Recording::start(state.settings.microphone.as_deref()) {
                        Ok(input) => {
                            recording = Some((input, Instant::now()));
                            write_frame(
                                writer,
                                &ToGame::Status {
                                    text: "Listening…".into(),
                                },
                            )?;
                        }
                        Err(text) => write_frame(writer, &ToGame::Status { text })?,
                    }
                }
                ToDesktop::VoiceStop { .. } => {
                    if let Some((input, _)) = recording.take() {
                        let results = results.clone();
                        let epoch = job_epoch;
                        match input.finish() {
                            Ok((audio, _)) => {
                                transcribing = true;
                                write_frame(
                                    writer,
                                    &ToGame::Status {
                                        text: "Transcribing…".into(),
                                    },
                                )?;
                                thread::spawn(move || {
                                    let result = Provider::new()
                                        .and_then(|provider| provider.transcribe(audio));
                                    let _ = results.send((epoch, Job::Voice { result }));
                                });
                            }
                            Err(text) => write_frame(writer, &ToGame::Status { text })?,
                        }
                    }
                }
                ToDesktop::VoiceCancel { .. } => {
                    recording = None;
                }
                ToDesktop::WorldLeft { .. } => {
                    recording = None;
                    pending = None;
                    transcribing = false;
                    job_epoch = job_epoch.wrapping_add(1);
                }
                ToDesktop::VoiceStart { .. } => {}
            }
        }
        if recording
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= Duration::from_secs(20))
        {
            recording = None;
            write_frame(
                writer,
                &ToGame::Status {
                    text: "Recording stopped after 20 seconds".into(),
                },
            )?;
        }
        while let Ok((epoch, job)) = jobs.try_recv() {
            if epoch != job_epoch {
                continue;
            }
            let (reply, error) = match job {
                Job::Game { request, result } if pending == Some(request) => {
                    pending = None;
                    match result {
                        Ok(intent) => (Some(ClientMessage::Resolve { request, intent }), None),
                        Err(error) => (Some(ClientMessage::Failed { request }), Some(error)),
                    }
                }
                Job::Voice { result } => {
                    transcribing = false;
                    match result {
                        Ok(text) => (Some(ClientMessage::Transcript { text }), None),
                        Err(error) => (None, Some(error)),
                    }
                }
                _ => continue,
            };
            if let Some(text) = error {
                shared.lock().unwrap().activity = text.clone();
                write_frame(writer, &ToGame::Status { text })?;
            }
            if let Some(reply) = reply {
                write_frame(
                    writer,
                    &ToGame::Game {
                        world,
                        message: reply,
                    },
                )?;
            }
        }
    }
}

pub enum ServerAuth {
    Player(String),
    Link(String),
    Token(String),
}

pub enum VoiceCommand {
    Start,
    Stop,
    Cancel,
    Disconnect,
}

pub enum ServerEvent {
    Linked { token: String, player: String },
    Connected,
    Disconnected(String),
}

pub fn normalize_server_addr(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("wss://") || lower.starts_with("ws://") {
        return trimmed.to_owned();
    }
    if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("HTTPS://"))
    {
        return format!("wss://{rest}");
    }
    if let Some(rest) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("HTTP://"))
    {
        return format!("ws://{rest}");
    }
    if trimmed.starts_with('[') {
        if trimmed.contains("]:") {
            trimmed.to_owned()
        } else {
            format!("{trimmed}:{DEFAULT_SERVER_BRIDGE_PORT}")
        }
    } else if trimmed.contains(':') {
        trimmed.to_owned()
    } else {
        format!("{trimmed}:{DEFAULT_SERVER_BRIDGE_PORT}")
    }
}

enum BridgeTarget {
    Tcp(String),
    WebSocket(String),
}

fn resolve_bridge_targets(input: &str) -> Vec<BridgeTarget> {
    let normalized = normalize_server_addr(input);
    let lower = normalized.to_ascii_lowercase();
    if lower.starts_with("ws://") || lower.starts_with("wss://") {
        return vec![BridgeTarget::WebSocket(normalized)];
    }
    let trimmed = input.trim().trim_end_matches('.');
    if !trimmed.is_empty()
        && !trimmed.contains(':')
        && !trimmed.starts_with('[')
        && trimmed.parse::<std::net::IpAddr>().is_err()
        && !trimmed.eq_ignore_ascii_case("localhost")
        && let Some(discovered) = discover_dns_bridge_target(trimmed)
    {
        let mut targets = Vec::with_capacity(2);
        let disc_lower = discovered.to_ascii_lowercase();
        if disc_lower.starts_with("ws://") || disc_lower.starts_with("wss://") {
            targets.push(BridgeTarget::WebSocket(discovered));
        } else {
            targets.push(BridgeTarget::Tcp(normalize_server_addr(&discovered)));
        }
        targets.push(BridgeTarget::Tcp(normalized));
        return targets;
    }
    vec![BridgeTarget::Tcp(normalized)]
}

pub fn discover_dns_bridge_target(host: &str) -> Option<String> {
    let trimmed = host.trim().trim_end_matches('.');
    if trimmed.is_empty()
        || trimmed.contains(':')
        || trimmed.starts_with('[')
        || trimmed.parse::<std::net::IpAddr>().is_ok()
        || trimmed.eq_ignore_ascii_case("localhost")
    {
        return None;
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .ok()?;
    let url = format!("https://cloudflare-dns.com/dns-query?name=_player2npc.{trimmed}&type=TXT");
    let resp = client
        .get(url)
        .header("Accept", "application/dns-json")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().ok()?;
    parse_doh_txt_target(&json)
}

fn parse_doh_txt_target(json: &serde_json::Value) -> Option<String> {
    let answers = json.get("Answer")?.as_array()?;
    for answer in answers {
        if answer.get("type").and_then(|v| v.as_u64()) != Some(16) {
            continue;
        }
        let Some(raw) = answer.get("data").and_then(|v| v.as_str()) else {
            continue;
        };
        let cleaned = raw.trim().trim_matches('"').trim();
        let lower = cleaned.to_ascii_lowercase();
        if lower.starts_with("wss://")
            || lower.starts_with("ws://")
            || (!cleaned.is_empty() && !cleaned.contains(char::is_whitespace))
        {
            return Some(cleaned.to_owned());
        }
    }
    None
}

enum BridgeConn {
    Tcp {
        writer: TcpStream,
        receive: mpsc::Receiver<ServerMessage>,
    },
    Ws(Box<tungstenite::WebSocket<MaybeTlsStream<TcpStream>>>),
}

impl BridgeConn {
    fn connect(target: &BridgeTarget, timeout: Duration) -> Result<Self, String> {
        match target {
            BridgeTarget::Tcp(normalized) => {
                let mut addrs = normalized
                    .to_socket_addrs()
                    .map_err(|_| format!("Could not resolve server address: {normalized}"))?;
                let sock_addr = addrs
                    .next()
                    .ok_or_else(|| format!("Could not resolve server address: {normalized}"))?;
                let stream = TcpStream::connect_timeout(&sock_addr, timeout).map_err(|_| {
                    format!(
                        "Could not connect to {normalized}. Make sure the server is running and port {DEFAULT_SERVER_BRIDGE_PORT} is open."
                    )
                })?;
                let _ = stream.set_read_timeout(Some(Duration::from_secs(6)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(6)));
                let reader = stream
                    .try_clone()
                    .map_err(|e| format!("Could not clone TCP stream: {e}"))?;
                let (incoming, receive) = mpsc::sync_channel(12);
                thread::spawn(move || {
                    let mut reader = reader;
                    while let Ok(message) = read_frame::<_, ServerMessage>(&mut reader) {
                        if incoming.send(message).is_err() {
                            break;
                        }
                    }
                });
                Ok(Self::Tcp {
                    writer: stream,
                    receive,
                })
            }
            BridgeTarget::WebSocket(url) => {
                let (mut ws, _) = tungstenite::connect(url.as_str())
                    .map_err(|err| format!("Could not connect to tunnel {url}: {err}"))?;
                set_ws_timeouts(&mut ws, Some(Duration::from_secs(6)));
                Ok(Self::Ws(Box::new(ws)))
            }
        }
    }

    fn enter_loop_mode(&mut self) {
        match self {
            Self::Tcp { writer, .. } => {
                let _ = writer.set_read_timeout(None);
            }
            Self::Ws(ws) => {
                set_ws_timeouts(ws, Some(Duration::from_millis(20)));
            }
        }
    }

    fn send(&mut self, msg: &ClientMessage) -> io::Result<()> {
        match self {
            Self::Tcp { writer, .. } => write_frame(writer, msg),
            Self::Ws(ws) => {
                let json = serde_json::to_string(msg)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                ws.send(WsMessage::Text(json.into())).map_err(ws_err_to_io)
            }
        }
    }

    fn recv_handshake(&mut self) -> io::Result<ServerMessage> {
        match self {
            Self::Tcp { receive, .. } => receive
                .recv_timeout(Duration::from_secs(6))
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "handshake timed out")),
            Self::Ws(ws) => loop {
                match ws.read() {
                    Ok(WsMessage::Text(text)) => {
                        return serde_json::from_str(&text)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
                    }
                    Ok(WsMessage::Binary(bytes)) => {
                        return serde_json::from_slice(&bytes)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e));
                    }
                    Ok(WsMessage::Ping(data)) => {
                        let _ = ws.send(WsMessage::Pong(data));
                    }
                    Ok(WsMessage::Pong(_)) => {}
                    Ok(WsMessage::Close(_)) => {
                        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed"));
                    }
                    Ok(WsMessage::Frame(_)) => {}
                    Err(err) => return Err(ws_err_to_io(err)),
                }
            },
        }
    }

    fn poll_next(&mut self) -> io::Result<Option<ServerMessage>> {
        match self {
            Self::Tcp { receive, .. } => match receive.recv_timeout(Duration::from_millis(20)) {
                Ok(msg) => Ok(Some(msg)),
                Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    Err(io::Error::new(io::ErrorKind::UnexpectedEof, "disconnected"))
                }
            },
            Self::Ws(ws) => loop {
                match ws.read() {
                    Ok(WsMessage::Text(text)) => {
                        let msg = serde_json::from_str(&text)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                        return Ok(Some(msg));
                    }
                    Ok(WsMessage::Binary(bytes)) => {
                        let msg = serde_json::from_slice(&bytes)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                        return Ok(Some(msg));
                    }
                    Ok(WsMessage::Ping(data)) => {
                        let _ = ws.send(WsMessage::Pong(data));
                    }
                    Ok(WsMessage::Pong(_)) | Ok(WsMessage::Frame(_)) => {}
                    Ok(WsMessage::Close(_)) => {
                        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed"));
                    }
                    Err(tungstenite::Error::Io(ref e))
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                        ) =>
                    {
                        return Ok(None);
                    }
                    Err(err) => return Err(ws_err_to_io(err)),
                }
            },
        }
    }

    fn try_recv_now(&mut self) -> Option<ServerMessage> {
        match self {
            Self::Tcp { receive, .. } => receive.try_recv().ok(),
            Self::Ws(_) => None,
        }
    }

    fn shutdown(&mut self) {
        match self {
            Self::Tcp { writer, .. } => {
                let _ = writer.shutdown(Shutdown::Both);
            }
            Self::Ws(ws) => {
                let _ = ws.close(None);
            }
        }
    }

    fn send_keepalive(&mut self) -> io::Result<()> {
        match self {
            Self::Tcp { .. } => Ok(()),
            Self::Ws(ws) => ws
                .send(WsMessage::Ping(Vec::new().into()))
                .map_err(ws_err_to_io),
        }
    }
}

fn set_ws_timeouts(
    ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>,
    read_timeout: Option<Duration>,
) {
    match ws.get_mut() {
        MaybeTlsStream::Plain(stream) => {
            let _ = stream.set_read_timeout(read_timeout);
            let _ = stream.set_write_timeout(Some(Duration::from_secs(6)));
        }
        MaybeTlsStream::Rustls(tls) => {
            let _ = tls.get_mut().set_read_timeout(read_timeout);
            let _ = tls
                .get_mut()
                .set_write_timeout(Some(Duration::from_secs(6)));
        }
        _ => {}
    }
}

fn ws_err_to_io(err: tungstenite::Error) -> io::Error {
    match err {
        tungstenite::Error::Io(e) => e,
        other => io::Error::other(other.to_string()),
    }
}

pub fn connect_to_server(
    addr: String,
    auth: ServerAuth,
    shared: Shared,
    voice_rx: mpsc::Receiver<VoiceCommand>,
    events_tx: mpsc::Sender<ServerEvent>,
) {
    let targets = resolve_bridge_targets(&addr);
    let mut conn = None;
    let mut last_err = format!("Could not connect to {addr}.");
    let timeout = if targets.len() > 1 {
        Duration::from_secs(2)
    } else {
        Duration::from_secs(6)
    };
    for target in &targets {
        match BridgeConn::connect(target, timeout) {
            Ok(connected) => {
                conn = Some(connected);
                break;
            }
            Err(err) => {
                last_err = err;
            }
        }
    }
    let Some(mut conn) = conn else {
        let _ = events_tx.send(ServerEvent::Disconnected(last_err));
        return;
    };

    let hello = match auth {
        ServerAuth::Player(player) => ClientMessage::AuthPlayer {
            version: VERSION,
            player,
        },
        ServerAuth::Link(code) => ClientMessage::Link {
            version: VERSION,
            code,
        },
        ServerAuth::Token(token) => ClientMessage::Auth {
            version: VERSION,
            token,
        },
    };
    if conn.send(&hello).is_err() {
        let _ = events_tx.send(ServerEvent::Disconnected(
            "Failed to send handshake to server.".into(),
        ));
        return;
    }
    let reply = match conn.recv_handshake() {
        Ok(reply) => reply,
        Err(_) => {
            let _ = events_tx.send(ServerEvent::Disconnected(
                "Server closed the connection during handshake.".into(),
            ));
            return;
        }
    };
    match reply {
        ServerMessage::Linked { token, player } => {
            let _ = events_tx.send(ServerEvent::Linked { token, player });
        }
        ServerMessage::Welcome => {
            let _ = events_tx.send(ServerEvent::Connected);
        }
        ServerMessage::AuthError { message } => {
            let _ = events_tx.send(ServerEvent::Disconnected(message));
            return;
        }
        _ => {
            let _ = events_tx.send(ServerEvent::Disconnected(
                "Unexpected handshake reply from server.".into(),
            ));
            return;
        }
    }

    conn.enter_loop_mode();
    shared.lock().unwrap().connected += 1;
    let outcome = serve_server(&mut conn, &shared, &voice_rx);
    conn.shutdown();
    {
        let mut s = shared.lock().unwrap();
        s.connected = s.connected.saturating_sub(1);
    }
    let reason = match outcome {
        Ok(()) => "Disconnected from server.".into(),
        Err(err) => format!("Server connection lost: {err}"),
    };
    let _ = events_tx.send(ServerEvent::Disconnected(reason));
}

fn serve_server(
    conn: &mut BridgeConn,
    shared: &Shared,
    voice_rx: &mpsc::Receiver<VoiceCommand>,
) -> io::Result<()> {
    let (results, jobs) = mpsc::channel();
    let mut generation = None;
    let mut job_epoch = 0u64;
    let mut pending = None;
    let mut transcribing = false;
    let mut recording: Option<(Recording, Instant)> = None;
    let mut speaking = None;
    let mut ptt_was_down = false;
    let mut last_keepalive = Instant::now();

    loop {
        let state = shared.lock().unwrap().clone();
        if generation != Some(state.generation) {
            generation = Some(state.generation);
            recording = None;
            pending = None;
            transcribing = false;
            job_epoch = job_epoch.wrapping_add(1);
            conn.send(&ClientMessage::SetName {
                name: state.settings.companion_name.clone(),
            })?;
            let (skin_value, skin_signature) = match &state.settings.companion_skin_value {
                Some(v) => (
                    Some(v.clone()),
                    state.settings.companion_skin_signature.clone(),
                ),
                None => (
                    Some(player2_npc_protocol::DEFAULT_SKIN_VALUE.to_string()),
                    Some(player2_npc_protocol::DEFAULT_SKIN_SIGNATURE.to_string()),
                ),
            };
            conn.send(&ClientMessage::SetSkin {
                value: skin_value,
                signature: skin_signature,
            })?;
            conn.send(&ClientMessage::SetHugArms {
                enabled: state.settings.hug_arms,
            })?;
            conn.send(&ClientMessage::Ready { ready: state.ready })?;
        }

        if state.settings.voice && state.ready {
            let down = is_ptt_key_pressed(&state.settings.key);
            if down && !ptt_was_down && !transcribing && recording.is_none() {
                match Recording::start(state.settings.microphone.as_deref()) {
                    Ok(input) => {
                        recording = Some((input, Instant::now()));
                        shared.lock().unwrap().activity = "Listening…".into();
                    }
                    Err(text) => shared.lock().unwrap().activity = text,
                }
            } else if !down
                && ptt_was_down
                && let Some((input, _)) = recording.take()
            {
                finish_voice_recording(input, &shared, &results, job_epoch, &mut transcribing);
            }
            ptt_was_down = down;
        } else {
            ptt_was_down = false;
        }

        while let Ok(cmd) = voice_rx.try_recv() {
            match cmd {
                VoiceCommand::Disconnect => return Ok(()),
                VoiceCommand::Cancel => {
                    recording = None;
                    shared.lock().unwrap().activity = "Voice cancelled.".into();
                }
                VoiceCommand::Start if state.ready && !transcribing && recording.is_none() => {
                    match Recording::start(state.settings.microphone.as_deref()) {
                        Ok(input) => {
                            recording = Some((input, Instant::now()));
                            shared.lock().unwrap().activity = "Listening…".into();
                        }
                        Err(text) => shared.lock().unwrap().activity = text,
                    }
                }
                VoiceCommand::Start => {
                    if !state.ready {
                        shared.lock().unwrap().activity =
                            "Set up and test your AI provider before talking.".into();
                    }
                }
                VoiceCommand::Stop => {
                    if let Some((input, _)) = recording.take() {
                        finish_voice_recording(
                            input,
                            &shared,
                            &results,
                            job_epoch,
                            &mut transcribing,
                        );
                    }
                }
            }
        }

        if last_keepalive.elapsed() >= Duration::from_secs(30) {
            conn.send_keepalive()?;
            last_keepalive = Instant::now();
        }

        match conn.poll_next() {
            Ok(Some(event)) => {
                let mut events = vec![event];
                while let Some(more) = conn.try_recv_now() {
                    events.push(more);
                }
                for msg in events {
                    match msg {
                        ServerMessage::Prompt(prompt) => {
                            let request = prompt.request;
                            if !state.ready || pending.is_some() {
                                conn.send(&ClientMessage::Failed { request })?;
                                continue;
                            }
                            let results = results.clone();
                            pending = Some(request);
                            let epoch = job_epoch;
                            let settings = state.settings.clone();
                            thread::spawn(move || {
                                let result = Provider::new()
                                    .and_then(|provider| provider.decide(&settings, &prompt));
                                let _ = results.send((epoch, Job::Game { request, result }));
                            });
                        }
                        ServerMessage::Outcome { text } => {
                            shared.lock().unwrap().activity = text.clone();
                            if state.settings.speak
                                && player2_npc_protocol::valid_text(
                                    &text,
                                    player2_npc_protocol::MAX_REPLY,
                                )
                                && speaking
                                    .as_ref()
                                    .is_none_or(thread::JoinHandle::is_finished)
                            {
                                let shared = shared.clone();
                                speaking = Some(thread::spawn(move || {
                                    if let Err(error) = Provider::new()
                                        .and_then(|provider| provider.speak(&text))
                                        .and_then(audio::play)
                                    {
                                        shared.lock().unwrap().activity = error;
                                    }
                                }));
                            }
                        }
                        ServerMessage::Welcome
                        | ServerMessage::Linked { .. }
                        | ServerMessage::AuthError { .. } => {}
                    }
                }
            }
            Ok(None) => {}
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(err) => return Err(err),
        }

        if recording
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= Duration::from_secs(20))
        {
            recording = None;
            shared.lock().unwrap().activity = "Recording stopped after 20 seconds.".into();
        }

        while let Ok((epoch, job)) = jobs.try_recv() {
            if epoch != job_epoch {
                continue;
            }
            let (reply, error) = match job {
                Job::Game { request, result } if pending == Some(request) => {
                    pending = None;
                    match result {
                        Ok(intent) => (Some(ClientMessage::Resolve { request, intent }), None),
                        Err(error) => (Some(ClientMessage::Failed { request }), Some(error)),
                    }
                }
                Job::Voice { result } => {
                    transcribing = false;
                    match result {
                        Ok(text) => {
                            shared.lock().unwrap().activity = format!("Heard: {text}");
                            (Some(ClientMessage::Transcript { text }), None)
                        }
                        Err(error) => (None, Some(error)),
                    }
                }
                _ => continue,
            };
            if let Some(text) = error {
                shared.lock().unwrap().activity = text;
            }
            if let Some(reply) = reply {
                conn.send(&reply)?;
            }
        }
    }
}

fn finish_voice_recording(
    input: Recording,
    shared: &Shared,
    results: &mpsc::Sender<(u64, Job)>,
    epoch: u64,
    transcribing: &mut bool,
) {
    match input.finish() {
        Ok((audio, _)) => {
            *transcribing = true;
            shared.lock().unwrap().activity = "Transcribing…".into();
            let results = results.clone();
            thread::spawn(move || {
                let result = Provider::new().and_then(|provider| provider.transcribe(audio));
                let _ = results.send((epoch, Job::Voice { result }));
            });
        }
        Err(text) => {
            shared.lock().unwrap().activity = text;
        }
    }
}

#[cfg(target_os = "windows")]
fn is_ptt_key_pressed(key: &str) -> bool {
    unsafe extern "system" {
        fn GetAsyncKeyState(vkey: i32) -> i16;
    }
    let Some(ch) = key
        .strip_prefix("key.keyboard.")
        .and_then(|s| s.bytes().next())
    else {
        return false;
    };
    let vk = match ch {
        b'a'..=b'z' => i32::from(ch.to_ascii_uppercase()),
        b'0'..=b'9' => i32::from(ch),
        _ => return false,
    };
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

#[cfg(target_os = "linux")]
fn is_ptt_key_pressed(key: &str) -> bool {
    use std::ffi::{c_char, c_int, c_ulong, c_void};
    use std::sync::OnceLock;

    struct X11 {
        display: *mut c_void,
        keysym_to_keycode: unsafe extern "C" fn(*mut c_void, c_ulong) -> u8,
        query_keymap: unsafe extern "C" fn(*mut c_void, *mut [u8; 32]) -> c_int,
    }
    unsafe impl Send for X11 {}
    unsafe impl Sync for X11 {}

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    static X11_HANDLE: OnceLock<Option<X11>> = OnceLock::new();
    let Some(x11) = X11_HANDLE
        .get_or_init(|| unsafe {
            let lib = dlopen(c"libX11.so.6".as_ptr(), 2 /* RTLD_NOW */);
            if lib.is_null() {
                return None;
            }
            let open_ptr = dlsym(lib, c"XOpenDisplay".as_ptr());
            let keycode_ptr = dlsym(lib, c"XKeysymToKeycode".as_ptr());
            let query_ptr = dlsym(lib, c"XQueryKeymap".as_ptr());
            if open_ptr.is_null() || keycode_ptr.is_null() || query_ptr.is_null() {
                return None;
            }
            let open_display: unsafe extern "C" fn(*const c_char) -> *mut c_void =
                std::mem::transmute(open_ptr);
            let display = open_display(std::ptr::null());
            if display.is_null() {
                return None;
            }
            Some(X11 {
                display,
                keysym_to_keycode: std::mem::transmute(keycode_ptr),
                query_keymap: std::mem::transmute(query_ptr),
            })
        })
        .as_ref()
    else {
        return false;
    };

    let Some(ch) = key
        .strip_prefix("key.keyboard.")
        .and_then(|s| s.bytes().next())
    else {
        return false;
    };
    let keysym: c_ulong = match ch {
        b'a'..=b'z' | b'0'..=b'9' => c_ulong::from(ch),
        _ => return false,
    };
    unsafe {
        let keycode = (x11.keysym_to_keycode)(x11.display, keysym);
        if keycode == 0 {
            return false;
        }
        let mut keys = [0u8; 32];
        (x11.query_keymap)(x11.display, &mut keys);
        let byte = usize::from(keycode / 8);
        let bit = keycode % 8;
        byte < keys.len() && (keys[byte] & (1 << bit)) != 0
    }
}

#[cfg(all(not(target_os = "windows"), not(target_os = "linux")))]
fn is_ptt_key_pressed(_: &str) -> bool {
    false
}
