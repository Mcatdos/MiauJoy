//! Tipos compartidos entre backend, motor e interfaz.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

pub type DevId = u32;

static NEXT_ID: AtomicU32 = AtomicU32::new(1);
pub fn next_dev_id() -> DevId {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Gen {
    /// Joy-Con de Switch 1 (Bluetooth clásico, driver hid-nintendo).
    Jc1,
    /// Joy-Con 2 de Switch 2 (Bluetooth LE, protocolo propio en espacio de usuario).
    Jc2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn letter(self) -> &'static str {
        match self {
            Side::Left => "L",
            Side::Right => "R",
        }
    }
}

pub fn model_name(gen: Gen, side: Side) -> String {
    match gen {
        Gen::Jc1 => format!("Joy-Con ({}) · Switch 1", side.letter()),
        Gen::Jc2 => format!("Joy-Con 2 ({}) · Switch 2", side.letter()),
    }
}

/// Botones unificados para ambas generaciones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Btn {
    A,
    B,
    X,
    Y,
    L,
    R,
    ZL,
    ZR,
    Minus,
    Plus,
    LStick,
    RStick,
    Home,
    Capture,
    C,
    Up,
    Down,
    Left,
    Right,
    SL,
    SR,
    G,
}

impl Btn {
    pub const ALL: [Btn; 22] = [
        Btn::A,
        Btn::B,
        Btn::X,
        Btn::Y,
        Btn::L,
        Btn::R,
        Btn::ZL,
        Btn::ZR,
        Btn::Minus,
        Btn::Plus,
        Btn::LStick,
        Btn::RStick,
        Btn::Home,
        Btn::Capture,
        Btn::C,
        Btn::Up,
        Btn::Down,
        Btn::Left,
        Btn::Right,
        Btn::SL,
        Btn::SR,
        Btn::G,
    ];

    #[inline]
    pub fn bit(self) -> u32 {
        1u32 << (self as u32)
    }

    pub fn label(self) -> &'static str {
        match self {
            Btn::A => "A",
            Btn::B => "B",
            Btn::X => "X",
            Btn::Y => "Y",
            Btn::L => "L",
            Btn::R => "R",
            Btn::ZL => "ZL",
            Btn::ZR => "ZR",
            Btn::Minus => "-",
            Btn::Plus => "+",
            Btn::LStick => "Stick (clic)",
            Btn::RStick => "Stick (clic)",
            Btn::Home => "HOME",
            Btn::Capture => "Captura",
            Btn::C => "C",
            Btn::Up => "Arriba",
            Btn::Down => "Abajo",
            Btn::Left => "Izquierda",
            Btn::Right => "Derecha",
            Btn::SL => "SL",
            Btn::SR => "SR",
            Btn::G => "GL/GR",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Btn::A => "A",
            Btn::B => "B",
            Btn::X => "X",
            Btn::Y => "Y",
            Btn::L => "L",
            Btn::R => "R",
            Btn::ZL => "ZL",
            Btn::ZR => "ZR",
            Btn::Minus => "Minus",
            Btn::Plus => "Plus",
            Btn::LStick => "LStick",
            Btn::RStick => "RStick",
            Btn::Home => "Home",
            Btn::Capture => "Capture",
            Btn::C => "C",
            Btn::Up => "Up",
            Btn::Down => "Down",
            Btn::Left => "Left",
            Btn::Right => "Right",
            Btn::SL => "SL",
            Btn::SR => "SR",
            Btn::G => "G",
        }
    }

    pub fn from_key(s: &str) -> Option<Btn> {
        Btn::ALL.iter().copied().find(|b| b.key() == s)
    }

    /// Botones físicos que tiene cada Joy-Con.
    pub fn for_device(gen: Gen, side: Side) -> Vec<Btn> {
        let mut v = match side {
            Side::Left => vec![
                Btn::Up,
                Btn::Down,
                Btn::Left,
                Btn::Right,
                Btn::L,
                Btn::ZL,
                Btn::Minus,
                Btn::LStick,
                Btn::Capture,
                Btn::SL,
                Btn::SR,
            ],
            Side::Right => vec![
                Btn::A,
                Btn::B,
                Btn::X,
                Btn::Y,
                Btn::R,
                Btn::ZR,
                Btn::Plus,
                Btn::RStick,
                Btn::Home,
                Btn::SL,
                Btn::SR,
            ],
        };
        if gen == Gen::Jc2 && side == Side::Right {
            v.push(Btn::C);
        }
        v
    }
}

#[inline]
pub fn pressed(buttons: u32, b: Btn) -> bool {
    buttons & b.bit() != 0
}

/// Estado de entrada normalizado de un Joy-Con.
#[derive(Clone, Copy, Debug, Default)]
pub struct InputState {
    pub buttons: u32,
    /// Stick normalizado con la calibración de fábrica, -1..1, Y positivo = arriba.
    pub stick: [f32; 2],
    /// Giroscopio en grados/segundo.
    pub gyro: [f32; 3],
    /// Acelerómetro en g.
    pub accel: [f32; 3],
    pub has_imu: bool,
    /// Movimiento del sensor óptico (solo Joy-Con 2) desde el reporte anterior.
    pub optical: [i32; 2],
    /// Valor de "cobertura" del sensor óptico (0xff = levantado).
    pub coveredness: u8,
    pub has_optical: bool,
    pub battery: Option<u8>,
    pub charging: bool,
}

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub id: DevId,
    /// MAC en mayúsculas, identifica al Joy-Con para recordarlo.
    pub key: String,
    pub gen: Gen,
    pub side: Side,
    pub firmware: Option<String>,
}

impl DeviceInfo {
    pub fn model(&self) -> String {
        model_name(self.gen, self.side)
    }
}

/// Órdenes que el motor envía a la sesión de cada control.
#[derive(Clone, Debug)]
pub enum CtrlOut {
    /// Vibración: lo = motor de baja frecuencia, hi = alta; 0..1; duración en ms (0 = detener).
    Rumble { lo: f32, hi: f32, ms: u32 },
    /// Patrón de LEDs de jugador, bits 0..3.
    Led(u8),
    /// Ocultar/mostrar el dispositivo original (solo Joy-Con 1).
    Grab(bool),
    Disconnect,
}

// ---------------------------------------------------------------- vista para la UI

#[derive(Clone, Debug)]
pub struct ScanItem {
    pub address: String,
    pub gen: Gen,
    pub side: Side,
    pub rssi: Option<i16>,
    pub paired: bool,
    pub known: bool,
    pub last_seen: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct TestView {
    pub press_counts: [u32; 22],
    pub chatter: [u32; 22],
    pub trail: VecDeque<[f32; 2]>,
    pub sector_max: [f32; 32],
    pub rate_hz: f32,
    /// Mayor hueco entre dos reportes en el último segundo (ms): lo que se siente como tirón.
    pub gap_ms: f32,
    pub sampler: Option<(String, f32)>,
    pub last_result: Option<StickTestResult>,
}

#[derive(Clone, Debug)]
pub struct StickTestResult {
    pub kind: String,
    pub lines: Vec<(String, String, Verdict)>,
    pub recommended_deadzone: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Good,
    Warn,
    Bad,
    Info,
}

#[derive(Clone, Debug)]
pub struct DevView {
    pub info: DeviceInfo,
    pub state: InputState,
    /// Stick después de la calibración del usuario y la zona muerta.
    pub stick_out: [f32; 2],
    pub mouse_active: bool,
    pub player: Option<usize>,
    pub led: u8,
    pub test: TestView,
}

#[derive(Clone, Debug)]
pub enum SlotKind {
    Pair { left: Option<DevId>, right: Option<DevId> },
    Single(DevId),
}

#[derive(Clone, Debug)]
pub struct SlotView {
    pub player: usize,
    pub kind: SlotKind,
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct AdapterView {
    pub present: bool,
    pub powered: bool,
    pub name: String,
    pub address: String,
    pub error: Option<String>,
    /// Todos los adaptadores del equipo (hci0, hci1…).
    pub all: Vec<String>,
}

#[derive(Default)]
pub struct Shared {
    pub devices: BTreeMap<DevId, DevView>,
    pub scan: Vec<ScanItem>,
    pub scanning: bool,
    pub slots: Vec<SlotView>,
    pub log: VecDeque<String>,
    pub adapter: AdapterView,
    pub setup: Option<crate::setup::SetupReport>,
    pub connecting: Vec<String>,
    /// La página visible muestra datos en vivo (si no, el motor no despierta a la interfaz).
    pub ui_live: bool,
    /// Versión recién descargada, pendiente de reabrir.
    pub updated: Option<String>,
}

impl Shared {
    pub fn log(&mut self, msg: impl Into<String>) {
        let now = chrono_like_now();
        let line = format!("[{now}] {}", msg.into());
        eprintln!("{line}");
        self.log.push_back(line);
        while self.log.len() > 300 {
            self.log.pop_front();
        }
    }
}

/// Hora local HH:MM:SS sin dependencias externas.
pub fn chrono_like_now() -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
    }
}
