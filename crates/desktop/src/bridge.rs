use crate::audio::{self, Recording};
use crate::provider::{Provider, Settings};
use player2_npc_protocol::{
    ClientMessage, Endpoint, ServerMessage, ToDesktop, ToGame, VERSION, read_frame, write_frame,
};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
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
        let config =
            PathBuf::from(std::env::var_os("HOME")?).join(".local/share/horizon-free/config");
        config.is_dir().then(|| config.join("horizon-companion"))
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
                    message: ServerMessage::Welcome,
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
