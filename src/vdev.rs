//! Dispositivos virtuales uinput: control (Xbox 360, Switch Pro o Joy-Con), mouse y teclado de atajos.

use crate::config::PadType;
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode as Abs, AttributeSet, BusType, EventSummary, EventType, FFEffectCode,
    FFEffectKind, InputEvent, InputId, KeyCode as K, RelativeAxisCode as Rel, UInputCode,
    UinputAbsSetup,
};
use std::collections::HashMap;
use std::io;
use std::os::fd::AsRawFd;

fn set_nonblocking(fd: i32) {
    unsafe {
        let fl = libc::fcntl(fd, libc::F_GETFL);
        libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK);
    }
}

// Botones al estilo xpad (lo que SDL/Steam esperan de un 045e:028e).
pub const XA: K = K::BTN_SOUTH;
pub const XB: K = K::BTN_EAST;
pub const XX: K = K::BTN_NORTH;
pub const XY: K = K::BTN_WEST;
pub const LB: K = K::BTN_TL;
pub const RB: K = K::BTN_TR;
pub const BACK: K = K::BTN_SELECT;
pub const START: K = K::BTN_START;
pub const GUIDE: K = K::BTN_MODE;
pub const LS: K = K::BTN_THUMBL;
pub const RS: K = K::BTN_THUMBR;
/// Extras: Captura, C, SL/SR izquierdo, SL/SR derecho.
pub const EXTRA: [K; 6] = [
    K::BTN_TRIGGER_HAPPY1,
    K::BTN_TRIGGER_HAPPY2,
    K::BTN_TRIGGER_HAPPY3,
    K::BTN_TRIGGER_HAPPY4,
    K::BTN_TRIGGER_HAPPY5,
    K::BTN_TRIGGER_HAPPY6,
];

pub const PAD_KEYS: [K; 17] = [
    XA, XB, XX, XY, LB, RB, BACK, START, GUIDE, LS, RS, EXTRA[0], EXTRA[1], EXTRA[2], EXTRA[3],
    EXTRA[4], EXTRA[5],
];

const TRIGGER_KEYS: [K; 2] = [K::BTN_TL2, K::BTN_TR2];

// Agarres traseros (kernel 6.17+; SDL 3.4 los lee como paletas). El código existe aunque el
// kernel sea más viejo: uinput acepta cualquiera hasta KEY_MAX.
const GRIP_L: K = K(0x224);
const GRIP_R: K = K(0x225);
const GRIP_L2: K = K(0x226);
const GRIP_R2: K = K(0x227);

/// Nombre, producto, versión y código de cada botón (en el orden de `PAD_KEYS`).
fn identity(t: PadType) -> (&'static str, u16, u16, u16, [K; 17]) {
    let mut keys = PAD_KEYS;
    match t {
        PadType::Xbox360 => ("Gamepad", 0x045e, 0x028e, 0x0110, keys),
        PadType::SwitchPro => {
            // Mismos códigos que hid-nintendo: aquí BTN_NORTH y BTN_WEST sí son arriba e izquierda.
            // Con esta versión, las bases de datos de SDL, Steam y GLFW lo encuentran tal cual.
            keys[2] = K::BTN_WEST;
            keys[3] = K::BTN_NORTH;
            keys[11] = K::BTN_Z; // Captura
            ("Switch Pro", 0x057e, 0x2009, 0x8111, keys)
        }
        PadType::JoyCon => {
            keys[11] = K::KEY_RECORD; // Captura
            keys[13] = GRIP_L;
            keys[14] = GRIP_L2;
            keys[15] = GRIP_R2;
            keys[16] = GRIP_R;
            ("Switch Joy-Con", 0x057e, 0x2008, 0x8111, keys)
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct PadState {
    pub keys: u32, // bit i => PAD_KEYS[i]
    pub lx: i32,
    pub ly: i32,
    pub rx: i32,
    pub ry: i32,
    pub lt: i32,
    pub rt: i32,
    pub hx: i32,
    pub hy: i32,
}

impl PadState {
    pub fn set(&mut self, k: K, on: bool) {
        if let Some(i) = PAD_KEYS.iter().position(|x| *x == k) {
            if on {
                self.keys |= 1 << i;
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FfRequest {
    pub strong: f32,
    pub weak: f32,
    pub ms: u32,
}

pub struct VGamepad {
    dev: VirtualDevice,
    last: PadState,
    codes: [K; 17],
    /// ZL y ZR son botones en los controles de Switch, no ejes.
    digital_triggers: bool,
    effects: HashMap<i16, (u16, u16, u16)>,
    /// Efecto que está sonando, para callarlo si el juego lo borra o se cierra.
    playing: Option<i16>,
}

impl VGamepad {
    pub fn new(player: usize, kind: PadType) -> io::Result<Self> {
        let (label, vendor, product, version, codes) = identity(kind);
        let digital_triggers = kind != PadType::Xbox360;
        let mut keys = AttributeSet::<K>::new();
        for k in codes {
            keys.insert(k);
        }
        if digital_triggers {
            for k in TRIGGER_KEYS {
                keys.insert(k);
            }
        }
        let stick = AbsInfo::new(0, -32768, 32767, 16, 128, 0);
        let trig = AbsInfo::new(0, 0, 255, 0, 0, 0);
        let hat = AbsInfo::new(0, -1, 1, 0, 0, 0);
        let mut ff = AttributeSet::<FFEffectCode>::new();
        ff.insert(FFEffectCode::FF_RUMBLE);
        let name = format!("MiauJoy {label} P{player}");
        let mut dev = VirtualDevice::builder()?
            .name(name.as_str())
            .input_id(InputId::new(BusType::BUS_USB, vendor, product, version))
            .with_keys(&keys)?
            .with_absolute_axis(&UinputAbsSetup::new(Abs::ABS_X, stick))?
            .with_absolute_axis(&UinputAbsSetup::new(Abs::ABS_Y, stick))?
            .with_absolute_axis(&UinputAbsSetup::new(Abs::ABS_RX, stick))?
            .with_absolute_axis(&UinputAbsSetup::new(Abs::ABS_RY, stick))?
            .with_absolute_axis(&UinputAbsSetup::new(Abs::ABS_HAT0X, hat))?
            .with_absolute_axis(&UinputAbsSetup::new(Abs::ABS_HAT0Y, hat))?
            .with_ff(&ff)?
            .with_ff_effects_max(16);
        if !digital_triggers {
            dev = dev
                .with_absolute_axis(&UinputAbsSetup::new(Abs::ABS_Z, trig))?
                .with_absolute_axis(&UinputAbsSetup::new(Abs::ABS_RZ, trig))?;
        }
        let dev = dev.build()?;
        set_nonblocking(dev.as_raw_fd());
        Ok(Self {
            dev,
            last: PadState::default(),
            codes,
            digital_triggers,
            effects: HashMap::new(),
            playing: None,
        })
    }

    pub fn update(&mut self, s: PadState) {
        if s == self.last {
            return;
        }
        let mut ev = Vec::with_capacity(24);
        let changed = s.keys ^ self.last.keys;
        for (i, k) in self.codes.iter().enumerate() {
            if changed & (1 << i) != 0 {
                ev.push(InputEvent::new(EventType::KEY.0, k.0, ((s.keys >> i) & 1) as i32));
            }
        }
        let axes = [
            (Abs::ABS_X, s.lx, self.last.lx),
            (Abs::ABS_Y, s.ly, self.last.ly),
            (Abs::ABS_RX, s.rx, self.last.rx),
            (Abs::ABS_RY, s.ry, self.last.ry),
            (Abs::ABS_HAT0X, s.hx, self.last.hx),
            (Abs::ABS_HAT0Y, s.hy, self.last.hy),
        ];
        for (key, code, v, old) in [
            (TRIGGER_KEYS[0], Abs::ABS_Z, s.lt, self.last.lt),
            (TRIGGER_KEYS[1], Abs::ABS_RZ, s.rt, self.last.rt),
        ] {
            if v == old {
                continue;
            }
            ev.push(if self.digital_triggers {
                InputEvent::new(EventType::KEY.0, key.0, (v > 0) as i32)
            } else {
                InputEvent::new(EventType::ABSOLUTE.0, code.0, v)
            });
        }
        for (code, v, old) in axes {
            if v != old {
                ev.push(InputEvent::new(EventType::ABSOLUTE.0, code.0, v));
            }
        }
        if !ev.is_empty() {
            let _ = self.dev.emit(&ev);
        }
        self.last = s;
    }

    /// Procesa las peticiones de vibración que mandan los juegos.
    pub fn poll_ff(&mut self) -> Vec<FfRequest> {
        let mut out = Vec::new();
        let mut events = Vec::new();
        if let Ok(it) = self.dev.fetch_events() {
            events.extend(it);
        }
        for e in events {
            match e.destructure() {
                EventSummary::UInput(ev, UInputCode::UI_FF_UPLOAD, _) => {
                    if let Ok(mut up) = self.dev.process_ff_upload(ev) {
                        let data = up.effect();
                        if let FFEffectKind::Rumble {
                            strong_magnitude,
                            weak_magnitude,
                        } = data.kind
                        {
                            self.effects.insert(
                                up.effect_id(),
                                (strong_magnitude, weak_magnitude, data.replay.length),
                            );
                        }
                        up.set_retval(0);
                    }
                }
                EventSummary::UInput(ev, UInputCode::UI_FF_ERASE, _) => {
                    if let Ok(mut er) = self.dev.process_ff_erase(ev) {
                        let id = er.effect_id() as i16;
                        self.effects.remove(&id);
                        er.set_retval(0);
                        if self.playing == Some(id) {
                            self.playing = None;
                            out.push(FfRequest { strong: 0.0, weak: 0.0, ms: 0 });
                        }
                    }
                }
                EventSummary::ForceFeedback(_, code, value) => {
                    let id = code.0 as i16;
                    if let Some(&(s, w, len)) = self.effects.get(&id) {
                        self.playing = (value > 0).then_some(id);
                        if value > 0 {
                            out.push(FfRequest {
                                strong: s as f32 / 65535.0,
                                weak: w as f32 / 65535.0,
                                ms: if len == 0 { u32::MAX } else { len as u32 },
                            });
                        } else {
                            out.push(FfRequest {
                                strong: 0.0,
                                weak: 0.0,
                                ms: 0,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// Cuenta cuántos botones de Joy-Con mantienen pulsada cada tecla: si dos la comparten,
/// soltar uno no debe soltarla del otro.
#[derive(Default)]
struct Held(HashMap<u16, u8>);

impl Held {
    /// Devuelve true si el evento debe enviarse de verdad.
    fn change(&mut self, code: u16, down: bool) -> bool {
        let n = self.0.entry(code).or_insert(0);
        if down {
            *n += 1;
            *n == 1
        } else if *n > 0 {
            *n -= 1;
            *n == 0
        } else {
            false
        }
    }
}

pub struct VMouse {
    dev: VirtualDevice,
    held: Held,
}

pub const MOUSE_BTNS: [K; 8] = [
    K::BTN_LEFT,
    K::BTN_RIGHT,
    K::BTN_MIDDLE,
    K::BTN_SIDE,
    K::BTN_EXTRA,
    K::BTN_FORWARD,
    K::BTN_BACK,
    K::BTN_TASK,
];

impl VMouse {
    pub fn new() -> io::Result<Self> {
        let mut keys = AttributeSet::<K>::new();
        for k in MOUSE_BTNS {
            keys.insert(k);
        }
        let mut rel = AttributeSet::<Rel>::new();
        for r in [Rel::REL_X, Rel::REL_Y, Rel::REL_WHEEL, Rel::REL_HWHEEL] {
            rel.insert(r);
        }
        let dev = VirtualDevice::builder()?
            .name("MiauJoy Mouse")
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x1209, 0x4a01, 1))
            .with_keys(&keys)?
            .with_relative_axes(&rel)?
            .build()?;
        Ok(Self { dev, held: Held::default() })
    }

    pub fn motion(&mut self, dx: i32, dy: i32) {
        let mut ev = Vec::with_capacity(2);
        if dx != 0 {
            ev.push(InputEvent::new(EventType::RELATIVE.0, Rel::REL_X.0, dx));
        }
        if dy != 0 {
            ev.push(InputEvent::new(EventType::RELATIVE.0, Rel::REL_Y.0, dy));
        }
        if !ev.is_empty() {
            let _ = self.dev.emit(&ev);
        }
    }

    pub fn wheel(&mut self, v: i32, h: i32) {
        let mut ev = Vec::new();
        if v != 0 {
            ev.push(InputEvent::new(EventType::RELATIVE.0, Rel::REL_WHEEL.0, v));
        }
        if h != 0 {
            ev.push(InputEvent::new(EventType::RELATIVE.0, Rel::REL_HWHEEL.0, h));
        }
        if !ev.is_empty() {
            let _ = self.dev.emit(&ev);
        }
    }

    /// Botón 1..8
    pub fn button(&mut self, n: u8, down: bool) {
        if let Some(k) = MOUSE_BTNS.get((n.max(1) - 1) as usize).filter(|k| self.held.change(k.0, down)) {
            let _ = self.dev.emit(&[InputEvent::new(EventType::KEY.0, k.0, down as i32)]);
        }
    }
}

pub struct VKeyboard {
    dev: VirtualDevice,
    held: Held,
}

impl VKeyboard {
    pub fn new() -> io::Result<Self> {
        let mut keys = AttributeSet::<K>::new();
        // Todas las teclas, sin el rango 0x100–0x15f (BTN_*) para no parecer un mouse/control.
        for code in (1u16..=0xff).chain(0x160u16..=0x2ff) {
            keys.insert(K::new(code));
        }
        let dev = VirtualDevice::builder()?
            .name("MiauJoy Shortcuts Keyboard")
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x1209, 0x4a02, 1))
            .with_keys(&keys)?
            .build()?;
        Ok(Self { dev, held: Held::default() })
    }

    pub fn keys(&mut self, codes: &[K], down: bool) {
        let mut ev: Vec<InputEvent> = codes
            .iter()
            .filter(|c| self.held.change(c.0, down))
            .map(|c| InputEvent::new(EventType::KEY.0, c.0, down as i32))
            .collect();
        if !down {
            ev.reverse();
        }
        if !ev.is_empty() {
            let _ = self.dev.emit(&ev);
        }
    }
}

/// Convierte "KEY_F13" en su código.
pub fn key_from_name(s: &str) -> Option<K> {
    s.parse::<K>().ok()
}

pub fn uinput_available() -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/uinput")
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_have_unique_codes() {
        for t in [PadType::Xbox360, PadType::SwitchPro, PadType::JoyCon] {
            let codes = identity(t).4;
            for (i, a) in codes.iter().enumerate() {
                assert!(!codes[i + 1..].contains(a), "{t:?}: {a:?} repetido");
                assert!(!TRIGGER_KEYS.contains(a), "{t:?}: {a:?} choca con ZL/ZR");
            }
        }
    }

    #[test]
    fn shared_keys() {
        let mut h = Held::default();
        assert!(h.change(29, true)); // Ctrl desde un Joy-Con
        assert!(!h.change(29, true)); // y desde el otro
        assert!(!h.change(29, false)); // al soltar uno sigue pulsado
        assert!(h.change(29, false));
        assert!(!h.change(29, false));
    }
}
