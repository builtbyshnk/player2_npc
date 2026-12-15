use crate::protocol::{self, ClientMessage, Endpoint, ServerMessage, ToDesktop, ToGame};
use mod_api::{ClientHost, InputKeyEvent, KeyAction, Text};
use std::fs;
use std::io;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::Duration;

pub static CLIENT: LazyLock<Mutex<Client>> = LazyLock::new(|| Mutex::new(Client::default()));

#[derive(Default)]
pub struct Client {
    worker: Option<Link>,
    ready: bool,
    key: Option<String>,
    name: Option<String>,
    held: bool,
    in_world: bool,
    supported_peer: bool,
    world_epoch: u64,
}

struct Link {
    send: mpsc::SyncSender<ToDesktop>,
    receive: mpsc::Receiver<Option<ToGame>>,
}

impl Client {
    pub fn desktop(&mut self, message: ServerMessage) {
        if matches!(message, ServerMessage::Welcome) {
            self.supported_peer = true;
        } else if self.in_world && self.supported_peer {
            self.send(ToDesktop::Game {
                world: self.world_epoch,
                message,
            });
        }
    }

    pub fn leave(&mut self) {
        self.world_epoch = self.world_epoch.wrapping_add(1);
        self.send(ToDesktop::WorldLeft {
            world: self.world_epoch,
        });
        self.held = false;
        self.in_world = false;
        self.supported_peer = false;
    }

    pub fn tick(&mut self, host: &mut dyn ClientHost) -> Vec<ClientMessage> {
        let world = host.local_player().is_some();
        if world && self.worker.is_none() {
            self.worker = Some(start());
        }
        let messages: Vec<_> = self
            .worker
            .as_ref()
            .map(|worker| worker.receive.try_iter().collect())
            .unwrap_or_default();
        let mut outgoing = Vec::new();
        for message in messages {
            match message {
                Some(ToGame::Settings {
                    ready,
                    push_to_talk,
                    companion_name,
                }) => {
                    if self.held {
                        self.send(ToDesktop::VoiceCancel {
                            world: self.world_epoch,
                        });
                        self.held = false;
                    }
                    self.ready = ready;
                    self.key = push_to_talk;
                    self.name = protocol::valid_text(&companion_name, 32).then_some(companion_name);
                    if world {
                        outgoing.push(ClientMessage::Ready { ready });
                        if let Some(name) = &self.name {
                            outgoing.push(ClientMessage::SetName { name: name.clone() });
                        }
                    }
                }
                Some(ToGame::Game {
                    world: reply_world,
                    message,
                }) if world
                    && self.in_world
                    && self.supported_peer
                    && reply_world == self.world_epoch =>
                {
                    outgoing.push(message)
                }
                Some(ToGame::Status { text }) if world => {
                    let _ = host.chat_line(Text::literal(text));
                }
                None => {
                    self.ready = false;
                    self.key = None;
                    self.held = false;
                    if world {
                        outgoing.push(ClientMessage::Ready { ready: false });
                    }
                }
                _ => {}
            }
        }
        if world && !self.in_world {
            outgoing.push(ClientMessage::Ready { ready: self.ready });
            if let Some(name) = &self.name {
                outgoing.push(ClientMessage::SetName { name: name.clone() });
            }
        }
        if !world && self.in_world {
            self.leave();
        }
        self.in_world = world;
        if self.held && !self.can_record(host) {
            self.send(ToDesktop::VoiceCancel {
                world: self.world_epoch,
            });
            self.held = false;
        }
        outgoing
    }

    pub fn key(&mut self, host: &dyn ClientHost, event: &InputKeyEvent<'_>) {
        if self.key.as_deref() != Some(event.key) {
            return;
        }
        let can_record = self.can_record(host);
        match event.action {
            KeyAction::Press if can_record && !self.held => {
                self.send(ToDesktop::VoiceStart {
                    world: self.world_epoch,
                });
                self.held = true;
            }
            KeyAction::Release if self.held => {
                self.send(if can_record {
                    ToDesktop::VoiceStop {
                        world: self.world_epoch,
                    }
                } else {
                    ToDesktop::VoiceCancel {
                        world: self.world_epoch,
                    }
                });
                self.held = false;
            }
            _ => {}
        }
    }

    fn can_record(&self, host: &dyn ClientHost) -> bool {
        self.in_world
            && self.ready
            && self.supported_peer
            && host.window_focused()
            && host.observed_screen_id().is_none()
    }

    fn send(&self, message: ToDesktop) {
        debug_assert!(
            message
                .world()
                .is_none_or(|world| world == self.world_epoch)
        );
        if let Some(worker) = &self.worker {
            let _ = worker.send.try_send(message);
        }
    }
}

fn start() -> Link {
    let (send, outgoing) = mpsc::sync_channel(16);
    let (incoming, receive) = mpsc::sync_channel(16);
    std::thread::spawn(move || {
        loop {
            if let Ok(mut stream) = connect() {
                if let Ok(mut reader) = stream.try_clone() {
                    let (done_send, done) = mpsc::sync_channel(1);
                    let reader_messages = incoming.clone();
                    let read = std::thread::spawn(move || {
                        while let Ok(message) = protocol::read_frame::<_, ToGame>(&mut reader) {
                            if reader_messages.send(Some(message)).is_err() {
                                break;
                            }
                        }
                        let _ = done_send.send(());
                    });
                    loop {
                        if done.try_recv().is_ok() {
                            break;
                        }
                        match outgoing.recv_timeout(Duration::from_millis(100)) {
                            Ok(message) => {
                                if protocol::write_frame(&mut stream, &message).is_err() {
                                    break;
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    let _ = stream.shutdown(Shutdown::Both);
                    let _ = read.join();
                    if incoming.send(None).is_err() {
                        return;
                    }
                }
            }
            match outgoing.recv_timeout(Duration::from_secs(1)) {
                Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            while outgoing.try_recv().is_ok() {}
        }
    });
    Link { send, receive }
}

fn connect() -> io::Result<TcpStream> {
    let file = protocol::data_dir()?.join("endpoint.json");
    if fs::metadata(&file)?.len() > 4096 {
        return Err(io::Error::other("invalid endpoint file"));
    }
    let endpoint: Endpoint = serde_json::from_slice(&fs::read(file)?).map_err(io::Error::other)?;
    if endpoint.version != protocol::VERSION || endpoint.token.len() != 64 {
        return Err(io::Error::other("incompatible app protocol"));
    }
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, endpoint.port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    protocol::write_frame(
        &mut stream,
        &ToDesktop::Auth {
            version: protocol::VERSION,
            token: endpoint.token,
        },
    )?;
    Ok(stream)
}
