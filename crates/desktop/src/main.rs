#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod audio;
mod bridge;
mod horizon;
mod provider;
mod updater;

use bridge::{ServerAuth, ServerEvent, Shared, State, VoiceCommand, connect_to_server};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, InteractiveElementExt as _, Root, Sizable as _, Theme, ThemeMode, TitleBar,
    h_flex, v_flex,
};
use gpui_kit::{prelude::*, *};
use horizon::{
    DetectedLauncher, HORIZON_BUILD, HorizonAccount, HorizonInstance, HorizonServer, ServerPing,
    default_launcher_path, detect_accounts_and_servers, detect_launchers, open_url,
    ping_minecraft_server, scan_instances,
};
use player2_npc_protocol::{Prompt, data_dir};
use provider::{
    Backend, GROQ_PRESETS, OLLAMA_PRESETS, Provider, Settings, credential, fetch_mojang_skin,
    groq_key_present, sign_skin_png,
};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use updater::{CURRENT_VERSION, InstallOutcome, UpdateInfo};

const GROQ_KEYS_URL: &str = "https://console.groq.com/keys";
const OLLAMA_DOWNLOAD_URL: &str = "https://ollama.com/download";

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        let bytes: Option<&'static [u8]> = match path {
            "solar/play-bold.svg" => Some(include_bytes!("../assets/icons/play-bold.svg")),
            "solar/user-rounded-bold.svg" => {
                Some(include_bytes!("../assets/icons/user-rounded-bold.svg"))
            }
            "solar/settings-bold.svg" => Some(include_bytes!("../assets/icons/settings-bold.svg")),
            "solar/microphone-3-bold.svg" => {
                Some(include_bytes!("../assets/icons/microphone-3-bold.svg"))
            }
            "solar/volume-loud-bold.svg" => {
                Some(include_bytes!("../assets/icons/volume-loud-bold.svg"))
            }
            "solar/server-bold.svg" => Some(include_bytes!("../assets/icons/server-bold.svg")),
            "solar/cpu-bolt-bold.svg" => Some(include_bytes!("../assets/icons/cpu-bolt-bold.svg")),
            "solar/minus-square-bold.svg" => {
                Some(include_bytes!("../assets/icons/minus-square-bold.svg"))
            }
            "solar/maximize-square-bold.svg" => {
                Some(include_bytes!("../assets/icons/maximize-square-bold.svg"))
            }
            "solar/minimize-square-bold.svg" => {
                Some(include_bytes!("../assets/icons/minimize-square-bold.svg"))
            }
            "solar/close-square-bold.svg" => {
                Some(include_bytes!("../assets/icons/close-square-bold.svg"))
            }
            "companion/default-skin.png" => Some(include_bytes!(
                "../../../mod/assets/player2_npc/textures/entity/skin.png"
            )),
            "companion/default-preview.png" => {
                static DEFAULT_PREVIEW: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
                let bytes = DEFAULT_PREVIEW.get_or_init(|| {
                    render_minecraft_skin_preview(include_bytes!(
                        "../../../mod/assets/player2_npc/textures/entity/skin.png"
                    ))
                    .unwrap_or_default()
                });
                (!bytes.is_empty()).then_some(bytes.as_slice())
            }
            _ => None,
        };
        if let Some(bytes) = bytes {
            return Ok(Some(std::borrow::Cow::Borrowed(bytes)));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("Player 2 NPC {}", env!("CARGO_PKG_VERSION"));
        return;
    }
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
        .with_assets(AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            {
                let theme = Theme::global_mut(cx);
                theme.font_family = "Source Code Pro".into();
                theme.mono_font_family = "Source Code Pro".into();
            }
            cx.text_system()
                .add_fonts(vec![
                    std::borrow::Cow::Borrowed(include_bytes!(
                        "../assets/SourceCodePro-Regular.otf"
                    )),
                    std::borrow::Cow::Borrowed(include_bytes!(
                        "../assets/SourceCodePro-Medium.otf"
                    )),
                    std::borrow::Cow::Borrowed(include_bytes!(
                        "../assets/SourceCodePro-Semibold.otf"
                    )),
                    std::borrow::Cow::Borrowed(include_bytes!("../assets/SourceCodePro-Bold.otf")),
                ])
                .expect("load Source Code Pro fonts");
            cx.activate(true);
            let active_voice_tx: Arc<Mutex<Option<mpsc::Sender<VoiceCommand>>>> =
                Arc::new(Mutex::new(None));
            let panel_voice_tx = active_voice_tx.clone();
            let bounds = Bounds::centered(None, size(px(1060.), px(720.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_decorations: Some(WindowDecorations::Client),
                    titlebar: Some(TitleBar::title_bar_options()),
                    app_id: Some("player2_npc".to_string()),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let panel = cx.new(|cx| {
                        let mut panel = Panel::new(
                            window,
                            cx,
                            shared,
                            directory.ok(),
                            bridge_status,
                            panel_voice_tx,
                        );
                        if panel.bridge_ok
                            && (has_saved_settings
                                || (panel.groq_saved && panel.settings.backend == Backend::Groq))
                        {
                            panel.test_provider(cx);
                        }
                        panel
                    });
                    cx.new(|cx| Root::new(panel, window, cx))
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
    HorizonContext(
        Vec<HorizonAccount>,
        Vec<HorizonServer>,
        std::collections::HashMap<String, String>,
        std::collections::HashMap<String, ServerPing>,
    ),
    OllamaModels(Result<Vec<String>, String>),
    OllamaPull(String, Result<(), String>),
    SkinSigned(Result<(String, Option<String>), String>),
    UsernameSkinFetched(Result<(String, String, Option<String>, Vec<u8>), String>),
    ModInstalled(Result<PathBuf, String>),
    UpdateCheck(Result<Option<UpdateInfo>, String>, bool),
    UpdateInstall(Result<InstallOutcome, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Companion,
    Settings,
}

struct Panel {
    page: Page,
    page_transition_id: usize,
    shared: Shared,
    directory: Option<PathBuf>,
    bridge_ok: bool,
    settings: Settings,
    companion_name: Entity<InputState>,
    skin_username: Entity<InputState>,
    signing_skin: bool,
    groq_key: Entity<InputState>,
    groq_saved: bool,
    model: Entity<InputState>,
    keybind: Entity<InputState>,
    server_addr: Entity<InputState>,
    link_code: Entity<InputState>,
    launcher: Entity<InputState>,
    launchers: Vec<DetectedLauncher>,
    detected_accounts: Vec<HorizonAccount>,
    detected_servers: Vec<HorizonServer>,
    discovered_wss: std::collections::HashMap<String, String>,
    server_pings: std::collections::HashMap<String, ServerPing>,
    ollama_models: Vec<String>,
    ollama_running: Option<bool>,
    pulling_model: bool,
    talking: bool,
    show_ai_setup: bool,
    titlebar_dragging: bool,
    server_connecting: bool,
    server_error: Option<String>,
    available_update: Option<UpdateInfo>,
    checking_update: bool,
    installing_update: bool,
    update_status: Option<String>,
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
            page: Page::Home,
            page_transition_id: 0,
            shared,
            directory,
            bridge_ok: bridge.is_ok(),
            companion_name: cx.new(|cx| {
                InputState::new(window, cx).default_value(settings.companion_name.clone())
            }),
            skin_username: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Minecraft username for skin (e.g. Notch)")
            }),
            signing_skin: false,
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
                    .placeholder(
                        "Server address (e.g. play.example.com or wss://bridge.example.com)",
                    )
                    .default_value(settings.server_addr.clone())
            }),
            link_code: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("6-letter /companion link code, or Minecraft username")
                    .default_value(settings.player_name.clone().unwrap_or_default())
            }),
            launcher: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(initial_launcher.to_string_lossy().into_owned())
            }),
            launchers,
            detected_accounts: Vec::new(),
            detected_servers: Vec::new(),
            discovered_wss: std::collections::HashMap::new(),
            server_pings: std::collections::HashMap::new(),
            ollama_models: Vec::new(),
            ollama_running: None,
            pulling_model: false,
            talking: false,
            show_ai_setup: false,
            titlebar_dragging: false,
            server_connecting: false,
            server_error: None,
            available_update: None,
            checking_update: false,
            installing_update: false,
            update_status: None,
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
        panel.check_updates(false, cx);
        if !panel.launchers.is_empty() {
            panel.find_instances(cx);
            panel.refresh_horizon_context(cx);
        }
        if panel.settings.auto_connect_server
            && !panel.settings.server_addr.trim().is_empty()
            && (panel.settings.server_token.is_some()
                || panel
                    .settings
                    .player_name
                    .as_deref()
                    .is_some_and(|p| !p.trim().is_empty()))
        {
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
                        if result.is_ok() {
                            self.show_ai_setup = false;
                        }
                        self.status = result.err().unwrap_or_else(|| {
                            "Provider ready. Connect to your Horizon server.".into()
                        });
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
                ResultEvent::HorizonContext(accounts, servers, wss_map, pings) => {
                    self.detected_accounts = accounts;
                    self.detected_servers = servers;
                    self.discovered_wss = wss_map;
                    self.server_pings = pings;
                }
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
                ResultEvent::SkinSigned(result) => {
                    self.signing_skin = false;
                    match result {
                        Ok((value, signature)) => {
                            self.settings.companion_skin_value = Some(value);
                            self.settings.companion_skin_signature = signature;
                            self.save_settings_to_disk();
                            self.status = "Companion skin signed and synced live!".into();
                        }
                        Err(error) => {
                            self.status = error;
                        }
                    }
                }
                ResultEvent::UsernameSkinFetched(result) => {
                    self.signing_skin = false;
                    match result {
                        Ok((username, value, signature, png_bytes)) => {
                            if let Some(dir) = &self.directory {
                                let _ = std::fs::create_dir_all(dir);
                                let skin_path = dir.join("companion-skin.png");
                                let _ = std::fs::write(&skin_path, &png_bytes);
                                if let Some(preview_bytes) =
                                    render_minecraft_skin_preview(&png_bytes)
                                {
                                    let _ = std::fs::write(
                                        dir.join("companion-preview.png"),
                                        preview_bytes,
                                    );
                                }
                                self.settings.companion_skin = skin_path.display().to_string();
                            } else {
                                self.settings.companion_skin = format!("mojang:{username}");
                            }
                            self.settings.companion_skin_value = Some(value);
                            self.settings.companion_skin_signature = signature;
                            self.save_settings_to_disk();
                            self.status =
                                format!("Loaded skin from '{username}' and updated live!");
                        }
                        Err(error) => {
                            self.status = error;
                        }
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
                ResultEvent::UpdateCheck(result, manual) => {
                    self.checking_update = false;
                    match result {
                        Ok(Some(info)) => {
                            self.update_status = Some(format!("Update {} is available.", info.tag));
                            self.available_update = Some(info);
                        }
                        Ok(None) => {
                            self.available_update = None;
                            if manual {
                                self.update_status = Some(format!(
                                    "You are on the latest version (v{CURRENT_VERSION})."
                                ));
                                self.status =
                                    format!("Player 2 NPC v{CURRENT_VERSION} is up to date.");
                            }
                        }
                        Err(error) => {
                            if manual {
                                self.update_status = Some(error.clone());
                                self.status = error;
                            }
                        }
                    }
                }
                ResultEvent::UpdateInstall(result) => {
                    self.installing_update = false;
                    match result {
                        Ok(InstallOutcome::Restarting) => {
                            self.status = "Installing update and restarting…".into();
                            cx.quit();
                        }
                        Ok(InstallOutcome::OpenedReleasePage) => {
                            self.status =
                                "Opened GitHub Releases in your browser to download the update."
                                    .into();
                        }
                        Err(error) => {
                            self.update_status = Some(error.clone());
                            self.status = error;
                        }
                    }
                }
            }
        }
        while let Ok(event) = self.server_events.try_recv() {
            match event {
                ServerEvent::Linked { token, player } => {
                    self.server_connecting = false;
                    self.server_error = None;
                    self.settings.server_token = Some(token);
                    self.settings.player_name = Some(player.clone());
                    self.save_settings_to_disk();
                    self.status =
                        format!("Linked as {player}! Keep this app open and talk anytime.");
                }
                ServerEvent::Connected => {
                    self.server_connecting = false;
                    self.server_error = None;
                    self.status = "Connected to server! Ready to talk.".into();
                }
                ServerEvent::Disconnected(reason) => {
                    self.server_connecting = false;
                    self.talking = false;
                    self.voice_tx = None;
                    *self.active_voice_tx.lock().unwrap() = None;
                    if reason.contains("Session expired")
                        || reason.contains("Invalid or expired link code")
                    {
                        self.settings.server_token = None;
                        self.save_settings_to_disk();
                    }
                    self.server_error = Some(reason.clone());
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

    fn browse_companion_skin(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select Companion Skin PNG".into()),
        });
        let directory = self.directory.clone();
        let sender = self.sender.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            let is_png = src
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"));
            if !is_png {
                let _ = this.update(cx, |this, cx| {
                    this.status = "Please select a .png skin file.".into();
                    cx.notify();
                });
                return;
            }
            let Ok(raw) = std::fs::read(&src) else {
                let _ = this.update(cx, |this, cx| {
                    this.status = "Could not read selected skin PNG.".into();
                    cx.notify();
                });
                return;
            };
            let Some(preview_bytes) = render_minecraft_skin_preview(&raw) else {
                let _ = this.update(cx, |this, cx| {
                    this.status = "Use a valid 64x64 or 64x32 Minecraft skin PNG.".into();
                    cx.notify();
                });
                return;
            };
            let dest = directory
                .as_ref()
                .map(|dir| dir.join("companion-skin.png"))
                .unwrap_or_else(|| src.clone());
            if let Some(dir) = &directory {
                let _ = std::fs::create_dir_all(dir);
                if dest != src && std::fs::write(&dest, &raw).is_err() {
                    let _ = this.update(cx, |this, cx| {
                        this.status = "Could not save selected skin PNG.".into();
                        cx.notify();
                    });
                    return;
                }
                let _ = std::fs::write(dir.join("companion-preview.png"), preview_bytes);
            }
            let _ = this.update(cx, |this, cx| {
                this.settings.companion_skin = dest.display().to_string();
                this.signing_skin = true;
                this.status = "Signing skin for multiplayer…".into();
                cx.notify();
            });
            std::thread::spawn(move || {
                let result = sign_skin_png(&raw, directory.as_deref());
                let _ = sender.send(ResultEvent::SkinSigned(result));
            });
        })
        .detach();
    }

    fn fetch_username_skin(&mut self, cx: &mut Context<Self>) {
        if self.signing_skin {
            return;
        }
        let username = self.skin_username.read(cx).value().trim().to_string();
        if username.is_empty() {
            self.status = "Enter a Minecraft username to load its skin.".into();
            cx.notify();
            return;
        }
        self.signing_skin = true;
        self.status = format!("Fetching skin for {username}…");
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let result =
                fetch_mojang_skin(&username).map(|(value, sig, png)| (username, value, sig, png));
            let _ = sender.send(ResultEvent::UsernameSkinFetched(result));
        });
        cx.notify();
    }

    fn reset_companion_skin(&mut self, cx: &mut Context<Self>) {
        if let Some(dir) = &self.directory {
            let _ = std::fs::remove_file(dir.join("companion-skin.png"));
            let _ = std::fs::remove_file(dir.join("companion-preview.png"));
        }
        self.settings.companion_skin = "default".into();
        self.settings.companion_skin_value = None;
        self.settings.companion_skin_signature = None;
        self.save_settings_to_disk();
        self.status = "Reset companion skin to default and updated live.".into();
        cx.notify();
    }

    fn resolved_companion_skin_path(&self) -> Option<PathBuf> {
        if let Some(dir) = &self.directory {
            let preview = dir.join("companion-preview.png");
            if preview.is_file() {
                return Some(preview);
            }
            let cached = dir.join("companion-skin.png");
            if cached.is_file() {
                if let Ok(raw) = std::fs::read(&cached)
                    && let Some(bytes) = render_minecraft_skin_preview(&raw)
                    && std::fs::write(&preview, bytes).is_ok()
                {
                    return Some(preview);
                }
                return Some(cached);
            }
        }
        let configured = PathBuf::from(&self.settings.companion_skin);
        if configured.is_file() {
            return Some(configured);
        }
        None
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
            saved.companion_skin_value = self.settings.companion_skin_value.clone();
            saved.companion_skin_signature = self.settings.companion_skin_signature.clone();
            saved.hug_arms = self.settings.hug_arms;
            if serde_json::to_vec_pretty(&saved)
                .map_err(std::io::Error::other)
                .and_then(|data| std::fs::write(path, data))
                .is_ok()
            {
                self.settings.companion_name = name;
                let mut live = self.shared.lock().unwrap();
                live.settings.companion_name = self.settings.companion_name.clone();
                live.settings.companion_skin = self.settings.companion_skin.clone();
                live.settings.companion_skin_value = self.settings.companion_skin_value.clone();
                live.settings.companion_skin_signature =
                    self.settings.companion_skin_signature.clone();
                live.settings.hug_arms = self.settings.hug_arms;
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
                context: None,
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

    fn refresh_horizon_context(&mut self, cx: &mut Context<Self>) {
        self.launchers = detect_launchers();
        let launchers = self.launchers.clone();
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let (accounts, servers) = detect_accounts_and_servers(&launchers);
            let mut wss_map = std::collections::HashMap::new();
            let mut pings = std::collections::HashMap::new();
            for srv in &servers {
                if let Some(target) = bridge::discover_dns_bridge_target(&srv.address)
                    && (target.starts_with("wss://") || target.starts_with("ws://"))
                {
                    wss_map.insert(srv.address.to_ascii_lowercase(), target);
                }
                if let Some(ping) = ping_minecraft_server(&srv.address) {
                    pings.insert(srv.address.to_ascii_lowercase(), ping);
                }
            }
            let _ = sender.send(ResultEvent::HorizonContext(
                accounts, servers, wss_map, pings,
            ));
        });
        cx.notify();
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

    fn open_launcher(&mut self, cx: &mut Context<Self>) {
        let launcher = self.launcher.read(cx).value();
        self.status = if Command::new(launcher.trim()).spawn().is_ok() {
            "Opened Horizon Launcher. Join your server and click Connect."
        } else {
            "Open Horizon Launcher, join your server, and click Connect."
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
            let msg = "Enter your Minecraft server address first.";
            self.server_error = Some(msg.into());
            self.status = msg.into();
            cx.notify();
            return;
        }
        let username = self.link_code.read(cx).value().trim().to_string();
        let auth = if let Some(token) = &self.settings.server_token
            && (username.is_empty()
                || self
                    .settings
                    .player_name
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(&username)))
        {
            ServerAuth::Token(token.clone())
        } else if !username.is_empty() {
            let looks_like_link_code = username.len() == 6
                && username.chars().all(|c| c.is_ascii_alphanumeric())
                && !self
                    .settings
                    .player_name
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(&username));
            if looks_like_link_code {
                ServerAuth::Link(username)
            } else {
                ServerAuth::Player(username)
            }
        } else {
            let msg = "Enter your Minecraft username (e.g. Steve) or /companion link code.";
            self.server_error = Some(msg.into());
            self.status = msg.into();
            cx.notify();
            return;
        };

        self.settings.server_addr = addr.clone();
        self.save_settings_to_disk();
        self.server_connecting = true;
        self.server_error = None;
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

    fn check_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.checking_update || self.installing_update {
            return;
        }
        self.checking_update = true;
        if manual {
            self.update_status = Some("Checking GitHub Releases…".into());
            self.status = "Checking for updates…".into();
        }
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(ResultEvent::UpdateCheck(
                updater::check_for_update(),
                manual,
            ));
        });
        cx.notify();
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        if self.installing_update {
            return;
        }
        let Some(info) = self.available_update.clone() else {
            return;
        };
        self.installing_update = true;
        self.update_status = Some(format!("Downloading {}…", info.tag));
        self.status = format!("Downloading update {}…", info.tag);
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(ResultEvent::UpdateInstall(updater::download_and_install(
                &info,
            )));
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
        let mut box_card = card(cx)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(solar_icon(
                        "solar/cpu-bolt-bold.svg",
                        px(16.),
                        cx.theme().foreground,
                    ))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().foreground)
                            .child("AI Provider (Groq API Key or Local Ollama)"),
                    ),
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

        card(cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(solar_icon(
                                "solar/server-bold.svg",
                                px(16.),
                                cx.theme().foreground,
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Server Connection"),
                            ),
                    )
                    .child(if connected {
                        success_tag(link_label)
                    } else if self.server_connecting {
                        warning_tag(link_label)
                    } else {
                        secondary_tag(link_label)
                    }),
            )
            .when(
                !connected
                    && (!self.detected_servers.is_empty()
                        || !self.settings.server_addr.trim().is_empty()),
                |c| {
                    let current_addr = self.server_addr.read(cx).value().trim().to_string();
                    c.child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Your Servers (click to select):"),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_1p5()
                                    .when(
                                        !self.settings.server_addr.trim().is_empty()
                                            && !self.detected_servers.iter().any(|srv| {
                                                srv.address.eq_ignore_ascii_case(
                                                    self.settings.server_addr.trim(),
                                                )
                                            }),
                                        |list| {
                                            let saved = self.settings.server_addr.trim().to_owned();
                                            let is_wss = saved
                                                .to_ascii_lowercase()
                                                .starts_with("wss://")
                                                || saved.to_ascii_lowercase().starts_with("ws://");
                                            let selected =
                                                current_addr.eq_ignore_ascii_case(&saved);
                                            let click_addr = saved.clone();
                                            list.child(
                                                server_list_row(
                                                    "srv-saved",
                                                    if is_wss {
                                                        "Saved Tunnel"
                                                    } else {
                                                        "Saved Server"
                                                    },
                                                    saved,
                                                    None,
                                                    None,
                                                    "Saved",
                                                    is_wss,
                                                    selected,
                                                    cx,
                                                )
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.server_addr.update(cx, |input, cx| {
                                                            input.set_value(
                                                                click_addr.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                        cx.notify();
                                                    },
                                                )),
                                            )
                                        },
                                    )
                                    .children(self.detected_servers.iter().enumerate().map(
                                        |(idx, srv)| {
                                            let addr = srv.address.clone();
                                            let ping = self
                                                .server_pings
                                                .get(&addr.to_ascii_lowercase())
                                                .cloned();
                                            let title = if !srv.name.trim().is_empty()
                                                && srv.name != "Minecraft Server"
                                            {
                                                srv.name.clone()
                                            } else if let Some(first) = ping
                                                .as_ref()
                                                .and_then(|p| p.description.split(" · ").next())
                                                .filter(|s| !s.is_empty())
                                            {
                                                first.to_owned()
                                            } else {
                                                srv.address.clone()
                                            };
                                            let wss = self
                                                .discovered_wss
                                                .get(&addr.to_ascii_lowercase())
                                                .cloned();
                                            let is_wss = wss.is_some()
                                                || addr.to_ascii_lowercase().starts_with("wss://")
                                                || addr.to_ascii_lowercase().starts_with("ws://");
                                            let selected = current_addr.eq_ignore_ascii_case(&addr);
                                            let click_addr = addr.clone();
                                            server_list_row(
                                                ("detected-srv", idx),
                                                title,
                                                addr,
                                                wss,
                                                ping,
                                                srv.launcher,
                                                is_wss,
                                                selected,
                                                cx,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, window, cx| {
                                                    this.server_addr.update(cx, |input, cx| {
                                                        input.set_value(
                                                            click_addr.clone(),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                    cx.notify();
                                                }),
                                            )
                                        },
                                    )),
                            ),
                    )
                },
            )
            .when(!connected, |c| {
                c.child(Input::new(&self.server_addr))
            })
            .when(!connected && !self.detected_accounts.is_empty(), |c| {
                let current_user = self.link_code.read(cx).value().trim().to_string();
                c.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("Logged-in Horizon Players (click to select, or enter /companion link code below):"),
                        )
                        .child(h_flex().gap_2().flex_wrap().children(
                            self.detected_accounts.iter().enumerate().map(|(idx, acc)| {
                                let uname = acc.name.clone();
                                let label = format!("{} ({})", acc.name, acc.launcher);
                                let selected = current_user.eq_ignore_ascii_case(&uname);
                                button(("detected-acc", idx), label, selected).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.link_code.update(cx, |input, cx| {
                                            input.set_value(uname.clone(), window, cx)
                                        });
                                        cx.notify();
                                    }),
                                )
                            }),
                        )),
                )
            })
            .when(!connected, |c| {
                c.child(Input::new(&self.link_code))
            })
            .when_some(
                (!connected).then_some(self.server_error.clone()).flatten(),
                |c, err| {
                    c.child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgba(0x7c2d1233))
                            .border_1()
                            .border_color(rgba(0xf9731688))
                            .text_xs()
                            .text_color(rgb(0xfdba74))
                            .child(err),
                    )
                },
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_3()
                    .flex_wrap()
                    .when(!connected && !self.server_connecting, |row| {
                        row.child(
                            Button::new("connect-server")
                                .label("Connect")
                                .primary()
                                .on_click(cx.listener(|this, _, _, cx| this.connect_server(cx))),
                        )
                    })
                    .when(!connected, |row| {
                        row.child(button("rescan-horizon", "Rescan Horizon", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.refresh_horizon_context(cx);
                            }),
                        ))
                    })
                    .when(connected, |row| {
                        let talk_label = if self.talking {
                            "Stop & Send Voice"
                        } else {
                            "Click to Talk"
                        };
                        let talk_btn = Button::new("talk-now").label(talk_label);
                        let talk_btn = if self.talking {
                            talk_btn.danger()
                        } else {
                            talk_btn.primary()
                        };
                        row.child(
                            talk_btn
                                .child(solar_icon(
                                    "solar/microphone-3-bold.svg",
                                    px(14.),
                                    cx.theme().primary_foreground,
                                ))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_talk(cx))),
                        )
                        .child(
                            Switch::new("quick-speak")
                                .checked(self.settings.speak)
                                .label("Speak replies")
                                .on_click(cx.listener(|this, checked, _, cx| {
                                    this.settings.speak = *checked;
                                    this.save_settings_to_disk();
                                    cx.notify();
                                })),
                        )
                    })
                    .when(connected || self.server_connecting, |row| {
                        row.child(
                            Button::new("disconnect-server")
                                .label("Disconnect")
                                .outline()
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| this.disconnect_server(cx))),
                        )
                    }),
            )
            .when(!connected, |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("Join with vanilla Official or Free Horizon, then click Connect."),
                )
            })
    }

    fn render_horizon_card(&self, cx: &mut Context<Self>) -> Div {
        let muted = rgb(0x9aacc0);
        let current_launcher = self.launcher.read(cx).value().trim().to_string();

        card(cx)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground)
                    .child("Horizon Launcher (Optional)"),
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
                div().flex().gap_2().flex_wrap().child(
                    button("open", "Open Horizon Launcher", false)
                        .on_click(cx.listener(|this, _, _, cx| this.open_launcher(cx))),
                ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Players join with Official Horizon or Horizon Free."),
            )
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.shared.lock().unwrap().clone();
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let section = |title: &'static str, cx: &App| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground)
                .child(title)
        };
        let page = self.page;
        let (title, subtitle) = match page {
            Page::Home => (
                "Play with Your Companion",
                "Connect your AI, join your Horizon server, and talk to your companion.",
            ),
            Page::Companion => (
                "Customize Companion",
                "Personalize your AI teammate's name and preview.",
            ),
            Page::Settings => (
                "Voice & Launcher Settings",
                "Configure your microphone, push-to-talk key, and Horizon Launcher.",
            ),
        };
        let ptt_key = self.keybind.read(cx).value().trim().to_ascii_uppercase();
        v_flex()
            .id("app")
            .font_family("Source Code Pro")
            .font_weight(FontWeight::MEDIUM)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                h_flex()
                    .id("custom-titlebar")
                    .w_full()
                    .h(px(36.))
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .pl_4()
                    .bg(cx.theme().title_bar)
                    .border_b_1()
                    .border_color(cx.theme().title_bar_border)
                    .window_control_area(WindowControlArea::Drag)
                    .on_double_click(|_, window, _| window.zoom_window())
                    .on_mouse_down_out(cx.listener(|this, _, _, _| {
                        this.titlebar_dragging = false;
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.titlebar_dragging = true;
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.titlebar_dragging = false;
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, _, window, _| {
                        if this.titlebar_dragging {
                            this.titlebar_dragging = false;
                            window.start_window_move();
                        }
                    }))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .pr_3()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Player 2 NPC"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(badge("AI", state.ready))
                                    .child(badge("Server", state.connected > 0)),
                            ),
                    )
                    .child(
                        h_flex()
                            .h_full()
                            .flex_shrink_0()
                            .items_center()
                            .child(
                                div()
                                    .id("win-min")
                                    .window_control_area(WindowControlArea::Min)
                                    .w(px(40.))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(cx.theme().foreground)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(cx.theme().secondary))
                                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                    })
                                    .on_click(|_, window, cx| {
                                        cx.stop_propagation();
                                        window.minimize_window();
                                    })
                                    .child(solar_icon(
                                        "solar/minus-square-bold.svg",
                                        px(15.),
                                        cx.theme().foreground,
                                    )),
                            )
                            .child(
                                div()
                                    .id("win-close")
                                    .window_control_area(WindowControlArea::Close)
                                    .w(px(40.))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(cx.theme().foreground)
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(cx.theme().danger)
                                            .text_color(cx.theme().danger_foreground)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                    })
                                    .on_click(|_, window, cx| {
                                        cx.stop_propagation();
                                        window.remove_window();
                                    })
                                    .child(solar_icon(
                                        "solar/close-square-bold.svg",
                                        px(15.),
                                        cx.theme().foreground,
                                    )),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_flex()
                            .w(px(210.))
                            .h_full()
                            .flex_shrink_0()
                            .p_4()
                            .gap_2()
                            .bg(cx.theme().sidebar)
                            .border_r_1()
                            .border_color(border)
                            .child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(muted)
                                    .child("MENU"),
                            )
                            .children(
                                [
                                    (Page::Home, "Play", "solar/play-bold.svg"),
                                    (Page::Companion, "Companion", "solar/user-rounded-bold.svg"),
                                    (Page::Settings, "Settings", "solar/settings-bold.svg"),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(index, (target, label, icon_path))| {
                                    let active = page == target;
                                    let icon_color = if active {
                                        cx.theme().primary_foreground
                                    } else {
                                        muted
                                    };
                                    let btn = Button::new(("nav", index))
                                        .w_full()
                                        .justify_start()
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .gap_2p5()
                                                .items_center()
                                                .justify_start()
                                                .child(solar_icon(icon_path, px(15.), icon_color))
                                                .child(label),
                                        );
                                    if active {
                                        btn.primary()
                                    } else {
                                        btn.ghost()
                                    }
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.page != target {
                                            this.page = target;
                                            this.page_transition_id =
                                                this.page_transition_id.wrapping_add(1);
                                            cx.notify();
                                        }
                                    }))
                                }),
                            )
                            .child(div().flex_1())
                            .child(div().h(px(1.)).w_full().bg(border))
                            .child(
                                h_flex()
                                    .px_2()
                                    .gap_2()
                                    .items_center()
                                    .text_xs()
                                    .text_color(muted)
                                    .child({
                                        let dot = div()
                                            .size(px(7.))
                                            .rounded_full()
                                            .bg(if state.connected > 0 {
                                                cx.theme().green
                                            } else {
                                                muted
                                            });
                                        if state.connected == 0 {
                                            dot.with_animation(
                                                "server-wait-dot",
                                                Animation::new(Duration::from_millis(1200))
                                                    .repeat()
                                                    .with_easing(pulsating_between(0.35, 1.0)),
                                                |dot, delta| dot.opacity(delta),
                                            )
                                            .into_any_element()
                                        } else {
                                            dot.into_any_element()
                                        }
                                    })
                                    .child(if state.connected > 0 {
                                        "Connected to server"
                                    } else {
                                        "Waiting for server"
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("content")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .overflow_x_hidden()
                            .p_6()
                            .gap_4()
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .px_4()
                                    .py_2()
                                    .rounded_lg()
                                    .bg(cx.theme().secondary)
                                    .border_1()
                                    .border_color(border)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_sm()
                                            .text_color(cx.theme().foreground)
                                            .child(format!("Status: {}", self.status)),
                                    )
                                    .child(if self.talking {
                                        div()
                                            .child(danger_tag("Listening…"))
                                            .with_animation(
                                                "talking-pulse",
                                                Animation::new(Duration::from_millis(900))
                                                    .repeat()
                                                    .with_easing(pulsating_between(0.55, 1.0)),
                                                |el, delta| el.opacity(delta),
                                            )
                                            .into_any_element()
                                    } else if self.settings.voice {
                                        success_tag("Voice Ready")
                                            .into_any_element()
                                    } else {
                                        secondary_tag("Click to Talk")
                                            .into_any_element()
                                    }),
                            )
                            .when_some(self.available_update.clone(), |content, info| {
                                content.child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .gap_3()
                                        .px_4()
                                        .py_2()
                                        .rounded_lg()
                                        .bg(cx.theme().secondary)
                                        .border_1()
                                        .border_color(cx.theme().primary)
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_sm()
                                                .text_color(cx.theme().foreground)
                                                .child(format!(
                                                    "New version {} is available (current: v{}).",
                                                    info.tag, CURRENT_VERSION
                                                )),
                                        )
                                        .child(
                                            Button::new("banner-install-update")
                                                .label(if self.installing_update {
                                                    "Updating…".to_string()
                                                } else {
                                                    format!("Update to {}", info.tag)
                                                })
                                                .small()
                                                .primary()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.install_update(cx)
                                                })),
                                        ),
                                )
                            })
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap_4()
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_2xl()
                                                    .font_weight(FontWeight::BOLD)
                                                    .child(title),
                                            )
                                            .child(div().text_sm().text_color(muted).child(subtitle)),
                                    )
                            .when(page == Page::Home, |content| {
                                let ai_collapsed = state.ready && !self.show_ai_setup;
                                let ai_summary = match self.settings.backend {
                                    Backend::Groq => format!("Groq • {}", self.settings.groq_model),
                                    Backend::Ollama => format!("Ollama • {}", self.settings.ollama_model),
                                };
                                if state.connected > 0 {
                                    content
                                        .child(self.render_server_card(&state, cx))
                                        .child(
                                            card(cx)
                                                .child(section("Voice Commands", cx))
                                                .child(div().w_full().min_w_0().text_sm().text_color(muted).child(format!("Hold '{ptt_key}' in-game or use 'Click to Talk'. Try: \"Follow me\", \"Defend me\", \"Give me 10 cobblestone\", or \"What are you carrying?\""))),
                                        )
                                        .when(ai_collapsed, |c| {
                                            c.child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .p_4()
                                                    .rounded_lg()
                                                    .border_1()
                                                    .border_color(border)
                                                    .bg(cx.theme().group_box)
                                                    .child(
                                                        h_flex()
                                                            .gap_2()
                                                            .items_center()
                                                            .child(success_tag("AI Ready"))
                                                            .child(div().text_sm().text_color(muted).child(ai_summary.clone())),
                                                    )
                                                    .child(
                                                        Button::new("toggle-ai")
                                                            .label("Edit AI")
                                                            .outline()
                                                            .small()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.show_ai_setup = true;
                                                                cx.notify();
                                                            })),
                                                    ),
                                            )
                                        })
                                        .when(!ai_collapsed, |c| c.child(self.render_provider_card(cx)))
                                } else {
                                    content
                                        .when(ai_collapsed, |c| {
                                            c.child(
                                                h_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .p_4()
                                                    .rounded_lg()
                                                    .border_1()
                                                    .border_color(border)
                                                    .bg(cx.theme().group_box)
                                                    .child(
                                                        h_flex()
                                                            .gap_2()
                                                            .items_center()
                                                            .child(success_tag("AI Ready"))
                                                            .child(div().text_sm().text_color(muted).child(ai_summary.clone())),
                                                    )
                                                    .child(
                                                        Button::new("toggle-ai")
                                                            .label("Edit AI")
                                                            .outline()
                                                            .small()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.show_ai_setup = true;
                                                                cx.notify();
                                                            })),
                                                    ),
                                            )
                                        })
                                        .when(!ai_collapsed, |c| c.child(self.render_provider_card(cx)))
                                        .child(self.render_server_card(&state, cx))
                                }
                            })
                            .when(page == Page::Companion, |content| {
                                content.child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap_5()
                                        .items_start()
                                        .child(div().flex_1().min_w_0().child(companion_preview(
                                            self.resolved_companion_skin_path(),
                                            self.companion_name.read(cx).value().to_string(),
                                            cx,
                                        )))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_4()
                                                .child(
                                                    card(cx)
                                                        .child(section("Companion Name & Skin", cx))
                                                        .child(Input::new(&self.companion_name))
                                                        .child(
                                                            h_flex()
                                                                .gap_2()
                                                                .items_center()
                                                                .child(div().flex_1().child(Input::new(&self.skin_username)))
                                                                .child(
                                                                    Button::new("fetch-mc-skin")
                                                                        .label(if self.signing_skin {
                                                                            "Updating…"
                                                                        } else {
                                                                            "Use Player Skin"
                                                                        })
                                                                        .small()
                                                                        .outline()
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.fetch_username_skin(cx);
                                                                        })),
                                                                ),
                                                        )
                                                        .child(
                                                            h_flex()
                                                                .gap_2()
                                                                .flex_wrap()
                                                                .child(
                                                                    Button::new("browse-skin")
                                                                        .label("Browse PNG...")
                                                                        .small()
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.browse_companion_skin(cx);
                                                                        })),
                                                                )
                                                                .child(
                                                                    Button::new("reset-skin")
                                                                        .label("Reset to Default")
                                                                        .small()
                                                                        .ghost()
                                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                                            this.reset_companion_skin(cx);
                                                                        })),
                                                                ),
                                                        )
                                                        .child(div().text_xs().text_color(muted).child("Browse a 64x64 Minecraft skin PNG, load any player's skin, or click Save changes to update live."))
                                                        .child(
                                                            h_flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .pt_2()
                                                                .child(
                                                                    v_flex()
                                                                        .gap_1()
                                                                        .child(div().text_sm().child("Open-Arms Hug Walk"))
                                                                        .child(div().text_xs().text_color(muted).child("Player bot runs with zombie-style open arms (keeps your skin). Also /companion hug.")),
                                                                )
                                                                .child(
                                                                    Switch::new("hug-arms")
                                                                        .checked(self.settings.hug_arms)
                                                                        .on_click(cx.listener(|this, checked, _, cx| {
                                                                            this.settings.hug_arms = *checked;
                                                                            this.save_settings_to_disk();
                                                                            cx.notify();
                                                                        })),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    Button::new("save-companion")
                                                        .label("Save changes")
                                                        .primary()
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.save_companion(window, cx)
                                                        })),
                                                ),
                                        ),
                                )
                            })
                            .when(page == Page::Settings, |content| {
                                content
                                    .child(
                                        card(cx)
                                            .child(section("Voice & Microphone", cx))
                                            .child(
                                                h_flex()
                                                    .gap_6()
                                                    .flex_wrap()
                                                    .child(
                                                        Switch::new("voice")
                                                            .checked(self.settings.voice)
                                                            .label("Push-to-talk")
                                                            .on_click(cx.listener(|this, checked, _, cx| {
                                                                this.settings.voice = *checked;
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .child(
                                                        Switch::new("speak")
                                                            .checked(self.settings.speak)
                                                            .label("Speak replies")
                                                            .on_click(cx.listener(|this, checked, _, cx| {
                                                                this.settings.speak = *checked;
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .child(
                                                        Switch::new("auto-connect")
                                                            .checked(self.settings.auto_connect_server)
                                                            .label("Auto-connect server")
                                                            .on_click(cx.listener(|this, checked, _, cx| {
                                                                this.settings.auto_connect_server = *checked;
                                                                this.save_settings_to_disk();
                                                                cx.notify();
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .flex_wrap()
                                                    .child(
                                                        button("refresh", "Refresh mics", false)
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.microphones = audio::microphones();
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .child(
                                                        button("test-mic", "Test mic", false)
                                                            .on_click(cx.listener(|this, _, _, cx| {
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
                                                            })),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .flex_wrap()
                                                    .child(
                                                        button(
                                                            "mic-default",
                                                            "System microphone",
                                                            self.settings.microphone.is_none(),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.settings.microphone = None;
                                                            cx.notify();
                                                        })),
                                                    )
                                                    .children(self.microphones.iter().enumerate().map(|(index, mic)| {
                                                        let name = mic.clone();
                                                        button(
                                                            ("mic", index),
                                                            name.clone(),
                                                            self.settings.microphone.as_ref() == Some(mic),
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.settings.microphone = Some(name.clone());
                                                            cx.notify();
                                                        }))
                                                    })),
                                            )
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_3()
                                                    .text_sm()
                                                    .child("Push-to-talk key")
                                                    .child(div().w(px(75.)).child(Input::new(&self.keybind))),
                                            )
                                            .child(
                                                Button::new("save-voice")
                                                    .label("Save & Test Settings")
                                                    .primary()
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.save_test(window, cx)
                                                    })),
                                            ),
                                    )
                                    .child(self.render_horizon_card(cx))
                                    .child(
                                        card(cx)
                                            .child(section("Updates", cx))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_3()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .text_color(cx.theme().foreground)
                                                            .child(format!(
                                                                "Installed version: v{CURRENT_VERSION}"
                                                            )),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap_2()
                                                            .child(
                                                                button(
                                                                    "check-updates",
                                                                    if self.checking_update {
                                                                        "Checking…"
                                                                    } else {
                                                                        "Check for updates"
                                                                    },
                                                                    false,
                                                                )
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.check_updates(true, cx)
                                                                    },
                                                                )),
                                                            )
                                                            .when_some(
                                                                self.available_update.clone(),
                                                                |row, info| {
                                                                    row.child(
                                                                        Button::new(
                                                                            "settings-install-update",
                                                                        )
                                                                        .label(
                                                                            if self
                                                                                .installing_update
                                                                            {
                                                                                "Updating…"
                                                                                    .to_string()
                                                                            } else {
                                                                                format!(
                                                                                    "Update to {}",
                                                                                    info.tag
                                                                                )
                                                                            },
                                                                        )
                                                                        .small()
                                                                        .primary()
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.install_update(
                                                                                    cx,
                                                                                )
                                                                            },
                                                                        )),
                                                                    )
                                                                },
                                                            ),
                                                    ),
                                            )
                                            .when_some(
                                                self.update_status.clone(),
                                                |card_el, msg| {
                                                    card_el.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted)
                                                            .child(msg),
                                                    )
                                                },
                                            ),
                                    )
                            })
                            .with_animation(
                                ("page-transition", self.page_transition_id),
                                Animation::new(Duration::from_millis(220))
                                    .with_easing(ease_out_quint()),
                                |el, delta| {
                                    el.opacity(delta)
                                        .mt(px((1.0 - delta) * 10.0))
                                },
                            ),
                        ),
                    ),
            )
    }
}

fn companion_preview(skin_path: Option<PathBuf>, name: String, cx: &App) -> Div {
    let is_custom = skin_path.is_some();
    let skin_image = match skin_path {
        Some(path) => img(path),
        None => img("companion/default-preview.png"),
    }
    .w(px(160.))
    .h(px(320.))
    .object_fit(ObjectFit::Contain);

    div()
        .w_full()
        .min_w_0()
        .h(px(440.))
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
        .p_4()
        .flex()
        .flex_col()
        .items_center()
        .justify_between()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(success_tag("LIVE PREVIEW"))
                .child(secondary_tag(if is_custom {
                    "Custom PNG"
                } else {
                    "Default Skin"
                })),
        )
        .child(
            div()
                .flex_1()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .child(skin_image),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground)
                .child(name),
        )
}

fn server_list_row(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    address: impl Into<String>,
    wss: Option<String>,
    ping: Option<ServerPing>,
    source: &'static str,
    is_wss: bool,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let address = address.into();
    let addr_line = match wss {
        Some(url) => format!("{address}  →  {url}"),
        None => address,
    };
    let motd = ping
        .as_ref()
        .map(|p| p.description.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let players = ping.as_ref().map(|p| format!("{}/{}", p.online, p.max));
    let icon_path = ping.and_then(|p| p.icon_path);
    let border_color = if selected {
        cx.theme().primary
    } else {
        cx.theme().border
    };
    let bg = if selected {
        cx.theme().secondary
    } else {
        cx.theme().background
    };
    h_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2p5()
        .rounded_lg()
        .border_1()
        .border_color(border_color)
        .bg(bg)
        .cursor_pointer()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_3()
                .child(match icon_path {
                    Some(path) => img(path)
                        .w(px(36.))
                        .h(px(36.))
                        .rounded_sm()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                    None => div()
                        .w(px(36.))
                        .h(px(36.))
                        .rounded_sm()
                        .bg(cx.theme().secondary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(solar_icon(
                            "solar/server-bold.svg",
                            px(20.),
                            if selected {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            },
                        ))
                        .into_any_element(),
                })
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child(name.into()),
                        )
                        .when_some(motd, |col, text| {
                            col.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().foreground)
                                    .child(text),
                            )
                        })
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(addr_line),
                        ),
                ),
        )
        .child(
            h_flex()
                .items_center()
                .gap_1p5()
                .when_some(players, |row, count| row.child(secondary_tag(count)))
                .child(if is_wss {
                    success_tag("WSS")
                } else {
                    secondary_tag("TCP")
                })
                .child(secondary_tag(source))
                .when(selected, |row| row.child(info_tag("Selected"))),
        )
}

fn button(id: impl Into<ElementId>, title: impl Into<SharedString>, selected: bool) -> Button {
    let btn = Button::new(id).label(title).small();
    if selected {
        btn.primary()
    } else {
        btn.outline()
    }
}

fn success_tag(label: impl Into<SharedString>) -> Tag {
    Tag::success()
        .small()
        .bg(rgb(0x166534))
        .border_color(rgb(0x22c55e))
        .text_color(rgb(0xffffff))
        .child(label.into())
}

fn info_tag(label: impl Into<SharedString>) -> Tag {
    Tag::info()
        .small()
        .bg(rgb(0x1e40af))
        .border_color(rgb(0x3b82f6))
        .text_color(rgb(0xffffff))
        .child(label.into())
}

fn warning_tag(label: impl Into<SharedString>) -> Tag {
    Tag::warning()
        .small()
        .bg(rgb(0x92400e))
        .border_color(rgb(0xf59e0b))
        .text_color(rgb(0xffffff))
        .child(label.into())
}

fn danger_tag(label: impl Into<SharedString>) -> Tag {
    Tag::danger()
        .small()
        .bg(rgb(0x991b1b))
        .border_color(rgb(0xef4444))
        .text_color(rgb(0xffffff))
        .child(label.into())
}

fn secondary_tag(label: impl Into<SharedString>) -> Tag {
    Tag::secondary()
        .small()
        .bg(rgb(0x334155))
        .border_color(rgb(0x64748b))
        .text_color(rgb(0xf8fafc))
        .child(label.into())
}

fn badge(label: &'static str, active: bool) -> Tag {
    if active {
        success_tag(label)
    } else {
        secondary_tag(label)
    }
}

fn render_minecraft_skin_preview(png_bytes: &[u8]) -> Option<Vec<u8>> {
    use image::{ImageFormat, Rgba, RgbaImage, imageops};

    let src = image::load_from_memory_with_format(png_bytes, ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (sw, sh) = src.dimensions();
    if sw < 64 || sh < 32 {
        return None;
    }

    let mut canvas = RgbaImage::from_pixel(16, 32, Rgba([0, 0, 0, 0]));
    let mut blit = |sx: u32, sy: u32, dx: u32, dy: u32, w: u32, h: u32| {
        if sx + w > sw || sy + h > sh {
            return;
        }
        for py in 0..h {
            for px_i in 0..w {
                let top = *src.get_pixel(sx + px_i, sy + py);
                if top[3] == 0 {
                    continue;
                }
                let dst = canvas.get_pixel_mut(dx + px_i, dy + py);
                if top[3] == 255 || dst[3] == 0 {
                    *dst = top;
                } else {
                    let a = top[3] as f32 / 255.0;
                    let inv = 1.0 - a;
                    dst[0] = (top[0] as f32 * a + dst[0] as f32 * inv).round() as u8;
                    dst[1] = (top[1] as f32 * a + dst[1] as f32 * inv).round() as u8;
                    dst[2] = (top[2] as f32 * a + dst[2] as f32 * inv).round() as u8;
                    dst[3] = 255;
                }
            }
        }
    };

    // Base body parts (front-facing).
    blit(8, 8, 4, 0, 8, 8); // Head
    blit(20, 20, 4, 8, 8, 12); // Torso
    blit(44, 20, 0, 8, 4, 12); // Right Arm
    blit(4, 20, 4, 20, 4, 12); // Right Leg
    if sh >= 64 {
        blit(36, 52, 12, 8, 4, 12); // Left Arm
        blit(20, 52, 8, 20, 4, 12); // Left Leg
    } else {
        // Legacy 64x32 skin: mirror right arm/leg.
        blit(44, 20, 12, 8, 4, 12);
        blit(4, 20, 8, 20, 4, 12);
    }

    // Overlay layers (hat, jacket, sleeves, pants).
    blit(40, 8, 4, 0, 8, 8); // Hat
    if sh >= 64 {
        blit(20, 36, 4, 8, 8, 12); // Jacket
        blit(44, 36, 0, 8, 4, 12); // Right Sleeve
        blit(52, 52, 12, 8, 4, 12); // Left Sleeve
        blit(4, 36, 4, 20, 4, 12); // Right Pant
        blit(4, 52, 8, 20, 4, 12); // Left Pant
    }

    let scaled = imageops::resize(&canvas, 192, 384, imageops::FilterType::Nearest);
    let mut out = std::io::Cursor::new(Vec::new());
    scaled.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn solar_icon(path: &'static str, size: Pixels, color: impl Into<Hsla>) -> Svg {
    svg()
        .path(path)
        .size(size)
        .flex_shrink_0()
        .text_color(color.into())
}

fn card(cx: &App) -> Div {
    div()
        .w_full()
        .min_w_0()
        .overflow_x_hidden()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
}
