//! Motor central: une Joy-Con en jugadores, genera los dispositivos virtuales,
//! el modo mouse, el panel de atajos, la vibración, los LEDs y las pruebas.

use crate::bt::BtCmd;
use crate::config::{self, Action, Config, DeviceCfg, ShortcutCfg, LedEffect, LedMode, MouseMode, MouseSource, PlayMode, Role, StickAction};
use crate::model::*;
use crate::vdev::{self, PadState, VGamepad, VKeyboard, VMouse};
use crossbeam_channel::Receiver;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SamplerKind {
    Drift,
    Range,
    CalCenter,
    CalRange,
    GyroBias,
}

impl SamplerKind {
    fn duration(self) -> Duration {
        Duration::from_millis(match self {
            SamplerKind::Drift => 3000,
            SamplerKind::Range => 6000,
            SamplerKind::CalCenter => 1500,
            SamplerKind::CalRange => 6000,
            SamplerKind::GyroBias => 2000,
        })
    }
    fn label(self) -> &'static str {
        match self {
            SamplerKind::Drift => "Suelta el stick: midiendo drift…",
            SamplerKind::Range => "Gira el stick en círculos completos…",
            SamplerKind::CalCenter => "No toques el stick: midiendo el centro…",
            SamplerKind::CalRange => "Gira el stick por todo el borde, varias vueltas…",
            SamplerKind::GyroBias => "Deja el Joy-Con quieto sobre la mesa…",
        }
    }
}

#[derive(Debug, Clone)]
pub enum UiCmd {
    ConfigChanged(String),
    GlobalChanged,
    PlayModeChanged,
    Split(DevId),
    Pair(DevId, DevId),
    SwapPlayers(usize, usize),
    TestRumble(DevId, f32, f32, u32),
    TestLed(DevId, u8),
    ResetTest(DevId),
    Sampler(DevId, SamplerKind),
    ToggleMouse(DevId),
    Disconnect(DevId),
    Forget(String),
}

pub enum EngineMsg {
    Connected {
        info: DeviceInfo,
        out: UnboundedSender<CtrlOut>,
    },
    Input {
        id: DevId,
        state: InputState,
        surface: bool,
    },
    Disconnected {
        id: DevId,
        reason: String,
    },
    Ui(UiCmd),
    /// El Joy-Con 2 guardó esta PC como anfitrión.
    HostPaired(String),
    Log(String),
}

struct Sampler {
    kind: SamplerKind,
    start: Instant,
    pts: Vec<[f32; 2]>,
    gyro: Vec<[f32; 3]>,
}

struct Ctrl {
    info: DeviceInfo,
    dc: DeviceCfg,
    /// Copia barata de los atajos (se rehace al cambiar la configuración).
    sc: Arc<ShortcutCfg>,
    out: UnboundedSender<CtrlOut>,
    st: InputState,
    prev: u32,
    surface: bool,
    mouse_manual: bool,
    mouse_active: bool,
    hold_start: Option<Instant>,
    hold_fired: bool,
    split_start: Option<Instant>,
    last_frame: Instant,
    /// Segundos entre los dos últimos reportes.
    dt: f32,
    gap: f32,
    rate_n: u32,
    rate_t: Instant,
    stick_out: [f32; 2],
    test: TestView,
    last_release: [Option<Instant>; 22],
    sampler: Option<Sampler>,
    led_shown: u8,
    /// Hasta cuándo se respeta un patrón de prueba de LEDs.
    led_test: Option<Instant>,
    connected_at: Instant,
    held: Vec<(Btn, Action)>,
    /// Botón de mouse que se mantiene pulsado mientras se orbita.
    orbit: Option<u8>,
    arrows: [bool; 4],
    acc: [f32; 2],
    scroll_acc: [f32; 2],
    mouse_btns: u8,
    low_bat_warned: bool,
    last_view: Instant,
}

impl Ctrl {
    /// ¿Hay algo que mover con el stick en el próximo tick?
    fn wants_stick(&self) -> bool {
        let active = match self.dc.role {
            Role::Gamepad => self.mouse_active,
            Role::Shortcuts => matches!(self.sc.stick, StickAction::Scroll | StickAction::MouseMove | StickAction::Orbit),
        };
        active && (self.stick_out != [0.0, 0.0] || self.orbit.is_some())
    }

    fn rumble(&self, lo: f32, hi: f32, ms: u32, master: f32) {
        let k = self.dc.rumble.intensity * master;
        let _ = self.out.send(CtrlOut::Rumble { lo: (lo * k).min(1.0), hi: (hi * k).min(1.0), ms });
    }
}

struct Slot {
    player: usize,
    kind: SlotKind,
    keys: Vec<String>,
    pad: Option<VGamepad>,
    /// Se quedó sin ningún Joy-Con: el control virtual espera un rato por si vuelve.
    orphan: Option<Instant>,
}

/// Tiempo que un control virtual sobrevive a la desconexión, para que el juego no lo pierda.
const ORPHAN_GRACE: Duration = Duration::from_secs(45);

pub struct Engine {
    rx: Receiver<EngineMsg>,
    cfg: Arc<RwLock<Config>>,
    shared: Arc<RwLock<Shared>>,
    bt: UnboundedSender<BtCmd>,
    repaint: Arc<Mutex<Option<eframe::egui::Context>>>,
    hide_flag: Arc<AtomicBool>,
    ctrls: HashMap<DevId, Ctrl>,
    slots: Vec<Slot>,
    mouse: Option<VMouse>,
    kbd: Option<VKeyboard>,
    global: config::Global,
    save_at: Option<Instant>,
    uinput_warned: bool,
    last_sampler_pub: Instant,
    last_stick: Instant,
    last_pad_try: Instant,
}

pub struct EngineHandles {
    pub cfg: Arc<RwLock<Config>>,
    pub shared: Arc<RwLock<Shared>>,
    pub bt: UnboundedSender<BtCmd>,
    pub repaint: Arc<Mutex<Option<eframe::egui::Context>>>,
    pub hide_flag: Arc<AtomicBool>,
}

impl Engine {
    pub fn new(rx: Receiver<EngineMsg>, h: EngineHandles) -> Self {
        let global = h.cfg.read().global.clone();
        Self {
            rx,
            cfg: h.cfg,
            shared: h.shared,
            bt: h.bt,
            repaint: h.repaint,
            hide_flag: h.hide_flag,
            ctrls: HashMap::new(),
            slots: Vec::new(),
            mouse: None,
            kbd: None,
            global,
            save_at: None,
            uinput_warned: false,
            last_sampler_pub: Instant::now(),
            last_stick: Instant::now(),
            last_pad_try: Instant::now(),
        }
    }

    pub fn run(mut self) {
        let mut last_tick = Instant::now();
        loop {
            // Sin controles no hay nada que hacer: casi no se despierta el procesador.
            let period = if self.ctrls.is_empty() { Duration::from_millis(500) } else { Duration::from_millis(8) };
            let wait = period.saturating_sub(last_tick.elapsed());
            match self.rx.recv_timeout(wait) {
                Ok(msg) => {
                    self.handle(msg);
                    // Con tope, para que una ráfaga no deje sin turno al resto.
                    for m in self.rx.clone().try_iter().take(256) {
                        self.handle(m);
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
            if last_tick.elapsed() >= period {
                last_tick = Instant::now();
                self.tick();
            }
        }
    }

    fn log(&self, m: impl Into<String>) {
        self.shared.write().log(m);
        self.request_repaint(true);
    }

    fn request_repaint(&self, force: bool) {
        if let Some(ctx) = self.repaint.lock().as_ref() {
            if force {
                ctx.request_repaint();
            } else if self.shared.read().ui_live {
                // Agrupa repintados: como máximo ~30 cuadros por segundo por datos en vivo.
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }
    }

    fn schedule_save(&mut self) {
        self.save_at = Some(Instant::now() + Duration::from_millis(800));
    }

    fn handle(&mut self, msg: EngineMsg) {
        match msg {
            EngineMsg::Connected { info, out } => self.on_connected(info, out),
            EngineMsg::Input { id, state, surface } => self.on_input(id, state, surface),
            EngineMsg::Disconnected { id, reason } => self.on_disconnected(id, reason),
            EngineMsg::Log(m) => self.log(m),
            EngineMsg::HostPaired(key) => self.on_host_paired(key),
            EngineMsg::Ui(cmd) => self.on_ui(cmd),
        }
    }

    // ------------------------------------------------------------------ conexión

    fn on_connected(&mut self, info: DeviceInfo, out: UnboundedSender<CtrlOut>) {
        let dc = {
            let mut cfg = self.cfg.write();
            let e = cfg
                .devices
                .entry(info.key.clone())
                .or_insert_with(|| DeviceCfg::new(info.gen, info.side));
            e.gen = info.gen;
            e.side = info.side;
            e.clone()
        };
        self.schedule_save();
        let now = Instant::now();
        let ctrl = Ctrl {
            sc: Arc::new(dc.shortcuts.clone()),
            dc,
            out,
            st: InputState::default(),
            prev: 0,
            surface: false,
            mouse_manual: false,
            mouse_active: false,
            hold_start: None,
            hold_fired: false,
            split_start: None,
            last_frame: now,
            dt: 0.015,
            gap: 0.0,
            rate_n: 0,
            rate_t: now,
            stick_out: [0.0; 2],
            test: TestView::default(),
            last_release: [None; 22],
            sampler: None,
            led_shown: 0xff,
            led_test: None,
            connected_at: now,
            held: Vec::new(),
            orbit: None,
            arrows: [false; 4],
            acc: [0.0; 2],
            scroll_acc: [0.0; 2],
            mouse_btns: 0,
            low_bat_warned: false,
            last_view: now,
            info: info.clone(),
        };
        let id = info.id;
        if ctrl.dc.rumble.on_connect {
            ctrl.rumble(0.7, 0.5, 140, self.global.rumble_master);
        }
        self.ctrls.insert(id, ctrl);
        if self.ctrls[&id].dc.role == Role::Gamepad {
            self.assign(id);
        }
        self.log(format!(
            "Conectado: {} [{}]{}",
            info.model(),
            info.key,
            info.firmware.as_ref().map(|f| format!(" firmware {f}")).unwrap_or_default()
        ));
        self.publish_device(id, true);
        self.publish_slots();
    }

    fn on_disconnected(&mut self, id: DevId, reason: String) {
        self.release_all(id);
        let Some(c) = self.ctrls.remove(&id) else { return };
        // El control virtual se queda en reposo (nada pulsado) esperando a que vuelva.
        for s in self.slots.iter_mut() {
            if !slot_has(&s.kind, id) {
                continue;
            }
            if let SlotKind::Pair { left, right } = &mut s.kind {
                for x in [left, right] {
                    if *x == Some(id) {
                        *x = None;
                    }
                }
            }
            if !matches!(s.kind, SlotKind::Pair { left: Some(_), .. } | SlotKind::Pair { right: Some(_), .. }) {
                s.orphan = Some(Instant::now());
            }
            if let Some(p) = s.pad.as_mut() {
                p.update(build_pad(&s.kind, &self.ctrls, self.global.positional_layout));
            }
        }
        self.shared.write().devices.remove(&id);
        self.log(format!("Desconectado: {} ({reason})", c.info.model()));
        self.publish_slots();
    }

    fn on_host_paired(&mut self, key: String) {
        let host = self.shared.read().adapter.address.clone();
        if let Some(d) = self.cfg.write().devices.get_mut(&key) {
            d.paired_host = host.clone();
        }
        if let Some(c) = self.ctrls.values_mut().find(|c| c.info.key == key) {
            c.dc.paired_host = host;
        }
        self.schedule_save();
        self.log(format!("{key}: vinculado a esta PC; debería llamarla al pulsar cualquier botón"));
    }

    /// Suelta todo lo que este Joy-Con tenga pulsado en el mouse y el teclado virtuales.
    fn release_all(&mut self, id: DevId) {
        let Some(c) = self.ctrls.get_mut(&id) else { return };
        let held = std::mem::take(&mut c.held);
        let orbit = c.orbit.take();
        let arrows = std::mem::take(&mut c.arrows);
        let btns = std::mem::take(&mut c.mouse_btns);
        for (_, a) in &held {
            self.action(a, false);
        }
        if let Some(m) = self.mouse.as_mut() {
            if let Some(b) = orbit {
                m.button(b, false);
            }
            for b in (0..8).filter(|b| btns & (1 << b) != 0) {
                m.button(b + 1, false);
            }
        }
        if let Some(k) = self.kbd.as_mut() {
            for (i, _) in arrows.iter().enumerate().filter(|(_, on)| **on) {
                k.keys(&[ARROWS[i]], false);
            }
        }
    }

    // ------------------------------------------------------------------ jugadores

    fn free_player(&self) -> usize {
        (1..=8).find(|p| !self.slots.iter().any(|s| s.player == *p)).unwrap_or(9)
    }

    fn new_slot(&mut self, kind: SlotKind, keys: Vec<String>) -> usize {
        let player = self.free_player();
        let pad = match VGamepad::new(player, self.global.pad_type) {
            Ok(p) => Some(p),
            Err(e) => {
                if !self.uinput_warned {
                    self.uinput_warned = true;
                    self.log(format!(
                        "No se pudo crear el control virtual ({e}). Ve a «Sistema» > «Configurar todo» (permiso de /dev/uinput)."
                    ));
                }
                None
            }
        };
        self.slots.push(Slot { player, kind, keys, pad, orphan: None });
        self.slots.sort_by_key(|s| s.player);
        self.slots.iter().position(|s| s.player == player).unwrap()
    }

    fn assign(&mut self, id: DevId) {
        let (key, side) = {
            let c = &self.ctrls[&id];
            (c.info.key.clone(), c.info.side)
        };
        // 1) Volver a su jugador anterior si sigue existiendo.
        for s in self.slots.iter_mut().filter(|s| s.keys.contains(&key)) {
            let free = match &mut s.kind {
                SlotKind::Pair { left, right } => {
                    let pos = if side == Side::Left { left } else { right };
                    pos.is_none().then(|| *pos = Some(id)).is_some()
                }
                SlotKind::Single(x) => s.orphan.is_some().then(|| *x = id).is_some(),
            };
            if free {
                s.orphan = None;
                let p = s.player;
                self.after_assign(id, p);
                return;
            }
        }
        // 2) Completar un par al que le falte este lado.
        if self.global.play_mode == PlayMode::AutoPair {
            for s in self.slots.iter_mut() {
                if let SlotKind::Pair { left, right } = &mut s.kind {
                    let (mine, other) = if side == Side::Left { (left, right) } else { (right, left) };
                    if mine.is_none() && other.is_some() {
                        *mine = Some(id);
                        s.keys.retain(|k| k != &key);
                        s.keys.push(key.clone());
                        let p = s.player;
                        self.after_assign(id, p);
                        return;
                    }
                }
            }
        }
        // 3) Jugador nuevo.
        let kind = match self.global.play_mode {
            PlayMode::AutoPair => match side {
                Side::Left => SlotKind::Pair { left: Some(id), right: None },
                Side::Right => SlotKind::Pair { left: None, right: Some(id) },
            },
            PlayMode::Independent => SlotKind::Single(id),
        };
        let idx = self.new_slot(kind, vec![key]);
        let p = self.slots[idx].player;
        self.after_assign(id, p);
    }

    fn after_assign(&mut self, id: DevId, _player: usize) {
        if let Some(c) = self.ctrls.get_mut(&id) {
            c.led_shown = 0xff;
            if c.dc.rumble.on_player_change && c.connected_at.elapsed() > Duration::from_secs(1) {
                c.rumble(0.5, 0.4, 90, self.global.rumble_master);
            }
        }
    }

    fn remove_from_slots(&mut self, id: DevId) {
        for s in self.slots.iter_mut() {
            match &mut s.kind {
                SlotKind::Pair { left, right } => {
                    if *left == Some(id) {
                        *left = None;
                    }
                    if *right == Some(id) {
                        *right = None;
                    }
                }
                SlotKind::Single(x) => {
                    if *x == id {
                        s.keys.clear();
                    }
                }
            }
        }
        self.slots.retain(|s| match &s.kind {
            SlotKind::Pair { left, right } => left.is_some() || right.is_some(),
            SlotKind::Single(x) => *x != id,
        });
    }

    fn player_of(&self, id: DevId) -> Option<usize> {
        self.slots.iter().find(|s| slot_has(&s.kind, id)).map(|s| s.player)
    }

    fn split(&mut self, id: DevId) {
        let key = self.ctrls.get(&id).map(|c| c.info.key.clone());
        let Some(key) = key else { return };
        self.remove_from_slots(id);
        for s in self.slots.iter_mut() {
            s.keys.retain(|k| k != &key);
        }
        self.new_slot(SlotKind::Single(id), vec![key]);
        self.after_assign(id, 0);
        self.log("Joy-Con separado: ahora es un jugador independiente (horizontal)");
        self.publish_slots();
    }

    fn pair(&mut self, a: DevId, b: DevId) {
        let (Some(ca), Some(cb)) = (self.ctrls.get(&a), self.ctrls.get(&b)) else { return };
        if ca.info.side == cb.info.side {
            self.log("Para unir se necesita un Joy-Con izquierdo y uno derecho");
            return;
        }
        let (l, r) = if ca.info.side == Side::Left { (a, b) } else { (b, a) };
        let keys = vec![ca.info.key.clone(), cb.info.key.clone()];
        self.remove_from_slots(a);
        self.remove_from_slots(b);
        for s in self.slots.iter_mut() {
            s.keys.retain(|k| !keys.contains(k));
        }
        self.new_slot(SlotKind::Pair { left: Some(l), right: Some(r) }, keys);
        self.after_assign(l, 0);
        self.after_assign(r, 0);
        self.log("Joy-Con unidos en un solo control");
        self.publish_slots();
    }

    fn relayout(&mut self) {
        self.slots.clear();
        let mut ids: Vec<DevId> = self
            .ctrls
            .iter()
            .filter(|(_, c)| c.dc.role == Role::Gamepad)
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        for id in ids {
            self.assign(id);
        }
        self.publish_slots();
    }

    // ------------------------------------------------------------------ entrada

    fn on_input(&mut self, id: DevId, st: InputState, surface: bool) {
        let master = self.global.rumble_master;
        let gestures = self.global.gestures;
        let mut toggled_mouse = None;
        let mut want_split = false;
        {
            let Some(c) = self.ctrls.get_mut(&id) else { return };
            let now = Instant::now();
            let dt = now.duration_since(c.last_frame).as_secs_f32();
            c.gap = c.gap.max(dt);
            c.dt = dt.min(0.05);
            c.last_frame = now;
            c.prev = c.st.buttons;
            c.st = st;
            c.surface = surface;

            // Frecuencia de reportes
            c.rate_n += 1;
            if c.rate_t.elapsed() >= Duration::from_secs(1) {
                c.test.rate_hz = c.rate_n as f32 / c.rate_t.elapsed().as_secs_f32();
                c.test.gap_ms = std::mem::take(&mut c.gap) * 1000.0;
                c.rate_n = 0;
                c.rate_t = now;
            }
            // Conteo de pulsaciones y rebotes
            let changed = c.st.buttons ^ c.prev;
            if changed != 0 {
                for (i, b) in Btn::ALL.iter().enumerate() {
                    if changed & b.bit() != 0 {
                        if pressed(c.st.buttons, *b) {
                            c.test.press_counts[i] += 1;
                            if let Some(t) = c.last_release[i] {
                                if t.elapsed() < Duration::from_millis(25) {
                                    c.test.chatter[i] += 1;
                                }
                            }
                        } else {
                            c.last_release[i] = Some(now);
                        }
                    }
                }
            }
            // Trazo del stick y alcance por sector
            let s = c.st.stick;
            if c.test.trail.back().map(|p| (p[0] - s[0]).abs() + (p[1] - s[1]).abs() > 0.004).unwrap_or(true) {
                c.test.trail.push_back(s);
                if c.test.trail.len() > 90 {
                    c.test.trail.pop_front();
                }
            }
            let r = (s[0] * s[0] + s[1] * s[1]).sqrt();
            if r > 0.3 {
                let ang = s[1].atan2(s[0]);
                let sec = (((ang + std::f32::consts::PI) / std::f32::consts::TAU) * 32.0) as usize % 32;
                if r > c.test.sector_max[sec] {
                    c.test.sector_max[sec] = r;
                }
            }
            if let Some(sm) = c.sampler.as_mut() {
                sm.pts.push(s);
                sm.gyro.push(c.st.gyro);
            }

            c.stick_out = c.dc.calib.apply(c.st.stick);

            // Alternar modo mouse manteniendo Captura (L) / C o HOME (R).
            let toggle_btn = match (c.info.side, c.info.gen) {
                (Side::Left, _) => Btn::Capture,
                (Side::Right, Gen::Jc2) => Btn::C,
                (Side::Right, Gen::Jc1) => Btn::Home,
            };
            let no_mouse = c.dc.shortcuts.no_mouse;
            if !no_mouse && (c.dc.mouse.mode == MouseMode::Manual
                || (c.dc.mouse.mode == MouseMode::Auto && !(c.info.gen == Gen::Jc2 && c.dc.mouse.source == MouseSource::Optical)))
            {
                if pressed(c.st.buttons, toggle_btn) {
                    let t = *c.hold_start.get_or_insert(now);
                    if !c.hold_fired && t.elapsed() >= Duration::from_millis(700) {
                        c.hold_fired = true;
                        c.mouse_manual = !c.mouse_manual;
                        toggled_mouse = Some(c.mouse_manual);
                    }
                } else {
                    c.hold_start = None;
                    c.hold_fired = false;
                }
            }
            let was = c.mouse_active;
            c.mouse_active = c.dc.role == Role::Gamepad
                && !no_mouse
                && match c.dc.mouse.mode {
                    MouseMode::Off => false,
                    MouseMode::Always => true,
                    MouseMode::Manual => c.mouse_manual,
                    MouseMode::Auto => {
                        if c.info.gen == Gen::Jc2 && c.dc.mouse.source == MouseSource::Optical {
                            c.surface
                        } else {
                            c.mouse_manual
                        }
                    }
                };
            if was != c.mouse_active {
                if c.dc.rumble.on_mode_change {
                    c.rumble(0.45, 0.6, 70, master);
                }
                if toggled_mouse.is_none() {
                    toggled_mouse = Some(c.mouse_active);
                }
            }

            // Gesto SL+SR (0.6 s) para separar del par
            if gestures && c.dc.role == Role::Gamepad && pressed(c.st.buttons, Btn::SL) && pressed(c.st.buttons, Btn::SR) {
                let t = *c.split_start.get_or_insert(now);
                if t.elapsed() >= Duration::from_millis(600) {
                    c.split_start = Some(now + Duration::from_secs(3600));
                    want_split = true;
                }
            } else {
                c.split_start = None;
            }

        }
        if let Some(on) = toggled_mouse {
            let m = self.ctrls[&id].info.model();
            self.log(format!("{m}: modo mouse {}", if on { "activado" } else { "desactivado" }));
        }

        let role = self.ctrls[&id].dc.role;
        match role {
            Role::Gamepad => {
                if self.ctrls[&id].mouse_active {
                    self.mouse_output(id);
                } else {
                    self.release_mouse_buttons(id);
                }
                if want_split {
                    let in_full_pair = self.slots.iter().any(|s| {
                        matches!(s.kind, SlotKind::Pair { left: Some(l), right: Some(r) } if l == id || r == id)
                    });
                    if in_full_pair {
                        self.split(id);
                    }
                }
                if gestures {
                    self.check_join_gesture(id);
                }
                self.update_slot_of(id);
            }
            Role::Shortcuts => self.shortcut_output(id),
        }
        self.low_battery_check(id);
        self.publish_device(id, false);
    }

    fn check_join_gesture(&mut self, id: DevId) {
        // L en un Joy-Con izquierdo independiente + R en un derecho independiente > unir.
        let me = &self.ctrls[&id];
        let my_btn = if me.info.side == Side::Left { Btn::L } else { Btn::R };
        if !pressed(me.st.buttons, my_btn) || pressed(me.prev, my_btn) {
            return;
        }
        let is_single = |x: DevId, slots: &Vec<Slot>| slots.iter().any(|s| matches!(s.kind, SlotKind::Single(y) if y == x));
        if !is_single(id, &self.slots) {
            return;
        }
        let other = self.ctrls.iter().find(|(oid, c)| {
            **oid != id
                && c.info.side != me.info.side
                && pressed(c.st.buttons, if c.info.side == Side::Left { Btn::L } else { Btn::R })
                && is_single(**oid, &self.slots)
        });
        if let Some((oid, _)) = other {
            let oid = *oid;
            self.pair(id, oid);
        }
    }

    fn effective(c: &Ctrl) -> (u32, [f32; 2]) {
        if c.mouse_active {
            let mask = Btn::L.bit() | Btn::R.bit() | Btn::ZL.bit() | Btn::ZR.bit() | Btn::LStick.bit() | Btn::RStick.bit();
            (c.st.buttons & !mask, [0.0, 0.0])
        } else {
            (c.st.buttons, c.stick_out)
        }
    }

    fn update_slot_of(&mut self, id: DevId) {
        let Some(i) = self.slots.iter().position(|s| slot_has(&s.kind, id)) else { return };
        let state = build_pad(&self.slots[i].kind, &self.ctrls, self.global.positional_layout);
        if let Some(p) = self.slots[i].pad.as_mut() {
            p.update(state);
        }
    }

    fn ensure_mouse(&mut self) -> bool {
        if self.mouse.is_none() {
            match VMouse::new() {
                Ok(m) => self.mouse = Some(m),
                Err(e) => {
                    if !self.uinput_warned {
                        self.uinput_warned = true;
                        self.log(format!("No se pudo crear el mouse virtual: {e}"));
                    }
                    return false;
                }
            }
        }
        true
    }

    fn ensure_kbd(&mut self) -> bool {
        if self.kbd.is_none() {
            match VKeyboard::new() {
                Ok(k) => self.kbd = Some(k),
                Err(e) => {
                    if !self.uinput_warned {
                        self.uinput_warned = true;
                        self.log(format!("No se pudo crear el teclado virtual: {e}"));
                    }
                    return false;
                }
            }
        }
        true
    }

    fn release_mouse_buttons(&mut self, id: DevId) {
        let held = self.ctrls.get(&id).map(|c| c.mouse_btns).unwrap_or(0);
        if held == 0 {
            return;
        }
        if let Some(m) = self.mouse.as_mut() {
            for b in 0..8 {
                if held & (1 << b) != 0 {
                    m.button(b + 1, false);
                }
            }
        }
        if let Some(c) = self.ctrls.get_mut(&id) {
            c.mouse_btns = 0;
        }
    }

    /// Joy-Con como mouse: sensor óptico, giroscopio o stick.
    fn mouse_output(&mut self, id: DevId) {
        if !self.ensure_mouse() {
            return;
        }
        let Some(c) = self.ctrls.get_mut(&id) else { return };
        let m = self.mouse.as_mut().unwrap();
        let cfg = &c.dc.mouse;
        let dt = c.dt;
        let (mut dx, mut dy) = match cfg.source {
            MouseSource::Optical if c.st.has_optical => (c.st.optical[0] as f32 * cfg.sensitivity, c.st.optical[1] as f32 * cfg.sensitivity),
            MouseSource::Gyro | MouseSource::Optical if c.st.has_imu => {
                let g = c.st.gyro;
                let b = c.dc.gyro_bias;
                let k = 22.0 * cfg.sensitivity * dt;
                (-(g[2] - b[2]) * k, -(g[0] - b[0]) * k)
            }
            // El stick se procesa a ritmo fijo en `stick_motion`.
            _ => (0.0, 0.0),
        };
        if cfg.invert_x {
            dx = -dx;
        }
        if cfg.invert_y {
            dy = -dy;
        }
        let (ix, iy) = step(&mut c.acc, [dx, dy]);
        m.motion(ix, iy);

        // Botones: L/R = clic izquierdo, ZL/ZR = derecho, stick = central
        let (b1, b2) = if cfg.swap_buttons { (2u8, 1u8) } else { (1u8, 2u8) };
        let want = [
            (b1, pressed(c.st.buttons, Btn::L) || pressed(c.st.buttons, Btn::R)),
            (b2, pressed(c.st.buttons, Btn::ZL) || pressed(c.st.buttons, Btn::ZR)),
            (3u8, pressed(c.st.buttons, Btn::LStick) || pressed(c.st.buttons, Btn::RStick)),
        ];
        for (n, on) in want {
            let bit = 1u8 << (n - 1);
            let was = c.mouse_btns & bit != 0;
            if on != was {
                m.button(n, on);
                if on {
                    c.mouse_btns |= bit;
                } else {
                    c.mouse_btns &= !bit;
                }
            }
        }
    }

    /// Todo lo que depende de mantener el stick inclinado (rueda, puntero, orbitar) avanza con el
    /// reloj y no con la llegada de reportes: así va parejo aunque el control no mande cambios.
    fn stick_motion(&mut self) {
        let dt = self.last_stick.elapsed().as_secs_f32().min(0.05);
        self.last_stick = Instant::now();
        let ids: Vec<DevId> = self.ctrls.iter().filter(|(_, c)| c.wants_stick()).map(|(id, _)| *id).collect();
        for id in ids {
            if !self.ensure_mouse() {
                return;
            }
            let (Some(c), Some(m)) = (self.ctrls.get_mut(&id), self.mouse.as_mut()) else { continue };
            let s = c.stick_out;
            let (mut pointer, mut wheel) = (0.0, 0.0);
            let (mut inv, mut inv_scroll) = ([1.0, 1.0], 1.0);
            if c.dc.role == Role::Gamepad {
                let cfg = &c.dc.mouse;
                if cfg.stick_moves_pointer(c.st.has_optical, c.st.has_imu) {
                    pointer = 1100.0 * cfg.sensitivity;
                    inv = [if cfg.invert_x { -1.0 } else { 1.0 }, if cfg.invert_y { -1.0 } else { 1.0 }];
                } else {
                    wheel = 14.0 * cfg.scroll_speed;
                    inv_scroll = if cfg.invert_scroll { -1.0 } else { 1.0 };
                }
            } else {
                match c.sc.stick {
                    StickAction::Scroll => wheel = 14.0 * c.sc.stick_speed,
                    StickAction::MouseMove => pointer = 900.0 * c.sc.stick_speed,
                    StickAction::Orbit => {
                        pointer = 900.0 * c.sc.stick_speed;
                        if s != [0.0, 0.0] && c.orbit.is_none() {
                            c.orbit = Some(c.sc.orbit_button);
                            m.button(c.sc.orbit_button, true);
                        } else if s == [0.0, 0.0] {
                            if let Some(b) = c.orbit.take() {
                                m.button(b, false);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if pointer > 0.0 {
                let (x, y) = step(&mut c.acc, [s[0] * pointer * dt * inv[0], -s[1] * pointer * dt * inv[1]]);
                m.motion(x, y);
            }
            if wheel > 0.0 {
                let dead = |v: f32| if v.abs() > 0.25 { v * wheel * dt * inv_scroll } else { 0.0 };
                let (v, h) = step(&mut c.scroll_acc, [dead(s[1]), dead(s[0])]);
                m.wheel(v, h);
            }
        }
    }

    fn action(&mut self, a: &Action, down: bool) {
        match a {
            Action::None => {}
            Action::Mouse { button } => {
                if self.ensure_mouse() {
                    self.mouse.as_mut().unwrap().button(*button, down);
                }
            }
            Action::Keys { keys } => {
                let codes: Vec<_> = keys.iter().filter_map(|k| vdev::key_from_name(k)).collect();
                if !codes.is_empty() && self.ensure_kbd() {
                    self.kbd.as_mut().unwrap().keys(&codes, down);
                }
            }
        }
    }

    /// Panel de atajos: cada botón dispara un botón de mouse o una combinación de teclas.
    fn shortcut_output(&mut self, id: DevId) {
        let master = self.global.rumble_master;
        let Some(c) = self.ctrls.get(&id) else { return };
        let sc = c.sc.clone();
        let (now, before, stick) = (c.st.buttons, c.prev, c.stick_out);
        if now != before {
            let layer = sc.layer_button.as_deref().and_then(Btn::from_key);
            let layer_on = layer.is_some_and(|b| pressed(now, b));
            for b in Btn::ALL.into_iter().filter(|b| (now ^ before) & b.bit() != 0 && Some(*b) != layer) {
                if !pressed(now, b) {
                    let held = self.ctrls.get_mut(&id).and_then(|c| {
                        let i = c.held.iter().position(|(x, _)| *x == b)?;
                        Some(c.held.remove(i).1)
                    });
                    if let Some(a) = held {
                        self.action(&a, false);
                    }
                    continue;
                }
                let base = sc.bindings.get(b.key());
                let a = if layer_on { sc.layer2.get(b.key()).or(base) } else { base };
                if let Some(a) = a.filter(|a| **a != Action::None).cloned() {
                    self.action(&a, true);
                    if let Some(c) = self.ctrls.get_mut(&id) {
                        if c.dc.rumble.on_button {
                            c.rumble(0.35, 0.8, 25, master);
                        }
                        c.held.push((b, a));
                    }
                }
            }
        }
        if sc.stick == StickAction::Arrows && self.ensure_kbd() {
            let (Some(c), Some(k)) = (self.ctrls.get_mut(&id), self.kbd.as_mut()) else { return };
            // Umbral distinto para soltar, para que no tiemble justo en el límite.
            let on = |v: f32, was: bool| v > if was { 0.4 } else { 0.55 };
            for (i, v) in [stick[1], -stick[1], -stick[0], stick[0]].into_iter().enumerate() {
                let want = on(v, c.arrows[i]);
                if want != c.arrows[i] {
                    c.arrows[i] = want;
                    k.keys(&[ARROWS[i]], want);
                }
            }
        }
        // Joy-Con 2 apoyado: el sensor óptico mueve el puntero también en este modo.
        let optical = self
            .ctrls
            .get(&id)
            .is_some_and(|c| c.surface && c.st.has_optical && !sc.no_mouse && c.st.optical != [0, 0]);
        if optical && self.ensure_mouse() {
            let (Some(c), Some(m)) = (self.ctrls.get_mut(&id), self.mouse.as_mut()) else { return };
            let k = c.dc.mouse.sensitivity;
            let (x, y) = step(&mut c.acc, [c.st.optical[0] as f32 * k, c.st.optical[1] as f32 * k]);
            m.motion(x, y);
        }
    }

    fn low_battery_check(&mut self, id: DevId) {
        let master = self.global.rumble_master;
        let mut warn = None;
        if let Some(c) = self.ctrls.get_mut(&id) {
            if let Some(b) = c.st.battery {
                if b <= 15 && !c.st.charging && !c.low_bat_warned {
                    c.low_bat_warned = true;
                    if c.dc.rumble.low_battery {
                        c.rumble(0.6, 0.3, 300, master);
                    }
                    warn = Some(c.info.model());
                } else if b > 25 {
                    c.low_bat_warned = false;
                }
            }
        }
        if let Some(m) = warn {
            self.log(format!("{m}: batería baja"));
        }
    }

    // ------------------------------------------------------------------ periódico

    fn tick(&mut self) {
        self.stick_motion();
        let before = self.slots.len();
        self.slots.retain(|s| !s.orphan.is_some_and(|t| t.elapsed() > ORPHAN_GRACE));
        if self.slots.len() != before {
            self.publish_slots();
        }
        if self.uinput_warned && self.last_pad_try.elapsed() > Duration::from_secs(2) {
            self.last_pad_try = Instant::now();
            if vdev::uinput_available() {
                self.uinput_warned = false;
                for s in self.slots.iter_mut().filter(|s| s.pad.is_none()) {
                    s.pad = VGamepad::new(s.player, self.global.pad_type).ok();
                }
                self.log("Permiso concedido: controles virtuales creados");
            }
        }
        let master = self.global.rumble_master;
        // Vibración pedida por los juegos
        for i in 0..self.slots.len() {
            let reqs = match self.slots[i].pad.as_mut() {
                Some(p) => p.poll_ff(),
                None => continue,
            };
            for r in reqs {
                match self.slots[i].kind.clone() {
                    SlotKind::Pair { left, right } => {
                        if let Some(c) = left.and_then(|l| self.ctrls.get(&l)) {
                            if c.dc.rumble.from_games {
                                let a = r.strong.max(r.weak * 0.5);
                                c.rumble(a, a * 0.7, r.ms, master);
                            }
                        }
                        if let Some(c) = right.and_then(|x| self.ctrls.get(&x)) {
                            if c.dc.rumble.from_games {
                                let a = r.weak.max(r.strong * 0.5);
                                c.rumble(a * 0.8, a, r.ms, master);
                            }
                        }
                    }
                    SlotKind::Single(x) => {
                        if let Some(c) = self.ctrls.get(&x) {
                            if c.dc.rumble.from_games {
                                c.rumble(r.strong, r.weak.max(r.strong * 0.6), r.ms, master);
                            }
                        }
                    }
                }
            }
        }
        // LEDs
        let ids: Vec<DevId> = self.ctrls.keys().copied().collect();
        for id in ids {
            let player = self.player_of(id);
            let c = self.ctrls.get_mut(&id).unwrap();
            if c.led_test.is_some_and(|t| Instant::now() < t) {
                continue;
            }
            c.led_test = None;
            let pat = led_pattern(c, player);
            if pat != c.led_shown {
                c.led_shown = pat;
                let _ = c.out.send(CtrlOut::Led(pat));
            }
        }
        // Muestreos (calibración y pruebas)
        let done: Vec<DevId> = self
            .ctrls
            .iter()
            .filter(|(_, c)| c.sampler.as_ref().map(|s| s.start.elapsed() >= s.kind.duration()).unwrap_or(false))
            .map(|(id, _)| *id)
            .collect();
        for id in done {
            self.finish_sampler(id);
        }
        let mut any_sampler = false;
        for c in self.ctrls.values_mut() {
            if let Some(s) = &c.sampler {
                any_sampler = true;
                let f = s.start.elapsed().as_secs_f32() / s.kind.duration().as_secs_f32();
                c.test.sampler = Some((s.kind.label().to_string(), f.min(1.0)));
            }
        }
        if any_sampler && self.last_sampler_pub.elapsed() > Duration::from_millis(100) {
            self.last_sampler_pub = Instant::now();
            let ids: Vec<DevId> = self.ctrls.keys().copied().collect();
            for id in ids {
                self.publish_device(id, true);
            }
        }
        if let Some(t) = self.save_at {
            if Instant::now() >= t {
                self.save_at = None;
                config::save(&self.cfg.read());
            }
        }
    }

    fn finish_sampler(&mut self, id: DevId) {
        let Some(c) = self.ctrls.get_mut(&id) else { return };
        let Some(s) = c.sampler.take() else { return };
        c.test.sampler = None;
        let n = s.pts.len().max(1) as f32;
        let mean = s.pts.iter().fold([0.0f32; 2], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n]);
        let cal = c.dc.calib;
        let mut lines = Vec::new();
        let key = c.info.key.clone();
        let mut new_cal: Option<config::StickCalib> = None;
        let mut new_bias = None;
        match s.kind {
            SamplerKind::Drift => {
                let noise = (s.pts.iter().map(|p| (p[0] - mean[0]).powi(2) + (p[1] - mean[1]).powi(2)).sum::<f32>() / n).sqrt();
                let off_hw = (mean[0].powi(2) + mean[1].powi(2)).sqrt();
                let off_user = ((mean[0] - cal.cx).powi(2) + (mean[1] - cal.cy).powi(2)).sqrt();
                let maxdev = s.pts.iter().map(|p| ((p[0] - cal.cx).powi(2) + (p[1] - cal.cy).powi(2)).sqrt()).fold(0.0, f32::max);
                let v = |x: f32, a: f32, b: f32| if x < a { Verdict::Good } else if x < b { Verdict::Warn } else { Verdict::Bad };
                lines.push(("Desvío del centro (fábrica)".into(), format!("{:.1} %", off_hw * 100.0), v(off_hw, 0.04, 0.10)));
                lines.push(("Desvío con tu calibración".into(), format!("{:.1} %", off_user * 100.0), v(off_user, 0.03, 0.08)));
                lines.push(("Ruido en reposo".into(), format!("{:.2} %", noise * 100.0), v(noise, 0.01, 0.03)));
                lines.push(("Desviación máxima".into(), format!("{:.1} %", maxdev * 100.0), v(maxdev, 0.06, 0.14)));
                let dz = (maxdev + 2.0 * noise + 0.02).clamp(0.03, 0.35);
                let veredicto = if maxdev < cal.deadzone {
                    ("Drift con tu zona muerta actual".into(), "No se nota (cubierto)".into(), Verdict::Good)
                } else {
                    ("Drift con tu zona muerta actual".into(), format!("Se nota: sube la zona muerta a {:.0} %", dz * 100.0), Verdict::Bad)
                };
                lines.push(veredicto);
                c.test.last_result = Some(StickTestResult { kind: "Prueba de drift".into(), lines, recommended_deadzone: Some(dz) });
            }
            SamplerKind::Range => {
                let mut sec = [0.0f32; 32];
                for p in &s.pts {
                    let x = p[0] - cal.cx;
                    let y = p[1] - cal.cy;
                    let r = (x * x + y * y).sqrt();
                    let i = (((y.atan2(x) + std::f32::consts::PI) / std::f32::consts::TAU) * 32.0) as usize % 32;
                    sec[i] = sec[i].max(r);
                }
                let covered: Vec<f32> = sec.iter().copied().filter(|r| *r > 0.5).collect();
                let cov = covered.len();
                let avg = covered.iter().sum::<f32>() / cov.max(1) as f32;
                let mn = covered.iter().copied().fold(f32::MAX, f32::min);
                let mx = covered.iter().copied().fold(0.0, f32::max);
                let circ = if cov > 0 { (mx - mn) / avg.max(0.01) } else { 0.0 };
                lines.push(("Cobertura del borde".into(), format!("{cov}/32 sectores"), if cov >= 30 { Verdict::Good } else if cov >= 24 { Verdict::Warn } else { Verdict::Bad }));
                lines.push(("Alcance promedio".into(), format!("{:.0} %", avg * 100.0), if avg >= 0.92 { Verdict::Good } else if avg >= 0.8 { Verdict::Warn } else { Verdict::Bad }));
                lines.push(("Error de circularidad".into(), format!("{:.0} %", circ * 100.0), if circ < 0.12 { Verdict::Good } else if circ < 0.25 { Verdict::Warn } else { Verdict::Bad }));
                if avg < 0.92 && cov >= 24 {
                    lines.push(("Sugerencia".into(), "Calibra el rango para alcanzar el 100 %".into(), Verdict::Info));
                }
                c.test.last_result = Some(StickTestResult { kind: "Prueba de rango".into(), lines, recommended_deadzone: None });
            }
            SamplerKind::CalCenter => {
                let mut nc = cal;
                let dx = mean[0] - nc.cx;
                let dy = mean[1] - nc.cy;
                nc.cx = mean[0];
                nc.cy = mean[1];
                nc.xmin += dx;
                nc.xmax += dx;
                nc.ymin += dy;
                nc.ymax += dy;
                new_cal = Some(nc);
                lines.push(("Centro guardado".into(), format!("X {:+.3}  Y {:+.3}", mean[0], mean[1]), Verdict::Good));
                c.test.last_result = Some(StickTestResult { kind: "Calibración del centro".into(), lines, recommended_deadzone: None });
            }
            SamplerKind::CalRange => {
                let (mut x0, mut x1, mut y0, mut y1) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for p in &s.pts {
                    x0 = x0.min(p[0]);
                    x1 = x1.max(p[0]);
                    y0 = y0.min(p[1]);
                    y1 = y1.max(p[1]);
                }
                if x1 - x0 > 0.8 && y1 - y0 > 0.8 {
                    let mut nc = cal;
                    nc.xmin = x0;
                    nc.xmax = x1;
                    nc.ymin = y0;
                    nc.ymax = y1;
                    new_cal = Some(nc);
                    lines.push(("Rango guardado".into(), format!("X {:.2}..{:.2}  Y {:.2}..{:.2}", x0, x1, y0, y1), Verdict::Good));
                } else {
                    lines.push(("No se guardó".into(), "El stick no recorrió el borde completo; repite girándolo hasta el tope".into(), Verdict::Bad));
                }
                c.test.last_result = Some(StickTestResult { kind: "Calibración del rango".into(), lines, recommended_deadzone: None });
            }
            SamplerKind::GyroBias => {
                let gn = s.gyro.len().max(1) as f32;
                let b = s.gyro.iter().fold([0.0f32; 3], |a, g| [a[0] + g[0] / gn, a[1] + g[1] / gn, a[2] + g[2] / gn]);
                let moving = s.gyro.iter().any(|g| (g[0] - b[0]).abs() > 8.0 || (g[1] - b[1]).abs() > 8.0 || (g[2] - b[2]).abs() > 8.0);
                if moving || s.gyro.is_empty() {
                    lines.push(("No se guardó".into(), "El Joy-Con se movió (o no envía giroscopio)".into(), Verdict::Bad));
                } else {
                    new_bias = Some(b);
                    lines.push(("Giroscopio calibrado".into(), format!("{:+.2} {:+.2} {:+.2} °/s", b[0], b[1], b[2]), Verdict::Good));
                }
                c.test.last_result = Some(StickTestResult { kind: "Calibración del giroscopio".into(), lines, recommended_deadzone: None });
            }
        }
        if let Some(nc) = new_cal {
            c.dc.calib = nc;
        }
        if let Some(b) = new_bias {
            c.dc.gyro_bias = b;
        }
        if new_cal.is_some() || new_bias.is_some() {
            let dc = c.dc.clone();
            self.cfg.write().devices.insert(key, dc);
            self.schedule_save();
        }
        self.publish_device(id, true);
    }

    // ------------------------------------------------------------------ UI

    fn on_ui(&mut self, cmd: UiCmd) {
        match cmd {
            UiCmd::ConfigChanged(key) => {
                let dc = self.cfg.read().devices.get(&key).cloned();
                let mut role_changed = None;
                if let Some(dc) = dc {
                    for (id, c) in self.ctrls.iter_mut() {
                        if c.info.key == key {
                            if c.dc.role != dc.role {
                                role_changed = Some((*id, dc.role));
                            }
                            c.dc = dc.clone();
                            c.sc = Arc::new(dc.shortcuts.clone());
                            c.led_shown = 0xff;
                        }
                    }
                }
                if let Some((id, role)) = role_changed {
                    self.release_all(id);
                    match role {
                        Role::Shortcuts => self.remove_from_slots(id),
                        Role::Gamepad => self.assign(id),
                    }
                    self.publish_slots();
                }
                self.schedule_save();
            }
            UiCmd::GlobalChanged => {
                let g = self.cfg.read().global.clone();
                if g.hide_originals != self.global.hide_originals {
                    self.hide_flag.store(g.hide_originals, Ordering::Relaxed);
                    for c in self.ctrls.values() {
                        if c.info.gen == Gen::Jc1 {
                            let _ = c.out.send(CtrlOut::Grab(g.hide_originals));
                        }
                    }
                }
                let relayout = g.positional_layout != self.global.positional_layout;
                let new_type = g.pad_type != self.global.pad_type;
                self.global = g;
                if new_type {
                    // Primero se quitan todos: así los juegos no ven el viejo y el nuevo a la vez.
                    for s in self.slots.iter_mut() {
                        s.pad = None;
                    }
                    for s in self.slots.iter_mut() {
                        match VGamepad::new(s.player, self.global.pad_type) {
                            Ok(p) => s.pad = Some(p),
                            // El reintento periódico lo vuelve a crear.
                            Err(_) => self.uinput_warned = true,
                        }
                    }
                }
                if relayout || new_type {
                    let ids: Vec<DevId> = self.ctrls.keys().copied().collect();
                    for id in ids {
                        self.update_slot_of(id);
                    }
                }
                self.schedule_save();
            }
            UiCmd::PlayModeChanged => {
                self.global = self.cfg.read().global.clone();
                self.relayout();
                self.schedule_save();
            }
            UiCmd::Split(id) => self.split(id),
            UiCmd::Pair(a, b) => self.pair(a, b),
            UiCmd::SwapPlayers(a, b) => {
                for s in self.slots.iter_mut() {
                    if s.player == a {
                        s.player = b;
                    } else if s.player == b {
                        s.player = a;
                    }
                }
                self.slots.sort_by_key(|s| s.player);
                for c in self.ctrls.values_mut() {
                    c.led_shown = 0xff;
                }
                self.publish_slots();
            }
            UiCmd::TestRumble(id, lo, hi, ms) => {
                if let Some(c) = self.ctrls.get(&id) {
                    c.rumble(lo, hi, ms, self.global.rumble_master);
                }
            }
            UiCmd::TestLed(id, pat) => {
                if let Some(c) = self.ctrls.get_mut(&id) {
                    let _ = c.out.send(CtrlOut::Led(pat));
                    c.led_shown = pat;
                    c.led_test = Some(Instant::now() + Duration::from_secs(2));
                }
            }
            UiCmd::ResetTest(id) => {
                if let Some(c) = self.ctrls.get_mut(&id) {
                    c.test = TestView::default();
                }
                self.publish_device(id, true);
            }
            UiCmd::Sampler(id, kind) => {
                if let Some(c) = self.ctrls.get_mut(&id) {
                    c.sampler = Some(Sampler { kind, start: Instant::now(), pts: Vec::with_capacity(1024), gyro: Vec::new() });
                    c.test.last_result = None;
                }
            }
            UiCmd::ToggleMouse(id) => {
                if let Some(c) = self.ctrls.get_mut(&id) {
                    c.mouse_manual = !c.mouse_manual;
                }
            }
            UiCmd::Disconnect(id) => {
                if let Some(c) = self.ctrls.get(&id) {
                    let _ = c.out.send(CtrlOut::Disconnect);
                    let _ = self.bt.send(BtCmd::Disconnect(c.info.key.clone()));
                }
            }
            UiCmd::Forget(key) => {
                let ids: Vec<DevId> = self.ctrls.iter().filter(|(_, c)| c.info.key == key).map(|(i, _)| *i).collect();
                for id in ids {
                    if let Some(c) = self.ctrls.get(&id) {
                        let _ = c.out.send(CtrlOut::Disconnect);
                    }
                }
                self.cfg.write().devices.remove(&key);
                for s in self.slots.iter_mut() {
                    s.keys.retain(|k| k != &key);
                }
                let _ = self.bt.send(BtCmd::Forget(key));
                config::save(&self.cfg.read());
            }
        }
        self.request_repaint(true);
    }

    // ------------------------------------------------------------------ publicar a la UI

    fn publish_device(&mut self, id: DevId, force: bool) {
        let player = self.player_of(id);
        let Some(c) = self.ctrls.get_mut(&id) else { return };
        if !force {
            // Nadie mira datos en vivo: basta con refrescar la batería para la bandeja.
            let every = if self.shared.read().ui_live { 30 } else { 3000 };
            if c.last_view.elapsed() < Duration::from_millis(every) {
                return;
            }
            // Solo despertar a la interfaz si algo visible cambió (ahorra CPU/GPU con el control quieto).
            let significant = {
                let s = self.shared.read();
                match s.devices.get(&id) {
                    Some(v) => {
                        v.state.buttons != c.st.buttons
                            || (v.state.stick[0] - c.st.stick[0]).abs() > 0.006
                            || (v.state.stick[1] - c.st.stick[1]).abs() > 0.006
                            || v.state.battery != c.st.battery
                            || v.mouse_active != c.mouse_active
                            || v.led != c.led_shown
                            || (c.st.has_imu && (v.state.gyro[0] - c.st.gyro[0]).abs() + (v.state.gyro[2] - c.st.gyro[2]).abs() > 6.0)
                            || c.st.optical != [0, 0]
                            || c.last_view.elapsed() > Duration::from_millis(500)
                    }
                    None => true,
                }
            };
            if !significant {
                return;
            }
        }
        c.last_view = Instant::now();
        let view = DevView {
            info: c.info.clone(),
            state: c.st,
            stick_out: c.stick_out,
            mouse_active: c.mouse_active,
            player,
            led: c.led_shown,
            test: c.test.clone(),
        };
        self.shared.write().devices.insert(id, view);
        self.request_repaint(force);
    }

    fn publish_slots(&mut self) {
        let views: Vec<SlotView> = self
            .slots
            .iter()
            .map(|s| {
                let present: Vec<String> = match &s.kind {
                    SlotKind::Pair { left, right } => [left, right]
                        .iter()
                        .filter_map(|x| x.and_then(|i| self.ctrls.get(&i)).map(|c| c.info.key.clone()))
                        .collect(),
                    SlotKind::Single(i) => self.ctrls.get(i).map(|c| vec![c.info.key.clone()]).unwrap_or_default(),
                };
                SlotView {
                    player: s.player,
                    kind: s.kind.clone(),
                    missing: s.keys.iter().filter(|k| !present.contains(k)).cloned().collect(),
                }
            })
            .collect();
        let ids: Vec<DevId> = self.ctrls.keys().copied().collect();
        self.shared.write().slots = views;
        for id in ids {
            self.publish_device(id, true);
        }
        self.request_repaint(true);
    }
}

const ARROWS: [evdev::KeyCode; 4] =
    [evdev::KeyCode::KEY_UP, evdev::KeyCode::KEY_DOWN, evdev::KeyCode::KEY_LEFT, evdev::KeyCode::KEY_RIGHT];

/// Acumula movimiento fraccionario y devuelve la parte entera.
fn step(acc: &mut [f32; 2], d: [f32; 2]) -> (i32, i32) {
    let mut out = [0; 2];
    for i in 0..2 {
        acc[i] += d[i];
        out[i] = acc[i].trunc() as i32;
        acc[i] -= out[i] as f32;
    }
    (out[0], out[1])
}

fn slot_has(k: &SlotKind, id: DevId) -> bool {
    match k {
        SlotKind::Pair { left, right } => *left == Some(id) || *right == Some(id),
        SlotKind::Single(x) => *x == id,
    }
}

fn axis(v: f32) -> i32 {
    (v.clamp(-1.0, 1.0) * 32767.0) as i32
}

/// Convierte el estado de los Joy-Con del jugador en un estado de control (posiciones de Xbox).
fn build_pad(kind: &SlotKind, ctrls: &HashMap<DevId, Ctrl>, positional: bool) -> PadState {
    use vdev::*;
    let mut p = PadState::default();
    match kind {
        SlotKind::Pair { left, right } => {
            if let Some(c) = left.and_then(|i| ctrls.get(&i)) {
                let (b, s) = Engine::effective(c);
                let on = |x: Btn| pressed(b, x);
                p.hx = on(Btn::Right) as i32 - on(Btn::Left) as i32;
                p.hy = on(Btn::Down) as i32 - on(Btn::Up) as i32;
                p.set(LB, on(Btn::L));
                p.lt = if on(Btn::ZL) { 255 } else { 0 };
                p.set(BACK, on(Btn::Minus));
                p.set(LS, on(Btn::LStick));
                p.set(EXTRA[0], on(Btn::Capture));
                p.set(EXTRA[2], on(Btn::SL));
                p.set(EXTRA[3], on(Btn::SR));
                p.lx = axis(s[0]);
                p.ly = axis(-s[1]);
            }
            if let Some(c) = right.and_then(|i| ctrls.get(&i)) {
                let (b, s) = Engine::effective(c);
                let on = |x: Btn| pressed(b, x);
                if positional {
                    p.set(XA, on(Btn::B));
                    p.set(XB, on(Btn::A));
                    p.set(XX, on(Btn::Y));
                    p.set(XY, on(Btn::X));
                } else {
                    p.set(XA, on(Btn::A));
                    p.set(XB, on(Btn::B));
                    p.set(XX, on(Btn::X));
                    p.set(XY, on(Btn::Y));
                }
                p.set(RB, on(Btn::R));
                p.rt = if on(Btn::ZR) { 255 } else { 0 };
                p.set(START, on(Btn::Plus));
                p.set(GUIDE, on(Btn::Home));
                p.set(RS, on(Btn::RStick));
                p.set(EXTRA[1], on(Btn::C));
                p.set(EXTRA[4], on(Btn::SL));
                p.set(EXTRA[5], on(Btn::SR));
                p.rx = axis(s[0]);
                p.ry = axis(-s[1]);
            }
        }
        SlotKind::Single(id) => {
            if let Some(c) = ctrls.get(id) {
                let (b, s) = Engine::effective(c);
                let on = |x: Btn| pressed(b, x);
                // Joy-Con en horizontal: el stick gira 90° y los botones cambian de posición.
                let (ux, uy) = match c.info.side {
                    Side::Left => (-s[1], s[0]),
                    Side::Right => (s[1], -s[0]),
                };
                p.lx = axis(ux);
                p.ly = axis(-uy);
                p.set(LB, on(Btn::SL));
                p.set(RB, on(Btn::SR));
                match c.info.side {
                    Side::Left => {
                        p.set(XA, on(Btn::Left));
                        p.set(XB, on(Btn::Down));
                        p.set(XY, on(Btn::Right));
                        p.set(XX, on(Btn::Up));
                        p.set(START, on(Btn::Minus));
                        p.set(GUIDE, on(Btn::Capture));
                        p.set(LS, on(Btn::LStick));
                        p.lt = if on(Btn::L) { 255 } else { 0 };
                        p.rt = if on(Btn::ZL) { 255 } else { 0 };
                    }
                    Side::Right => {
                        p.set(XA, on(Btn::A));
                        p.set(XX, on(Btn::B));
                        p.set(XY, on(Btn::Y));
                        p.set(XB, on(Btn::X));
                        p.set(START, on(Btn::Plus));
                        p.set(GUIDE, on(Btn::Home));
                        p.set(LS, on(Btn::RStick));
                        p.set(BACK, on(Btn::C));
                        p.lt = if on(Btn::R) { 255 } else { 0 };
                        p.rt = if on(Btn::ZR) { 255 } else { 0 };
                    }
                }
            }
        }
    }
    p
}

fn led_pattern(c: &Ctrl, player: Option<usize>) -> u8 {
    let cfg = &c.dc.led;
    let now = c.connected_at.elapsed();
    // Animación de conexión: llena las luces en el orden elegido y luego las recorre.
    if cfg.connect_anim && now < Duration::from_millis(1600) {
        let step = (now.as_millis() / 100) as usize;
        let ord = cfg.order;
        return if step < 4 {
            ord[..=step].iter().fold(0u8, |a, i| a | (1 << (i & 3)))
        } else if step < 8 {
            1 << (ord[step - 4] & 3)
        } else if step < 12 {
            1 << (ord[3 - (step - 8)] & 3)
        } else {
            0x0f
        };
    }
    let t = now.as_millis() as u64;
    if cfg.low_battery_blink {
        if let Some(b) = c.st.battery {
            if b <= 15 && !c.st.charging && (t / 400) % 2 == 1 {
                return 0;
            }
        }
    }
    let base = match cfg.mode {
        LedMode::Player => match player {
            Some(p) => cfg.player_pattern(p),
            None => cfg.custom & 0x0f,
        },
        LedMode::Custom => cfg.custom & 0x0f,
        LedMode::Battery => match c.st.battery {
            Some(b) if b > 75 => 0x0f,
            Some(b) if b > 50 => 0x07,
            Some(b) if b > 25 => 0x03,
            Some(_) => 0x01,
            None => 0x09,
        },
        LedMode::Off => 0,
    };
    let period = cfg.blink_ms.max(80) as u64;
    match cfg.effect {
        LedEffect::Fixed => base,
        LedEffect::Blink => {
            if (t / period) % 2 == 0 {
                base
            } else {
                0
            }
        }
        LedEffect::Chase => {
            let lights: Vec<u8> = cfg.order.iter().copied().filter(|i| base == 0 || base & (1 << (i & 3)) != 0).collect();
            if lights.is_empty() {
                0
            } else {
                1 << (lights[((t / period) as usize) % lights.len()] & 3)
            }
        }
    }
}
