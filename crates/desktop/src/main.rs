#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod audio;
mod bridge;
mod horizon;
mod provider;

use bridge::{ServerAuth, ServerEvent, Shared, State, VoiceCommand, connect_to_server};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{prelude::*, *};
use horizon::{
    DetectedLauncher, HORIZON_BUILD, HorizonInstance, MOD_URL, default_launcher_path,
    detect_launchers, install_mod_to_instance, open_url, scan_instances,
};
use player2_npc_protocol::{Prompt, data_dir};
use provider::{
    Backend, GROQ_PRESETS, OLLAMA_PRESETS, Provider, Settings, credential, groq_key_present,
};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const GROQ_KEYS_URL: &str = "https://console.groq.com/keys";
const OLLAMA_DOWNLOAD_URL: &str = "https://ollama.com/download";

fn main() {
    let directory = data_dir();
    let settings = directory.as_ref().ok().and_then(|directory| {
        serde_json::from_slice::<Settings>(&std::fs::read(directory.join("settings.json")).ok()?)
            .ok()
    });
    let has_saved_settings = settings.is_some();
    let shared = Arc::new(Mutex::new(State {
        settings: settings.unwrap_or_default(),
        ..State::default()
    }));
    let bridge_status = directory
        .as_ref()
        .map_err(std::io::Error::to_string)
        .and_then(|directory| {
            bridge::start(directory, shared.clone()).map_err(|error| error.to_string())
        });
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.text_system()
                .add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!(
                    "../assets/Lexend.ttf"
                ))])
                .expect("load Lexend font");
            cx.activate(true);
            let active_voice_tx: Arc<Mutex<Option<mpsc::Sender<VoiceCommand>>>> =
                Arc::new(Mutex::new(None));
            let panel_voice_tx = active_voice_tx.clone();
            let bounds = Bounds::centered(None, size(px(1180.), px(780.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Player 2 NPC".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        let mut panel = Panel::new(
                            window,
                            cx,
                            shared,
                            directory.ok(),
                            bridge_status,
                            panel_voice_tx,
                        );
                        if has_saved_settings && panel.bridge_ok {
                            panel.test_provider(cx);
                        }
                        panel
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.on_window_closed(move |cx, _| {
                if cx.windows().is_empty() {
                    if let Some(tx) = active_voice_tx.lock().unwrap().take() {
                        let _ = tx.send(VoiceCommand::Disconnect);
                    }
                    std::thread::sleep(Duration::from_millis(80));
                    cx.quit();
                }
            })
            .detach();
        });
}

enum ResultEvent {
    Provider(u64, Result<(), String>),
    Status(String),
    Instances(Result<Vec<HorizonInstance>, String>),
    OllamaModels(Result<Vec<String>, String>),
    OllamaPull(String, Result<(), String>),
    ModInstalled(Result<PathBuf, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    QuickSetup,
    Companion,
    Provider,
    Voice,
    Horizon,
}

struct Panel {
    page: Page,
    shared: Shared,
    directory: Option<PathBuf>,
    bridge_ok: bool,
    settings: Settings,
    companion_name: Entity<InputState>,
    groq_key: Entity<InputState>,
    groq_saved: bool,
    model: Entity<InputState>,
    keybind: Entity<InputState>,
    server_addr: Entity<InputState>,
    link_code: Entity<InputState>,
    launcher: Entity<InputState>,
    launchers: Vec<DetectedLauncher>,
    ollama_models: Vec<String>,
    ollama_running: Option<bool>,
    pulling_model: bool,
    talking: bool,
    server_connecting: bool,
    voice_tx: Option<mpsc::Sender<VoiceCommand>>,
    active_voice_tx: Arc<Mutex<Option<mpsc::Sender<VoiceCommand>>>>,
    server_events: mpsc::Receiver<ServerEvent>,
    server_sender: mpsc::Sender<ServerEvent>,
    microphones: Vec<String>,
    instances: Vec<HorizonInstance>,
    instance: Option<String>,
    status: String,
    previous_activity: String,
    results: mpsc::Receiver<ResultEvent>,
    sender: mpsc::Sender<ResultEvent>,
}

impl Panel {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        shared: Shared,
        directory: Option<PathBuf>,
        bridge: Result<(), String>,
        active_voice_tx: Arc<Mutex<Option<mpsc::Sender<VoiceCommand>>>>,
    ) -> Self {
        let settings = shared.lock().unwrap().settings.clone();
        let model = if settings.backend == Backend::Groq {
            &settings.groq_model
        } else {
            &settings.ollama_model
        };
        let (sender, results) = mpsc::channel();
        let (server_sender, server_events) = mpsc::channel();
        let title = bridge
            .as_ref()
            .err()
            .map(|error| format!("Local mod connection unavailable. {error}"))
            .unwrap_or_else(|| "Choose a provider and test the connection.".into());
        let launchers = detect_launchers();
        let initial_launcher = launchers
            .first()
            .map(|item| item.path.clone())
            .unwrap_or_else(default_launcher_path);
        let groq_saved = groq_key_present();
        let mut panel = Self {
            page: Page::QuickSetup,
            shared,
            directory,
            bridge_ok: bridge.is_ok(),
            companion_name: cx.new(|cx| {
                InputState::new(window, cx).default_value(settings.companion_name.clone())
            }),
            groq_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(if groq_saved {
                        "Groq key saved (paste to replace)"
                    } else {
                        "Paste a Groq API key (gsk_...)"
                    })
                    .masked(true)
            }),
            groq_saved,
            model: cx.new(|cx| InputState::new(window, cx).default_value(model.clone())),
            keybind: cx.new(|cx| {
                InputState::new(window, cx).default_value(
                    settings
                        .key
                        .strip_prefix("key.keyboard.")
                        .unwrap_or("v")
                        .to_ascii_uppercase(),
                )
            }),
            server_addr: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Server address (e.g. play.example.com or 127.0.0.1)")
                    .default_value(settings.server_addr.clone())
            }),
            link_code: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Your Minecraft username (e.g. mimikyu)")
                    .default_value(settings.player_name.clone().unwrap_or_default())
            }),
            launcher: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(initial_launcher.to_string_lossy().into_owned())
            }),
            launchers,
            ollama_models: Vec::new(),
            ollama_running: None,
            pulling_model: false,
            talking: false,
            server_connecting: false,
            voice_tx: None,
            active_voice_tx,
            server_events,
            server_sender,
            microphones: audio::microphones(),
            instances: Vec::new(),
            instance: None,
            settings,
            status: title,
            previous_activity: String::new(),
            results,
            sender,
        };
        panel.refresh_ollama(cx);
        if !panel.launchers.is_empty() {
            panel.find_instances(cx);
        }
        if !panel.settings.server_addr.trim().is_empty() && panel.settings.server_token.is_some() {
            panel.connect_server(cx);
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if this.update(cx, |this, cx| this.update_status(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        panel
    }

    fn update_status(&mut self, cx: &mut Context<Self>) {
        while let Ok(event) = self.results.try_recv() {
            match event {
                ResultEvent::Provider(generation, result) => {
                    let mut live = self.shared.lock().unwrap();
                    if live.generation == generation {
                        live.ready = result.is_ok();
                        live.generation += 1;
                        self.status = result
                            .err()
                            .unwrap_or_else(|| "Provider ready. Join your Horizon server.".into());
                    }
                }
                ResultEvent::Status(status) => self.status = status,
                ResultEvent::Instances(Ok(instances)) => {
                    if self
                        .instance
                        .as_ref()
                        .is_none_or(|selected| !instances.iter().any(|item| &item.id == selected))
                    {
                        self.instance = instances.first().map(|item| item.id.clone());
                    }
                    self.instances = instances;
                    self.status = if self.instances.is_empty() {
                        format!(
                            "Select or install {HORIZON_BUILD} in Horizon Launcher, then click Scan."
                        )
                    } else if self.instances.iter().any(|item| item.mod_installed) {
                        "Compatible Horizon instance found with Player 2 NPC mod installed.".into()
                    } else {
                        "Compatible Horizon instance found. Click Install Mod to add Player 2 NPC."
                            .into()
                    };
                }
                ResultEvent::Instances(Err(error)) => self.status = error,
                ResultEvent::OllamaModels(Ok(models)) => {
                    self.ollama_running = Some(true);
                    self.ollama_models = models;
                }
                ResultEvent::OllamaModels(Err(_)) => {
                    self.ollama_running = Some(false);
                    self.ollama_models.clear();
                }
                ResultEvent::OllamaPull(model, result) => {
                    self.pulling_model = false;
                    match result {
                        Ok(()) => {
                            if !self.ollama_models.iter().any(|m| m == &model) {
                                self.ollama_models.push(model.clone());
                            }
                            self.ollama_running = Some(true);
                            self.status =
                                format!("Downloaded {model} in Ollama. Testing connection…");
                            self.save_test_without_window(cx);
                        }
                        Err(error) => self.status = error,
                    }
                }
                ResultEvent::ModInstalled(Ok(path)) => {
                    self.status = format!(
                        "Installed mod to {}. Open Horizon Launcher, enable it in Mods, and launch!",
                        path.display()
                    );
                    self.find_instances(cx);
                }
                ResultEvent::ModInstalled(Err(error)) => self.status = error,
            }
        }
        while let Ok(event) = self.server_events.try_recv() {
            match event {
                ServerEvent::Linked { token, player } => {
                    self.server_connecting = false;
                    self.settings.server_token = Some(token);
                    self.settings.player_name = Some(player.clone());
                    self.save_settings_to_disk();
                    self.status =
                        format!("Linked as {player}! Keep this app open and talk anytime.");
                }
                ServerEvent::Connected => {
                    self.server_connecting = false;
                    self.status = "Connected to server! Ready to talk.".into();
                }
                ServerEvent::Disconnected(reason) => {
                    self.server_connecting = false;
                    self.talking = false;
                    self.voice_tx = None;
                    *self.active_voice_tx.lock().unwrap() = None;
                    self.status = reason;
                }
            }
        }
        let activity = self.shared.lock().unwrap().activity.clone();
        if activity != self.previous_activity && !activity.is_empty() {
            self.status = activity.clone();
        }
        self.previous_activity = activity;
        cx.notify();
    }

    fn select_provider(&mut self, backend: Backend, window: &mut Window, cx: &mut Context<Self>) {
        if backend == self.settings.backend {
            return;
        }
        self.settings.backend = backend;
        let model = if backend == Backend::Groq {
            &self.settings.groq_model
        } else {
            &self.settings.ollama_model
        };
        self.model
            .update(cx, |input, cx| input.set_value(model.clone(), window, cx));
        self.status = "Save and test this provider to enable it in-game.".into();
        cx.notify();
    }

    fn save_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.groq_key.read(cx).value();
        if !key.trim().is_empty() {
            if credential()
                .and_then(|entry| entry.set_password(key.trim()))
                .is_err()
            {
                self.status = "The OS credential store could not save the Groq key.".into();
                cx.notify();
                return;
            }
            self.groq_saved = true;
            self.groq_key
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.save_test_without_window(cx);
    }

    fn save_test_without_window(&mut self, cx: &mut Context<Self>) {
        let name = self.companion_name.read(cx).value().trim().to_string();
        if !player2_npc_protocol::valid_text(&name, 32) {
            self.status = "Enter a companion name of up to 32 bytes.".into();
            cx.notify();
            return;
        }
        self.settings.companion_name = name;
        let key = self.keybind.read(cx).value();
        let key = key.trim();
        if key.len() != 1 || !key.as_bytes()[0].is_ascii_alphanumeric() {
            self.status = "Enter one letter or digit for push-to-talk.".into();
            cx.notify();
            return;
        }
        let model = self.model.read(cx).value().trim().to_string();
        if model.is_empty() || model.len() > 128 {
            self.status = "Enter a model name.".into();
            cx.notify();
            return;
        }
        self.settings.key = format!("key.keyboard.{}", key.to_ascii_lowercase());
        match self.settings.backend {
            Backend::Groq => self.settings.groq_model = model,
            Backend::Ollama => self.settings.ollama_model = model,
        }
        if let Some(directory) = &self.directory {
            let result = serde_json::to_vec_pretty(&self.settings)
                .map_err(std::io::Error::other)
                .and_then(|bytes| std::fs::write(directory.join("settings.json"), bytes));
            if result.is_err() {
                self.status = "Could not save your settings.".into();
                cx.notify();
                return;
            }
        }
        self.test_provider(cx);
    }

    fn save_companion(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let name = self.companion_name.read(cx).value().trim().to_string();
        if !player2_npc_protocol::valid_text(&name, 32) {
            self.status = "Enter a companion name of up to 32 bytes.".into();
        } else if let Some(directory) = &self.directory {
            // Preserve other saved settings when editing only the companion.
            let path = directory.join("settings.json");
            let mut saved = std::fs::read(&path)
                .ok()
                .and_then(|data| serde_json::from_slice::<Settings>(&data).ok())
                .unwrap_or_default();
            saved.companion_name = name.clone();
            saved.companion_skin = self.settings.companion_skin.clone();
            if serde_json::to_vec_pretty(&saved)
                .map_err(std::io::Error::other)
                .and_then(|data| std::fs::write(path, data))
                .is_ok()
            {
                self.settings.companion_name = name;
                let mut live = self.shared.lock().unwrap();
                live.settings.companion_name = self.settings.companion_name.clone();
                live.settings.companion_skin = self.settings.companion_skin.clone();
                live.generation = live.generation.wrapping_add(1);
                self.status = "Companion saved and updated live.".into();
            } else {
                self.status = "Could not save your companion preview.".into();
            }
        } else {
            self.status = "Settings directory unavailable.".into();
        }
        cx.notify();
    }

    fn test_provider(&mut self, cx: &mut Context<Self>) {
        let generation = {
            let mut live = self.shared.lock().unwrap();
            live.settings = self.settings.clone();
            live.ready = false;
            live.generation += 1;
            live.generation
        };
        let settings = self.settings.clone();
        let sender = self.sender.clone();
        self.status = "Testing provider…".into();
        std::thread::spawn(move || {
            let prompt = Prompt {
                request: 0,
                text: "Say hello in one sentence.".into(),
                aimed_mob: None,
                nearby_mobs: vec![],
            };
            let result = Provider::new()
                .and_then(|provider| provider.decide(&settings, &prompt))
                .map(|_| ());
            let _ = sender.send(ResultEvent::Provider(generation, result));
        });
        cx.notify();
    }

    fn refresh_ollama(&mut self, cx: &mut Context<Self>) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let result = Provider::new().and_then(|provider| provider.ollama_models());
            let _ = sender.send(ResultEvent::OllamaModels(result));
        });
        cx.notify();
    }

    fn pull_ollama_model(&mut self, cx: &mut Context<Self>) {
        if self.pulling_model {
            return;
        }
        let model = self.model.read(cx).value().trim().to_string();
        if model.is_empty() {
            self.status = "Enter an Ollama model name first.".into();
            cx.notify();
            return;
        }
        self.pulling_model = true;
        self.status = format!("Downloading {model} via Ollama (this may take a few minutes)…");
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let result = Provider::new().and_then(|provider| provider.pull_ollama_model(&model));
            let _ = sender.send(ResultEvent::OllamaPull(model, result));
        });
        cx.notify();
    }

    fn select_launcher(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.launcher.update(cx, |input, cx| {
            input.set_value(path.to_string_lossy().into_owned(), window, cx)
        });
        self.find_instances(cx);
    }

    fn find_instances(&mut self, cx: &mut Context<Self>) {
        self.launchers = detect_launchers();
        let launcher = PathBuf::from(self.launcher.read(cx).value().trim());
        let sender = self.sender.clone();
        self.status = "Scanning Horizon instances…".into();
        std::thread::spawn(move || {
            let _ = sender.send(ResultEvent::Instances(scan_instances(&launcher)));
        });
        cx.notify();
    }

    fn install_mod(&mut self, cx: &mut Context<Self>) {
        let Some(selected) = self
            .instance
            .as_ref()
            .and_then(|id| self.instances.iter().find(|item| &item.id == id))
            .cloned()
        else {
            self.status = "Scan and select a compatible Horizon instance first.".into();
            cx.notify();
            return;
        };
        let sender = self.sender.clone();
        self.status = format!("Installing Player 2 NPC mod into {}…", selected.name);
        std::thread::spawn(move || {
            let _ = sender.send(ResultEvent::ModInstalled(install_mod_to_instance(
                &selected,
            )));
        });
        cx.notify();
    }

    fn open_launcher(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(MOD_URL.to_owned()));
        let launcher = self.launcher.read(cx).value();
        self.status = if Command::new(launcher.trim()).spawn().is_ok() {
            "Opened Horizon Launcher. Join your server (no client mod needed) and run /companion link."
        } else {
            "Open Horizon Launcher, join your server (no client mod needed), and run /companion link."
        }
        .into();
        cx.notify();
    }

    fn save_settings_to_disk(&self) {
        if let Some(directory) = &self.directory {
            let _ = serde_json::to_vec_pretty(&self.settings)
                .map_err(std::io::Error::other)
                .and_then(|bytes| std::fs::write(directory.join("settings.json"), bytes));
        }
        let mut live = self.shared.lock().unwrap();
        live.settings = self.settings.clone();
        live.generation = live.generation.wrapping_add(1);
    }

    fn connect_server(&mut self, cx: &mut Context<Self>) {
        if self.server_connecting || self.voice_tx.is_some() {
            return;
        }
        let addr = self.server_addr.read(cx).value().trim().to_string();
        if addr.is_empty() {
            self.status = "Enter your Minecraft server address first.".into();
            cx.notify();
            return;
        }
        let username = self.link_code.read(cx).value().trim().to_string();
        let auth = if !username.is_empty() {
            ServerAuth::Player(username)
        } else if let Some(token) = &self.settings.server_token {
            ServerAuth::Token(token.clone())
        } else {
            self.status = "Enter your Minecraft username (e.g. mimikyu).".into();
            cx.notify();
            return;
        };

        self.settings.server_addr = addr.clone();
        self.save_settings_to_disk();
        self.server_connecting = true;
        self.status = format!("Connecting to {addr}…");
        let (voice_tx, voice_rx) = mpsc::channel();
        *self.active_voice_tx.lock().unwrap() = Some(voice_tx.clone());
        self.voice_tx = Some(voice_tx);
        let shared = self.shared.clone();
        let events_tx = self.server_sender.clone();
        std::thread::spawn(move || {
            connect_to_server(addr, auth, shared, voice_rx, events_tx);
        });
        cx.notify();
    }

    fn disconnect_server(&mut self, cx: &mut Context<Self>) {
        *self.active_voice_tx.lock().unwrap() = None;
        if let Some(tx) = self.voice_tx.take() {
            let _ = tx.send(VoiceCommand::Disconnect);
        }
        self.talking = false;
        self.server_connecting = false;
        self.status = "Disconnected from server.".into();
        cx.notify();
    }

    fn toggle_talk(&mut self, cx: &mut Context<Self>) {
        let Some(tx) = &self.voice_tx else {
            self.status = "Connect to your server first.".into();
            cx.notify();
            return;
        };
        if self.talking {
            self.talking = false;
            let _ = tx.send(VoiceCommand::Stop);
        } else {
            self.talking = true;
            let _ = tx.send(VoiceCommand::Start);
        }
        cx.notify();
    }

    fn render_provider_card(&self, cx: &mut Context<Self>) -> Div {
        let muted = rgb(0x9aacc0);
        let current_model = self.model.read(cx).value().to_string();
        let is_groq = self.settings.backend == Backend::Groq;
        let ollama_has_model = self.ollama_models.iter().any(|m| {
            m == current_model.trim() || m.starts_with(&format!("{}:", current_model.trim()))
        });
        let mut box_card = card()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0xd0e5f7))
                    .child("1. AI Provider (Groq API Key or Local Ollama)"),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        button("groq", "Groq (Cloud API)", is_groq).on_click(cx.listener(
                            |this, _, window, cx| this.select_provider(Backend::Groq, window, cx),
                        )),
                    )
                    .child(
                        button("ollama", "Local Ollama", !is_groq).on_click(cx.listener(
                            |this, _, window, cx| this.select_provider(Backend::Ollama, window, cx),
                        )),
                    ),
            );

        if is_groq {
            let key_status = if self.groq_saved {
                "API Key: Saved in system keyring"
            } else {
                "API Key: Not set yet"
            };
            box_card = box_card
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(if self.groq_saved { 0x86d8a8 } else { 0xfbbf24 }))
                                .child(key_status),
                        )
                        .child(button("get-groq-key", "Get free Groq key", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.status = open_url(GROQ_KEYS_URL)
                                    .map(|_| "Opened console.groq.com/keys in your browser.".into())
                                    .unwrap_or_else(|e| e);
                                cx.notify();
                            }),
                        )),
                )
                .child(Input::new(&self.groq_key))
                .child(div().flex().gap_2().flex_wrap().children(
                    GROQ_PRESETS.iter().enumerate().map(|(idx, (id, label))| {
                        let model_id = (*id).to_owned();
                        button(("groq-preset", idx), *label, current_model.trim() == *id).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.model.update(cx, |input, cx| {
                                    input.set_value(model_id.clone(), window, cx)
                                });
                                cx.notify();
                            }),
                        )
                    }),
                ))
                .child(Input::new(&self.model));
        } else {
            let ollama_label = match self.ollama_running {
                Some(true) => format!(
                    "Ollama detected ({} model{} installed)",
                    self.ollama_models.len(),
                    if self.ollama_models.len() == 1 {
                        ""
                    } else {
                        "s"
                    }
                ),
                Some(false) => "Ollama not detected on 127.0.0.1:11434".into(),
                None => "Checking Ollama…".into(),
            };
            let mut model_chips: Vec<String> = OLLAMA_PRESETS
                .iter()
                .map(|(id, _)| (*id).to_owned())
                .collect();
            for installed in &self.ollama_models {
                if !model_chips.contains(installed) {
                    model_chips.push(installed.clone());
                }
            }
            box_card = box_card
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(if self.ollama_running == Some(true) {
                                    0x86d8a8
                                } else {
                                    0xfbbf24
                                }))
                                .child(ollama_label),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(button("refresh-ollama", "Check Ollama", false).on_click(
                                    cx.listener(|this, _, _, cx| this.refresh_ollama(cx)),
                                ))
                                .when(self.ollama_running == Some(false), |row| {
                                    row.child(
                                        button("get-ollama", "Download Ollama", false).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.status = open_url(OLLAMA_DOWNLOAD_URL)
                                                .map(|_| {
                                                    "Opened ollama.com/download in your browser."
                                                        .into()
                                                })
                                                .unwrap_or_else(|e| e);
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                }),
                        ),
                )
                .child(div().flex().gap_2().flex_wrap().children(
                    model_chips.into_iter().enumerate().map(|(idx, model_id)| {
                        let label = OLLAMA_PRESETS
                            .iter()
                            .find(|(id, _)| *id == model_id)
                            .map(|(_, label)| (*label).to_owned())
                            .unwrap_or_else(|| model_id.clone());
                        let selected = current_model.trim() == model_id;
                        button(("ollama-preset", idx), label, selected).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.model.update(cx, |input, cx| {
                                    input.set_value(model_id.clone(), window, cx)
                                });
                                cx.notify();
                            },
                        ))
                    }),
                ))
                .child(Input::new(&self.model))
                .when(
                    self.ollama_running == Some(true) && !ollama_has_model,
                    |c| {
                        let pull_label = if self.pulling_model {
                            "Downloading model…".to_owned()
                        } else {
                            format!("Download {} in Ollama", current_model.trim())
                        };
                        c.child(
                            button("pull-ollama", pull_label, false)
                                .on_click(cx.listener(|this, _, _, cx| this.pull_ollama_model(cx))),
                        )
                    },
                );
        }

        box_card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button("save-ai", "Save & Test AI", true)
                        .on_click(cx.listener(|this, _, window, cx| this.save_test(window, cx))),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("Groq uses the cloud; Ollama runs locally on your PC."),
                ),
        )
    }

    fn render_server_card(&self, state: &State, cx: &mut Context<Self>) -> Div {
        let muted = rgb(0x9aacc0);
        let connected = state.connected > 0;
        let link_label = if connected {
            self.settings
                .player_name
                .as_deref()
                .map(|name| format!("Connected as {name}"))
                .unwrap_or_else(|| "Connected to server".into())
        } else if self.server_connecting {
            "Connecting…".into()
        } else {
            "Not connected".into()
        };

        card()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xd0e5f7))
                            .child("2. Connect to Server (No Client Mod Needed)"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(if connected { 0x86d8a8 } else { 0xfbbf24 }))
                            .child(link_label),
                    ),
            )
            .child(Input::new(&self.server_addr))
            .child(Input::new(&self.link_code))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .when(!connected && !self.server_connecting, |row| {
                        row.child(
                            button("connect-server", "Connect", true)
                                .on_click(cx.listener(|this, _, _, cx| this.connect_server(cx))),
                        )
                    })
                    .when(connected || self.server_connecting, |row| {
                        row.child(
                            button("disconnect-server", "Disconnect", false)
                                .on_click(cx.listener(|this, _, _, cx| this.disconnect_server(cx))),
                        )
                    })
                    .when(connected, |row| {
                        let talk_label = if self.talking {
                            "Stop & Send Voice"
                        } else {
                            "Click to Talk"
                        };
                        row.child(
                            button("talk-now", talk_label, self.talking)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_talk(cx))),
                        )
                        .child(
                            button(
                                "quick-speak",
                                if self.settings.speak {
                                    "Speak Replies: ON"
                                } else {
                                    "Speak Replies: OFF"
                                },
                                self.settings.speak,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.speak = !this.settings.speak;
                                this.save_settings_to_disk();
                                cx.notify();
                            })),
                        )
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Friends join with vanilla Official or Free Horizon (no client mod). Enter the server address and your Minecraft username, then click Connect."),
            )
    }

    fn render_horizon_card(&self, cx: &mut Context<Self>) -> Div {
        let muted = rgb(0x9aacc0);
        let current_launcher = self.launcher.read(cx).value().trim().to_string();
        let selected_instance = self
            .instance
            .as_ref()
            .and_then(|id| self.instances.iter().find(|item| &item.id == id));

        card()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0xd0e5f7))
                    .child("2. Connect Horizon Launcher (Official or Free)"),
            )
            .when(!self.launchers.is_empty(), |c| {
                c.child(div().flex().gap_2().flex_wrap().children(
                    self.launchers.iter().enumerate().map(|(index, item)| {
                        let path = item.path.clone();
                        let selected = current_launcher == path.to_string_lossy();
                        button(("launcher-chip", index), item.kind.label(), selected).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.select_launcher(path.clone(), window, cx)
                            }),
                        )
                    }),
                ))
            })
            .child(Input::new(&self.launcher))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        button("find", "Scan Instances", false)
                            .on_click(cx.listener(|this, _, _, cx| this.find_instances(cx))),
                    )
                    .child(
                        button(
                            "install-mod",
                            if selected_instance.is_some_and(|i| i.mod_installed) {
                                "Reinstall Mod"
                            } else {
                                "Install Mod (1-Click)"
                            },
                            selected_instance.is_some_and(|i| !i.mod_installed),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.install_mod(cx))),
                    )
                    .child(
                        button("open", "Open Horizon Launcher", false)
                            .on_click(cx.listener(|this, _, _, cx| this.open_launcher(cx))),
                    ),
            )
            .child(div().flex().flex_wrap().gap_2().children(
                self.instances.iter().enumerate().map(|(index, item)| {
                    let id = item.id.clone();
                    let label = if item.mod_installed {
                        format!("{}  •  Mod installed", item.name)
                    } else {
                        format!("{}  •  Needs mod", item.name)
                    };
                    button(
                        ("instance", index),
                        label,
                        self.instance.as_ref() == Some(&item.id),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.instance = Some(id.clone());
                        cx.notify();
                    }))
                }),
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("Supported Horizon build: {HORIZON_BUILD}")),
            )
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.shared.lock().unwrap().clone();
        let green = 0x86d8a8;
        let muted = rgb(0x9aacc0);
        let section = |title: &'static str| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0xd0e5f7))
                .child(title)
        };
        let page = self.page;
        let (title, subtitle) = match page {
            Page::QuickSetup => (
                "Quick Setup",
                "Set up your AI key or Ollama, install the mod in Official or Free Horizon, and play.",
            ),
            Page::Companion => (
                "Customize Your Companion",
                "Create and personalize your AI teammate for Horizon.",
            ),
            Page::Provider => (
                "AI Provider",
                "Choose how your companion thinks and responds.",
            ),
            Page::Voice => ("Voice", "Set up your microphone and push-to-talk."),
            Page::Horizon => (
                "Horizon Setup",
                "Connect your launcher and summon your companion.",
            ),
        };
        div().id("app").font_family("Lexend").size_full().flex().bg(rgb(0x11111f)).text_color(rgb(0xf6f5ff))
            .child(div().w(px(235.)).h_full().flex_shrink_0().p_5().flex().flex_col().gap_3().bg(rgb(0x151423)).border_r_1().border_color(rgb(0x302b45))
                .child(div().mt_4().mb_6().flex().flex_col().gap_1()
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Player 2 NPC"))
                    .child(div().text_sm().text_color(rgb(0xaaa7c2)).child("AI teammate for Horizon")))
                .children([
                    (Page::QuickSetup, "Quick Setup"),
                    (Page::Companion, "Companion"),
                    (Page::Provider, "AI Provider"),
                    (Page::Voice, "Voice"),
                    (Page::Horizon, "Horizon Setup"),
                ].into_iter().enumerate().map(|(index, (target, label))| {
                    button(("nav", index), label, page == target).on_click(cx.listener(move |this, _, _, cx| { this.page = target; cx.notify(); }))
                }))
                .child(div().flex_1())
                .child(div().text_sm().text_color(rgb(0xaaa7c2)).child("HORIZON  •  DEDICATED SERVER")))
            .child(div().id("content").flex_1().h_full().overflow_y_scroll().p_6().flex().flex_col().gap_5()
                .child(div().flex().gap_3().text_sm().flex_wrap()
                    .child(badge(if self.bridge_ok { "App  •  Running" } else { "App  •  Unavailable" }, self.bridge_ok, green))
                    .child(badge(if state.ready { "AI Provider  •  Ready" } else { "AI Provider  •  Needs Setup" }, state.ready, green))
                    .child(badge(if state.connected > 0 { "Server  •  Connected" } else { "Server  •  Offline" }, state.connected > 0, green))
                    .child(badge(if self.talking { "Voice  •  Listening…" } else if self.settings.voice { "Voice  •  Ready" } else { "Voice  •  Click to Talk" }, self.talking || self.settings.voice, green)))
                .child(div().px_3().py_2().rounded_md().bg(rgb(0x1b2436)).border_1().border_color(rgb(0x2c3b57)).text_sm().text_color(rgb(0xd0e5f7)).child(format!("Live Status: {}", self.status)))
                .child(div().h(px(1.)).bg(rgb(0x302b45)))
                .child(div().flex().flex_col().gap_1()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xc084fc)).child(match page { Page::QuickSetup => "Start Here", Page::Companion => "Companion", Page::Provider => "Connection", Page::Voice => "Audio", Page::Horizon => "Setup" }))
                    .child(div().text_3xl().font_weight(FontWeight::BOLD).child(title))
                    .child(div().text_sm().text_color(muted).child(subtitle)))
                .when(page == Page::QuickSetup, |content| content
                    .child(self.render_provider_card(cx))
                    .child(self.render_server_card(&state, cx))
                    .child(card().child(section("3. Talk & Play in Horizon"))
                        .child(div().text_sm().text_color(muted).child("Join your server in Official or Free Horizon (no mod needed on your client), click Connect above, run /companion summon, and click 'Click to Talk' (or hold your Push-to-Talk key on Windows)."))
                        .child("/companion summon")))
                .when(page == Page::Companion, |content| content.child(div().flex().gap_5().items_start()
                    .child(div().flex_1().child(companion_preview(&self.settings.companion_skin, self.companion_name.read(cx).value().to_string())))
                    .child(div().flex_1().flex().flex_col().gap_4()
            .child(card().child(section("Companion Name"))
                .child(Input::new(&self.companion_name))
                .child(div().flex().gap_2().children([("teal", "Teal"), ("coral", "Coral"), ("violet", "Violet")].into_iter().map(|(skin, label)| {
                    button(skin, label, self.settings.companion_skin == skin).on_click(cx.listener(move |this, _, _, cx| { this.settings.companion_skin = skin.into(); cx.notify(); }))
                })))
                .child(div().text_xs().text_color(muted).child("Click Save changes to update your companion's name live in-game (skin colors are a desktop preview).")))
                        .child(card().child(section("/companion summon"))
                            .child(div().text_sm().text_color(muted).child("Summon your AI companion in Horizon after the mod is connected.")))
                        .child(button("save-companion", "Save changes", true).on_click(cx.listener(|this, _, window, cx| this.save_companion(window, cx)))))))
                .when(page == Page::Horizon, |content| content
                    .child(self.render_server_card(&state, cx))
                    .child(self.render_horizon_card(cx))
                    .child(card().child(section("Connection help"))
                        .child(div().text_sm().text_color(muted).child("Only the server needs the Player 2 NPC mod. Players can join with vanilla Official Horizon or Horizon Free, run /companion link in chat, and connect this app directly to the server.")))
                    .child(card().child(section("In Horizon"))
                        .child("/companion link")
                        .child("/companion summon")
                        .child("/companion inventory")))
                .when(page == Page::Provider, |content| content
                    .child(self.render_provider_card(cx)))
                .when(page == Page::Voice, |content| content
            .child(card().child(section("Voice"))
                .child(div().flex().gap_2().flex_wrap()
                    .child(button("voice", "Push-to-talk", self.settings.voice).on_click(cx.listener(|this, _, _, cx| { this.settings.voice = !this.settings.voice; cx.notify(); })))
                    .child(button("speak", "Speak replies", self.settings.speak).on_click(cx.listener(|this, _, _, cx| { this.settings.speak = !this.settings.speak; cx.notify(); })))
                    .child(button("refresh", "Refresh microphones", false).on_click(cx.listener(|this, _, _, cx| { this.microphones = audio::microphones(); cx.notify(); })))
                    .child(button("test-mic", "Test microphone", false).on_click(cx.listener(|this, _, _, cx| {
                        let name = this.settings.microphone.clone();
                        let sender = this.sender.clone();
                        this.status = "Speak to test your microphone…".into();
                        std::thread::spawn(move || {
                            let result = audio::Recording::start(name.as_deref()).and_then(|recording| {
                                std::thread::sleep(Duration::from_millis(650));
                                recording.finish()
                            });
                            let _ = sender.send(ResultEvent::Status(match result {
                                Ok((_, peak)) if peak > 250 => "Microphone picked up audio.".into(),
                                Ok(_) => "Microphone level is low.".into(),
                                Err(error) => error,
                            }));
                        });
                        cx.notify();
                    }))))
                .child(div().flex().gap_2().flex_wrap()
                    .child(button("mic-default", "System microphone", self.settings.microphone.is_none()).on_click(cx.listener(|this, _, _, cx| { this.settings.microphone = None; cx.notify(); })))
                    .children(self.microphones.iter().enumerate().map(|(index, mic)| {
                        let name = mic.clone();
                        button(("mic", index), name.clone(), self.settings.microphone.as_ref() == Some(mic))
                            .on_click(cx.listener(move |this, _, _, cx| { this.settings.microphone = Some(name.clone()); cx.notify(); }))
                    })))
                .child(div().flex().items_center().gap_3().text_sm().child("Push-to-talk key").child(div().w(px(75.)).child(Input::new(&self.keybind)))))
                .child(button("save-voice", "Save and test", true).on_click(cx.listener(|this, _, window, cx| this.save_test(window, cx))))
                )
                .child(div().text_sm().text_color(muted).child(self.status.clone())))
    }
}

fn companion_preview(skin: &str, name: String) -> Div {
    let (shirt, arms) = match skin {
        "coral" => (0xb85d58, 0xd67b70),
        "violet" => (0x725a9e, 0x967bbb),
        _ => (0x367978, 0x4a9898),
    };
    div()
        .h(px(475.))
        .rounded_lg()
        .border_1()
        .border_color(rgb(0x625681))
        .bg(rgb(0x302b50))
        .p_4()
        .flex()
        .flex_col()
        .items_center()
        .justify_between()
        .child(
            div()
                .self_start()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(0x24233d))
                .text_sm()
                .text_color(rgb(0x8af0ce))
                .child("●  LIVE PREVIEW"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .w(px(94.))
                        .h(px(92.))
                        .bg(rgb(0xe5bc94))
                        .border_t_8()
                        .border_color(rgb(0x303848))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_4()
                        .child(div().w(px(11.)).h(px(11.)).bg(rgb(0x22344b)))
                        .child(div().w(px(11.)).h(px(11.)).bg(rgb(0x22344b))),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(div().w(px(32.)).h(px(112.)).bg(rgb(arms)))
                        .child(div().w(px(94.)).h(px(112.)).bg(rgb(shirt)))
                        .child(div().w(px(32.)).h(px(112.)).bg(rgb(arms))),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(div().w(px(45.)).h(px(95.)).bg(rgb(0x334359)))
                        .child(div().w(px(45.)).h(px(95.)).bg(rgb(0x334359))),
                ),
        )
        .child(div().text_sm().text_color(rgb(0xdad4f0)).child(name))
}

fn button(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .text_sm()
        .cursor_pointer()
        .border_color(rgb(if selected { 0xa855f7 } else { 0x41405b }))
        .bg(rgb(if selected { 0x493068 } else { 0x211f31 }))
        .hover(|style| style.bg(rgb(0x554078)))
        .child(title.into())
}

fn badge(label: &'static str, active: bool, green: u32) -> Div {
    div()
        .rounded_md()
        .px_2()
        .py_1()
        .bg(rgb(0x202d3d))
        .text_color(rgb(if active { green } else { 0xa8b7cb }))
        .child(label)
}

fn card() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(rgb(0x39344e))
        .bg(rgb(0x1c1a2b))
}
