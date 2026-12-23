//! Interfaz gráfica (egui con renderizado OpenGL ligero, ideal para gráficas Intel integradas).

mod draw;
pub mod keyboard;
mod pages;

use crate::bt::BtCmd;
use crate::config::{Action, Config, DeviceCfg};
use crate::engine::{EngineMsg, UiCmd};
use crate::model::{Btn, DevId, Gen, Shared, Side};
use crate::AppEvent;
use eframe::egui::{self, Color32, RichText};
use parking_lot::{Mutex, RwLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct UiHandles {
    pub cfg: Arc<RwLock<Config>>,
    pub shared: Arc<RwLock<Shared>>,
    pub engine: crossbeam_channel::Sender<EngineMsg>,
    pub bt: tokio::sync::mpsc::UnboundedSender<BtCmd>,
    pub repaint: Arc<Mutex<Option<egui::Context>>>,
    pub tray_ok: Arc<AtomicBool>,
    /// Reabrir el AppImage al salir (después de actualizar).
    pub restart: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Devices,
    Players,
    Test,
    Calib,
    Leds,
    Rumble,
    Mouse,
    Shortcuts,
    System,
}

impl Page {
    const ALL: [(Page, &'static str, &'static str); 9] = [
        (Page::Devices, "", "Dispositivos"),
        (Page::Players, "", "Jugadores"),
        (Page::Test, "", "Probar"),
        (Page::Calib, "", "Calibrar"),
        (Page::Leds, "", "Luces"),
        (Page::Rumble, "", "Vibración"),
        (Page::Mouse, "", "Modo mouse"),
        (Page::Shortcuts, "", "Atajos"),
        (Page::System, "", "Sistema"),
    ];
}

pub struct EditBinding {
    pub key: String,
    pub btn: Btn,
    pub layer2: bool,
    pub action: Action,
    pub capturing: bool,
}

pub struct App {
    pub h: UiHandles,
    quit: Arc<AtomicBool>,
    app_rx: crossbeam_channel::Receiver<AppEvent>,
    pub page: Page,
    pub sel: Option<String>,
    pub edit: Option<EditBinding>,
    pub setup_job: Option<std::thread::JoinHandle<(Result<String, String>, crate::setup::SetupReport)>>,
    pub setup_msg: Option<(bool, String)>,
    pub autostart: bool,
    pub update_job: Option<std::thread::JoinHandle<Result<crate::update::Outcome, String>>>,
    pub update_msg: Option<(bool, String)>,
    /// El usuario cerró el aviso de primera vez.
    welcome_closed: bool,
}

/// Una entrada de los selectores de Joy-Con.
#[derive(Clone)]
pub struct DevEntry {
    pub key: String,
    pub id: Option<DevId>,
    pub gen: Gen,
    pub side: Side,
    pub label: String,
}

impl App {
    fn new(h: UiHandles, quit: Arc<AtomicBool>, app_rx: crossbeam_channel::Receiver<AppEvent>) -> Self {
        Self {
            h,
            quit,
            app_rx,
            page: Page::Devices,
            sel: None,
            edit: None,
            setup_job: None,
            setup_msg: None,
            autostart: crate::setup::autostart_path().exists(),
            update_job: None,
            update_msg: None,
            welcome_closed: false,
        }
    }

    /// Lanza una tarea que puede pedir contraseña o tardar, sin congelar la ventana.
    pub fn start_job(&mut self, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        self.setup_msg = None;
        self.setup_job = Some(std::thread::spawn(move || (f(), crate::setup::run_checks())));
    }

    fn poll_jobs(&mut self) {
        if self.setup_job.as_ref().is_some_and(|j| j.is_finished()) {
            if let Some(Ok((res, report))) = self.setup_job.take().map(|j| j.join()) {
                self.setup_msg = Some(match res {
                    Ok(m) => (true, m),
                    Err(e) => (false, e),
                });
                self.h.shared.write().setup = Some(report);
            }
        }
        if self.update_job.as_ref().is_some_and(|j| j.is_finished()) {
            if let Some(Ok(res)) = self.update_job.take().map(|j| j.join()) {
                use crate::update::Outcome;
                self.update_msg = Some(match res {
                    Ok(Outcome::UpToDate) => (true, format!("Ya tienes la última versión ({})", env!("CARGO_PKG_VERSION"))),
                    Ok(Outcome::Available(v)) => (true, format!("Hay una versión nueva ({v}) en github.com/Mcatdos/MiauJoy")),
                    Ok(Outcome::Updated(v)) => {
                        let m = format!("Se descargó la versión {v}; reabre para usarla");
                        self.h.shared.write().updated = Some(v);
                        (true, m)
                    }
                    Err(e) => (false, e),
                });
            }
        }
    }

    /// Primera vez: un solo botón que instala la app y deja listo el sistema.
    fn welcome_window(&mut self, ctx: &egui::Context) {
        if self.welcome_closed || self.h.shared.read().devices.keys().next().is_some() {
            return;
        }
        let needs_setup = self.h.shared.read().setup.as_ref().is_some_and(|r| r.needs_fix());
        let needs_install = crate::setup::needs_install();
        let finished = self.setup_msg.as_ref().is_some_and(|m| m.0);
        if !needs_setup && !needs_install && !finished {
            return;
        }
        egui::Window::new("Bienvenido a MiauJoy")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(460.0);
                if finished && !needs_setup {
                    ui.label(RichText::new("Listo. Ya puedes usar tus Joy-Con.").size(16.0));
                    ui.label("Mantén presionado el botón de sincronización del Joy-Con (el pequeño del riel) hasta que las luces corran.");
                    ui.add_space(8.0);
                    if ui.button(RichText::new("Buscar mis Joy-Con").size(15.0)).clicked() {
                        self.welcome_closed = true;
                        self.setup_msg = None;
                        self.page = Page::Devices;
                        self.bt(BtCmd::StartScan);
                    }
                    return;
                }
                ui.label("Falta un solo paso para conectar tus Joy-Con:");
                if needs_install {
                    ui.label("  - Añadir MiauJoy al menú de aplicaciones.");
                }
                if needs_setup {
                    ui.label("  - Preparar el Bluetooth y los permisos (te pedirá tu contraseña una vez).");
                }
                ui.add_space(8.0);
                if self.setup_job.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Preparando…");
                    });
                } else {
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Instalar y dejar todo listo").size(15.0)).clicked() {
                            self.start_job(|| crate::setup::install_all(false));
                        }
                        if ui.button("Ahora no").clicked() {
                            self.welcome_closed = true;
                        }
                    });
                }
                if let Some((false, e)) = &self.setup_msg {
                    ui.colored_label(Color32::from_rgb(255, 120, 100), e);
                }
            });
    }

    pub fn send(&self, c: UiCmd) {
        let _ = self.h.engine.send(EngineMsg::Ui(c));
    }

    pub fn bt(&self, c: BtCmd) {
        let _ = self.h.bt.send(c);
    }

    /// Conectados primero, luego los recordados.
    pub fn entries(&self, connected_only: bool) -> Vec<DevEntry> {
        let s = self.h.shared.read();
        let cfg = self.h.cfg.read();
        let mut v: Vec<DevEntry> = s
            .devices
            .values()
            .map(|d| {
                let nick = cfg.devices.get(&d.info.key).map(|c| c.nickname.clone()).unwrap_or_default();
                DevEntry {
                    key: d.info.key.clone(),
                    id: Some(d.info.id),
                    gen: d.info.gen,
                    side: d.info.side,
                    label: format!(
                        "{}{}{}",
                        d.info.model(),
                        if nick.is_empty() { String::new() } else { format!(" «{nick}»") },
                        d.player.map(|p| format!(" · Jugador {p}")).unwrap_or_default()
                    ),
                }
            })
            .collect();
        if !connected_only {
            for (k, c) in cfg.devices.iter() {
                if v.iter().any(|e| &e.key == k) {
                    continue;
                }
                v.push(DevEntry {
                    key: k.clone(),
                    id: None,
                    gen: c.gen,
                    side: c.side,
                    label: format!("{} (desconectado)", crate::model::model_name(c.gen, c.side)),
                });
            }
        }
        v
    }

    /// Selector de Joy-Con en la parte superior de las páginas por dispositivo.
    pub fn selector(&mut self, ui: &mut egui::Ui, connected_only: bool) -> Option<DevEntry> {
        let list = self.entries(connected_only);
        if list.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("No hay Joy-Con conectados").size(18.0));
                ui.label("Ve a «Dispositivos», mantén presionado el botón de sincronización del Joy-Con y pulsa «Buscar».");
            });
            return None;
        }
        if self.sel.as_ref().map(|k| !list.iter().any(|e| &e.key == k)).unwrap_or(true) {
            self.sel = Some(list[0].key.clone());
        }
        let cur = list.iter().find(|e| Some(&e.key) == self.sel.as_ref()).cloned().unwrap();
        ui.horizontal(|ui| {
            ui.label("Joy-Con:");
            egui::ComboBox::from_id_salt("dev_sel")
                .width(330.0)
                .selected_text(&cur.label)
                .show_ui(ui, |ui| {
                    for e in &list {
                        if ui.selectable_label(Some(&e.key) == self.sel.as_ref(), &e.label).clicked() {
                            self.sel = Some(e.key.clone());
                        }
                    }
                });
            ui.weak(&cur.key);
        });
        ui.separator();
        list.into_iter().find(|e| Some(&e.key) == self.sel.as_ref())
    }

    /// Edita una copia de la configuración del Joy-Con y la aplica si cambió.
    pub fn edit_device(&self, key: &str, f: impl FnOnce(&mut DeviceCfg)) {
        let orig = self.h.cfg.read().devices.get(key).cloned();
        let Some(orig) = orig else { return };
        let mut dc = orig.clone();
        f(&mut dc);
        if dc != orig {
            self.h.cfg.write().devices.insert(key.to_string(), dc);
            self.send(UiCmd::ConfigChanged(key.to_string()));
        }
    }

    pub fn look(&self, key: &str, gen: Gen, side: Side) -> draw::JoyconLook {
        let color = self
            .h
            .cfg
            .read()
            .devices
            .get(key)
            .map(|c| c.color)
            .unwrap_or_else(|| DeviceCfg::new(gen, side).color);
        draw::JoyconLook { gen, side, color }
    }
}

pub fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).size(16.0).strong());
    ui.add_space(2.0);
}

pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(Color32::from_gray(150)));
}

fn setup_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions, FontFamily};
    let mut f = FontDefinitions::empty();
    for (name, bytes) in [
        ("Ubuntu-Light", epaint_default_fonts::UBUNTU_LIGHT),
        ("Hack", epaint_default_fonts::HACK_REGULAR),
    ] {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    let (ubuntu, hack) = ("Ubuntu-Light".to_string(), "Hack".to_string());
    f.families.insert(FontFamily::Proportional, vec![ubuntu.clone(), hack.clone()]);
    f.families.insert(FontFamily::Monospace, vec![hack, ubuntu]);
    ctx.set_fonts(f);
}

fn setup_style(ctx: &egui::Context) {
    setup_fonts(ctx);
    let mut v = egui::Visuals::dark();
    v.selection.bg_fill = Color32::from_rgb(70, 110, 200);
    v.hyperlink_color = Color32::from_rgb(120, 170, 255);
    v.panel_fill = Color32::from_rgb(24, 26, 31);
    v.window_fill = Color32::from_rgb(30, 32, 38);
    v.extreme_bg_color = Color32::from_rgb(16, 17, 20);
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.animation_time = 0.08;
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(ev) = self.app_rx.try_recv() {
            match ev {
                AppEvent::Show => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                AppEvent::Quit => {
                    self.quit.store(true, Ordering::Relaxed);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            let keep = self.h.tray_ok.load(Ordering::Relaxed) && self.h.cfg.read().global.tray;
            if !keep {
                self.quit.store(true, Ordering::Relaxed);
            }
        }

        egui::Panel::left("nav").exact_size(190.0).show(ui, |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("MiauJoy").size(24.0).strong().color(Color32::from_rgb(255, 214, 64)));
            });
            hint(ui, "Joy-Con 2 y Joy-Con en CachyOS");
            ui.add_space(10.0);
            for (p, _icon, name) in Page::ALL {
                let selected = self.page == p;
                let txt = RichText::new(name).size(15.0);
                if ui.add_sized([170.0, 32.0], egui::Button::selectable(selected, txt)).clicked() {
                    self.page = p;
                }
            }
            ui.add_space(14.0);
            ui.separator();
            let s = self.h.shared.read();
            for d in s.devices.values() {
                let bat = d.state.battery.map(|b| format!("{b}%")).unwrap_or_else(|| "–".into());
                let c = match d.state.battery {
                    Some(b) if b <= 15 => Color32::from_rgb(255, 110, 110),
                    _ => Color32::from_gray(190),
                };
                ui.label(
                    RichText::new(format!(
                        "{} {}{} · {}",
                        if d.info.gen == Gen::Jc2 { "JC2" } else { "JC1" },
                        d.info.side.letter(),
                        d.player.map(|p| format!(" J{p}")).unwrap_or_default(),
                        bat
                    ))
                    .color(c)
                    .size(12.0),
                );
            }
            if let Some(v) = &s.updated {
                ui.label(RichText::new(format!("Versión {v} lista")).size(12.0).color(Color32::from_rgb(110, 220, 120)));
                if ui.small_button("Reabrir ahora").clicked() {
                    self.h.restart.store(true, Ordering::Relaxed);
                    self.quit.store(true, Ordering::Relaxed);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            if s.adapter.error.is_some() {
                ui.colored_label(Color32::from_rgb(255, 150, 90), RichText::new("Bluetooth no disponible (ver Sistema)").size(11.0));
            }
        });

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.page {
                Page::Devices => self.page_devices(ui),
                Page::Players => self.page_players(ui),
                Page::Test => self.page_test(ui),
                Page::Calib => self.page_calib(ui),
                Page::Leds => self.page_leds(ui),
                Page::Rumble => self.page_rumble(ui),
                Page::Mouse => self.page_mouse(ui),
                Page::Shortcuts => self.page_shortcuts(ui),
                Page::System => self.page_system(ui),
            });
        });

        self.poll_jobs();
        self.welcome_window(&ctx);
        self.binding_window(&ctx);

        // Repintado periódico solo donde hay datos en vivo o tareas en curso.
        let live = matches!(self.page, Page::Test | Page::Calib | Page::Devices | Page::Players | Page::Leds | Page::Mouse);
        {
            let mut s = self.h.shared.write();
            if s.ui_live != live {
                s.ui_live = live;
            }
        }
        if self.setup_job.is_some() || self.update_job.is_some() || self.h.shared.read().scanning {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if live && !self.h.shared.read().devices.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

pub fn run(h: UiHandles, quit: Arc<AtomicBool>, app_rx: crossbeam_channel::Receiver<AppEvent>) {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("MiauJoy")
            .with_app_id("miaujoy")
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([880.0, 560.0]),
        renderer: eframe::Renderer::Glow,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };
    let repaint = h.repaint.clone();
    let res = eframe::run_native(
        "MiauJoy",
        opts,
        Box::new(move |cc| {
            setup_style(&cc.egui_ctx);
            *repaint.lock() = Some(cc.egui_ctx.clone());
            Ok(Box::new(App::new(h, quit, app_rx)))
        }),
    );
    if let Err(e) = res {
        eprintln!("No se pudo abrir la ventana: {e}");
    }
}

/// Convierte una tecla de egui al nombre evdev (para capturar atajos).
pub fn egui_key_to_evdev(k: egui::Key) -> Option<String> {
    let n = k.name();
    if n.len() == 1 && n.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Some(format!("KEY_{}", n.to_ascii_uppercase()));
    }
    if let Some(num) = n.strip_prefix('F').and_then(|x| x.parse::<u32>().ok()) {
        if (1..=24).contains(&num) {
            return Some(format!("KEY_F{num}"));
        }
    }
    let s = match n {
        "Down" => "KEY_DOWN",
        "Up" => "KEY_UP",
        "Left" => "KEY_LEFT",
        "Right" => "KEY_RIGHT",
        "Escape" => "KEY_ESC",
        "Tab" => "KEY_TAB",
        "Backspace" => "KEY_BACKSPACE",
        "Enter" => "KEY_ENTER",
        "Insert" => "KEY_INSERT",
        "Delete" => "KEY_DELETE",
        "Home" => "KEY_HOME",
        "End" => "KEY_END",
        "PageUp" => "KEY_PAGEUP",
        "PageDown" => "KEY_PAGEDOWN",
        "Space" => "KEY_SPACE",
        "Comma" => "KEY_COMMA",
        "Minus" => "KEY_MINUS",
        "Period" => "KEY_DOT",
        "Equals" | "Plus" => "KEY_EQUAL",
        "Semicolon" => "KEY_SEMICOLON",
        "Slash" => "KEY_SLASH",
        "Backslash" => "KEY_BACKSLASH",
        "OpenBracket" => "KEY_LEFTBRACE",
        "CloseBracket" => "KEY_RIGHTBRACE",
        "Backtick" => "KEY_GRAVE",
        "Quote" => "KEY_APOSTROPHE",
        _ => return None,
    };
    Some(s.to_string())
}

pub const MOUSE_NAMES: [&str; 8] = [
    "Clic izquierdo",
    "Clic derecho",
    "Clic central",
    "Botón 4 (atrás)",
    "Botón 5 (adelante)",
    "Botón 6",
    "Botón 7",
    "Botón 8",
];

pub fn action_text(a: &Action) -> String {
    match a {
        Action::None => "—".into(),
        Action::Mouse { button } => MOUSE_NAMES.get((*button as usize).saturating_sub(1)).unwrap_or(&"Mouse").to_string(),
        Action::Keys { keys } if keys.is_empty() => "—".into(),
        Action::Keys { keys } => keys.iter().map(|k| keyboard::label(k)).collect::<Vec<_>>().join(" + "),
    }
}
