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

pub fn connect_to_server(
    addr: String,
    auth: ServerAuth,
    shared: Shared,
    voice_rx: mpsc::Receiver<VoiceCommand>,
    events_tx: mpsc::Sender<ServerEvent>,
) {
    let normalized = normalize_server_addr(&addr);
    let Ok(mut addrs) = normalized.to_socket_addrs() else {
        let _ = events_tx.send(ServerEvent::Disconnected(format!(
            "Could not resolve server address: {normalized}"
        )));
        return;
    };
    let Some(sock_addr) = addrs.next() else {
        let _ = events_tx.send(ServerEvent::Disconnected(format!(
            "Could not resolve server address: {normalized}"
        )));
        return;
    };
    let mut writer = match TcpStream::connect_timeout(&sock_addr, Duration::from_secs(6)) {
        Ok(stream) => stream,
        Err(_) => {
            let _ = events_tx.send(ServerEvent::Disconnected(format!(
                "Could not connect to {normalized}. Make sure the server is running and port {DEFAULT_SERVER_BRIDGE_PORT} is open."
            )));
            return;
        }
    };
    let _ = writer.set_read_timeout(Some(Duration::from_secs(6)));
    let _ = writer.set_write_timeout(Some(Duration::from_secs(6)));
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
    if write_frame(&mut writer, &hello).is_err() {
        let _ = events_tx.send(ServerEvent::Disconnected(
            "Failed to send handshake to server.".into(),
        ));
        return;
    }
    let reply = match read_frame::<_, ServerMessage>(&mut writer) {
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

    let _ = writer.set_read_timeout(None);
    shared.lock().unwrap().connected += 1;
    let outcome = serve_server(&mut writer, &shared, &voice_rx);
    let _ = writer.shutdown(Shutdown::Both);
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
    writer: &mut TcpStream,
    shared: &Shared,
    voice_rx: &mpsc::Receiver<VoiceCommand>,
) -> io::Result<()> {
    let mut reader = writer.try_clone()?;
    let (incoming, receive) = mpsc::sync_channel(12);
    thread::spawn(move || {
        while let Ok(message) = read_frame::<_, ServerMessage>(&mut reader) {
            if incoming.send(message).is_err() {
                break;
            }
        }
    });
    let (results, jobs) = mpsc::channel();
    let mut generation = None;
    let mut job_epoch = 0u64;
    let mut pending = None;
    let mut transcribing = false;
    let mut recording: Option<(Recording, Instant)> = None;
    let mut speaking = None;
    let mut ptt_was_down = false;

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
                &ClientMessage::SetName {
                    name: state.settings.companion_name.clone(),
                },
            )?;
            write_frame(writer, &ClientMessage::Ready { ready: state.ready })?;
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

        match receive.recv_timeout(Duration::from_millis(20)) {
            Ok(event) => {
                let mut events = vec![event];
                while let Ok(more) = receive.try_recv() {
                    events.push(more);
                }
                for msg in events {
                    match msg {
                        ServerMessage::Prompt(prompt) => {
                            let request = prompt.request;
                            if !state.ready || pending.is_some() {
                                write_frame(writer, &ClientMessage::Failed { request })?;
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
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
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
                write_frame(writer, &reply)?;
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
