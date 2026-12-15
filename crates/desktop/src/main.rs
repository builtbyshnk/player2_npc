#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod audio;
mod bridge;
mod provider;

use bridge::{Shared, State};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{prelude::*, *};
use player2_npc_protocol::{Prompt, data_dir};
use provider::{Backend, Provider, Settings, credential};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const MOD_URL: &str = "https://github.com/builtbyshnk/player2_npc";
const HORIZON_BUILD: &str = "nightly-2026-12-13-7ec3f5b";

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
                        let mut panel =
                            Panel::new(window, cx, shared, directory.ok(), bridge_status);
                        if has_saved_settings && panel.bridge_ok {
                            panel.test_provider(cx);
                        }
                        panel
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
}

enum ResultEvent {
    Provider(u64, Result<(), String>),
    Status(String),
    Instances(Result<Vec<String>, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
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
    model: Entity<InputState>,
    keybind: Entity<InputState>,
    launcher: Entity<InputState>,
    microphones: Vec<String>,
    instances: Vec<String>,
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
    ) -> Self {
        let settings = shared.lock().unwrap().settings.clone();
        let model = if settings.backend == Backend::Groq {
            &settings.groq_model
        } else {
            &settings.ollama_model
        };
        let (sender, results) = mpsc::channel();
        let title = bridge
            .as_ref()
            .err()
            .map(|error| format!("Local mod connection unavailable. {error}"))
            .unwrap_or_else(|| "Choose a provider and test the connection.".into());
        let panel = Self {
            page: Page::Companion,
            shared,
            directory,
            bridge_ok: bridge.is_ok(),
            companion_name: cx.new(|cx| {
                InputState::new(window, cx).default_value(settings.companion_name.clone())
            }),
            groq_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Paste a Groq API key")
                    .masked(true)
            }),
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
            launcher: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(launcher_path().to_string_lossy().into_owned())
            }),
            microphones: audio::microphones(),
            instances: Vec::new(),
            instance: None,
            settings,
            status: title,
            previous_activity: String::new(),
            results,
            sender,
        };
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
                    self.instance = instances.first().cloned();
                    self.instances = instances;
                    self.status = if self.instances.is_empty() {
                        "Select or pin the supported build in Horizon Launcher, then look for instances again."
                    } else {
                        "Select the same instance in the Horizon launcher before installing the mod."
                    }.into();
                }
                ResultEvent::Instances(Err(error)) => self.status = error,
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
            self.groq_key
                .update(cx, |input, cx| input.set_value("", window, cx));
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
                live.generation = live.generation.wrapping_add(1);
                self.status = "Companion settings saved.".into();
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

    fn find_instances(&mut self, cx: &mut Context<Self>) {
        let launcher = self.launcher.read(cx).value().trim().to_string();
        let sender = self.sender.clone();
        self.status = "Finding Horizon instances…".into();
        std::thread::spawn(move || {
            let result = (|| {
                let versions = Command::new(&launcher)
                    .args(["--json", "versions", "--installed"])
                    .output()
                    .map_err(|_| "Set the path to the Horizon Launcher executable.".to_string())?;
                let versions: serde_json::Value = serde_json::from_slice(&versions.stdout)
                    .map_err(|_| "Could not read the launcher's installed builds.")?;
                if !versions["installed"].as_array().is_some_and(|versions| {
                    versions.iter().any(|v| v.as_str() == Some(HORIZON_BUILD))
                }) {
                    return Err(format!(
                        "Install {HORIZON_BUILD} in Horizon Launcher first."
                    ));
                }
                let output = Command::new(launcher)
                    .args(["--json", "instance", "list"])
                    .output()
                    .map_err(|_| "Could not open Horizon Launcher.")?;
                let instances: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout)
                    .map_err(|_| "Could not read Horizon instances.")?;
                let default_version = versions["selected"].as_str();
                Ok(instances
                    .iter()
                    .filter(|instance| {
                        instance["java"].is_null()
                            && instance["version"].as_str().or(default_version)
                                == Some(HORIZON_BUILD)
                    })
                    .filter_map(|instance| instance["name"].as_str().map(str::to_owned))
                    .collect())
            })();
            let _ = sender.send(ResultEvent::Instances(result));
        });
        cx.notify();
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
                .children([(Page::Companion, "Companion"), (Page::Provider, "AI Provider"), (Page::Voice, "Voice"), (Page::Horizon, "Horizon Setup")].into_iter().enumerate().map(|(index, (target, label))| {
                    button(("nav", index), label, page == target).on_click(cx.listener(move |this, _, _, cx| { this.page = target; cx.notify(); }))
                }))
                .child(div().flex_1())
                .child(div().text_sm().text_color(rgb(0xaaa7c2)).child("HORIZON  •  DEDICATED SERVER")))
            .child(div().id("content").flex_1().h_full().overflow_y_scroll().p_6().flex().flex_col().gap_5()
                .child(div().flex().gap_3().text_sm()
                    .child(badge(if self.bridge_ok { "App  •  Running" } else { "App  •  Unavailable" }, self.bridge_ok, green))
                    .child(badge(if state.connected > 0 { "Mod  •  Connected" } else { "Mod  •  Waiting" }, state.connected > 0, green))
                    .child(badge(if state.ready { "AI Provider  •  Ready" } else { "AI Provider  •  Untested" }, state.ready, green)))
                .child(div().h(px(1.)).bg(rgb(0x302b45)))
                .child(div().flex().flex_col().gap_1()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xc084fc)).child(match page { Page::Companion => "Companion", Page::Provider => "Connection", Page::Voice => "Audio", Page::Horizon => "Setup" }))
                    .child(div().text_3xl().font_weight(FontWeight::BOLD).child(title))
                    .child(div().text_sm().text_color(muted).child(subtitle)))
                .when(page == Page::Companion, |content| content.child(div().flex().gap_5().items_start()
                    .child(div().flex_1().child(companion_preview(&self.settings.companion_skin, self.companion_name.read(cx).value().to_string())))
                    .child(div().flex_1().flex().flex_col().gap_4()
            .child(card().child(section("Companion Name"))
                .child(Input::new(&self.companion_name))
                .child(div().flex().gap_2().children([("teal", "Teal"), ("coral", "Coral"), ("violet", "Violet")].into_iter().map(|(skin, label)| {
                    button(skin, label, self.settings.companion_skin == skin).on_click(cx.listener(move |this, _, _, cx| { this.settings.companion_skin = skin.into(); cx.notify(); }))
                })))
                .child(div().text_xs().text_color(muted).child("Saved designs are a desktop preview; in-game customization is not available yet.")))
                        .child(card().child(section("/companion summon"))
                            .child(div().text_sm().text_color(muted).child("Summon your AI companion in Horizon after the mod is connected.")))
                        .child(button("save-companion", "Save changes", true).on_click(cx.listener(|this, _, window, cx| this.save_companion(window, cx)))))))
                .when(page == Page::Horizon, |content| content
            .child(card().child(section("Horizon Launcher"))
                .child(Input::new(&self.launcher))
                .child(div().flex().gap_2()
                    .child(button("find", "Find instances", false).on_click(cx.listener(|this, _, _, cx| this.find_instances(cx))))
                    .child(button("open", "Open launcher and copy mod link", false).on_click(cx.listener(|this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(MOD_URL.to_owned()));
                        let launcher = this.launcher.read(cx).value();
                        this.status = if Command::new(launcher.trim()).spawn().is_ok() { "In Mods, install from the copied GitHub link, review the native trust dialog, and build." } else { "Mod link copied. Open Horizon Launcher and install it from the Mods page." }.into();
                        cx.notify();
                    }))))
                .child(div().flex().flex_wrap().gap_2().children(self.instances.iter().enumerate().map(|(index, instance)| {
                    let name = instance.clone();
                    button(("instance", index), name.clone(), self.instance.as_ref() == Some(instance))
                        .on_click(cx.listener(move |this, _, _, cx| { this.instance = Some(name.clone()); cx.notify(); }))
                }))))
            .child(card().child(section("Connection help"))
                .child(div().text_sm().text_color(muted).child("Mod waiting means the desktop app has not connected to a modded Horizon client. Launch the matching instance and join a dedicated server with the mod installed on both client and server."))
                .child(div().text_sm().text_color(muted).child("Supported build: nightly-2026-12-13-7ec3f5b")))
            .child(card().child(section("In Horizon"))
                .child("/companion summon")
                .child("/companion inventory")
                .child("/companion say Can you give me 10 cobblestone?"))
                )
                .when(page == Page::Provider, |content| content
            .child(card().child(section("Conversation provider"))
                .child(div().flex().gap_2()
                    .child(button("groq", "Groq", self.settings.backend == Backend::Groq).on_click(cx.listener(|this, _, window, cx| this.select_provider(Backend::Groq, window, cx))))
                    .child(button("ollama", "Local Ollama", self.settings.backend == Backend::Ollama).on_click(cx.listener(|this, _, window, cx| this.select_provider(Backend::Ollama, window, cx)))))
                .child(Input::new(&self.model))
                .child(Input::new(&self.groq_key))
                .child(div().text_xs().text_color(muted).child("Groq processes cloud requests. Ollama text runs on this computer.")))
                )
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
                )
                .when(page != Page::Companion, |content| content.child(button("save", "Save and test", true).on_click(cx.listener(|this, _, window, cx| this.save_test(window, cx)))))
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

fn launcher_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        for (base, suffix) in [
            (
                "LOCALAPPDATA",
                "Programs/Horizon Launcher/horizon-launcher.exe",
            ),
            ("USERPROFILE", "Downloads/horizon-launcher.exe"),
        ] {
            if let Some(path) = std::env::var_os(base)
                .map(|base| Path::new(&base).join(suffix))
                .filter(|path| path.is_file())
            {
                return path;
            }
        }
        PathBuf::from("horizon-launcher.exe")
    }
    #[cfg(not(target_os = "windows"))]
    {
        Path::new("horizon-launcher").to_owned()
    }
}
