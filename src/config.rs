//! Configuración persistente en ~/.config/miaujoy/config.toml

use crate::model::{Btn, Gen, Side};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub global: Global,
    pub devices: BTreeMap<String, DeviceCfg>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            global: Global::default(),
            devices: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayMode {
    /// Un L y un R se unen como un solo control (como en la consola con ambos Joy-Con).
    AutoPair,
    /// Cada Joy-Con es un jugador distinto, sostenido en horizontal.
    Independent,
}

/// Con qué identidad ven los juegos al control virtual.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PadType {
    /// El más compatible: Steam, juegos nativos y Proton.
    #[default]
    Xbox360,
    /// Pro Controller de Switch por USB, como lo expone hid-nintendo.
    SwitchPro,
    /// Par de Joy-Con (L+R): además pasa SL y SR como botones traseros.
    JoyCon,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Global {
    pub pad_type: PadType,
    pub play_mode: PlayMode,
    /// true: B de Nintendo (abajo) = A de Xbox. false: se respeta la letra.
    pub positional_layout: bool,
    /// Ocultar los dispositivos originales de hid-nintendo (evita entradas duplicadas).
    pub hide_originals: bool,
    pub auto_reconnect: bool,
    pub tray: bool,
    pub start_hidden: bool,
    pub rumble_master: f32,
    /// Vinculación propia de Nintendo (experimental): el Joy-Con 2 guarda la PC como anfitrión.
    pub nintendo_pairing: bool,
    /// Adaptador Bluetooth a usar (vacío = automático).
    pub adapter: String,
    /// Buscar versiones nuevas en GitHub al abrir.
    pub auto_update: bool,
    /// Gestos estilo Switch: SL+SR para separar, L+R para unir.
    pub gestures: bool,
}

impl Default for Global {
    fn default() -> Self {
        Self {
            pad_type: PadType::Xbox360,
            play_mode: PlayMode::AutoPair,
            positional_layout: true,
            hide_originals: true,
            auto_reconnect: true,
            tray: true,
            start_hidden: false,
            rumble_master: 1.0,
            nintendo_pairing: false,
            adapter: String::new(),
            auto_update: true,
            gestures: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StickCalib {
    pub cx: f32,
    pub cy: f32,
    pub xmin: f32,
    pub xmax: f32,
    pub ymin: f32,
    pub ymax: f32,
    pub deadzone: f32,
    pub outer: f32,
    /// 1.0 = lineal, >1 = más preciso cerca del centro.
    pub curve: f32,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Default for StickCalib {
    fn default() -> Self {
        Self {
            cx: 0.0,
            cy: 0.0,
            xmin: -1.0,
            xmax: 1.0,
            ymin: -1.0,
            ymax: 1.0,
            deadzone: 0.08,
            outer: 0.97,
            curve: 1.0,
            invert_x: false,
            invert_y: false,
        }
    }
}

impl StickCalib {
    /// Aplica la calibración del usuario, la zona muerta radial y la curva.
    pub fn apply(&self, raw: [f32; 2]) -> [f32; 2] {
        let mut x = raw[0] - self.cx;
        let mut y = raw[1] - self.cy;
        x = if x >= 0.0 {
            x / (self.xmax - self.cx).max(0.05)
        } else {
            x / (self.cx - self.xmin).max(0.05)
        };
        y = if y >= 0.0 {
            y / (self.ymax - self.cy).max(0.05)
        } else {
            y / (self.cy - self.ymin).max(0.05)
        };
        if self.invert_x {
            x = -x;
        }
        if self.invert_y {
            y = -y;
        }
        let mag = (x * x + y * y).sqrt();
        if mag <= self.deadzone || mag < 1e-6 {
            return [0.0, 0.0];
        }
        let outer = self.outer.clamp(self.deadzone + 0.05, 1.0);
        let mut m = ((mag - self.deadzone) / (outer - self.deadzone)).clamp(0.0, 1.0);
        if (self.curve - 1.0).abs() > 0.01 {
            m = m.powf(self.curve);
        }
        [x / mag * m, y / mag * m]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LedMode {
    Player,
    Custom,
    Battery,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerStyle {
    /// 1, 1-2, 1-2-3, 1-2-3-4 (como Switch)
    Progressive,
    /// Una sola luz en la posición del jugador.
    Position,
    /// Patrón elegido por el usuario para cada jugador.
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LedEffect {
    Fixed,
    Blink,
    /// Recorre las luces en el orden elegido.
    Chase,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LedCfg {
    pub mode: LedMode,
    pub style: PlayerStyle,
    pub player_patterns: [u8; 8],
    pub custom: u8,
    pub effect: LedEffect,
    pub blink_ms: u32,
    /// Animación al conectar, recorriendo las luces en `order`.
    pub connect_anim: bool,
    /// Orden de encendido (índices 0..3 de las luces).
    pub order: [u8; 4],
    pub low_battery_blink: bool,
}

impl Default for LedCfg {
    fn default() -> Self {
        Self {
            mode: LedMode::Player,
            style: PlayerStyle::Progressive,
            player_patterns: [0b0001, 0b0010, 0b0100, 0b1000, 0b1001, 0b0101, 0b1101, 0b0110],
            custom: 0b1001,
            effect: LedEffect::Fixed,
            blink_ms: 500,
            connect_anim: true,
            order: [0, 1, 2, 3],
            low_battery_blink: true,
        }
    }
}

impl LedCfg {
    pub fn player_pattern(&self, player: usize) -> u8 {
        let p = player.saturating_sub(1).min(7);
        match self.style {
            PlayerStyle::Progressive => [0x01, 0x03, 0x07, 0x0f, 0x09, 0x05, 0x0d, 0x06][p],
            PlayerStyle::Position => [0x01, 0x02, 0x04, 0x08, 0x09, 0x05, 0x0d, 0x06][p],
            PlayerStyle::Custom => self.player_patterns[p] & 0x0f,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseMode {
    Off,
    /// Se activa solo al apoyar el Joy-Con 2 sobre una superficie.
    Auto,
    /// Se alterna manteniendo Captura / C / HOME 0.7 s.
    Manual,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseSource {
    Optical,
    Gyro,
    Stick,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MouseCfg {
    pub mode: MouseMode,
    pub source: MouseSource,
    pub sensitivity: f32,
    pub scroll_speed: f32,
    pub invert_x: bool,
    pub invert_y: bool,
    pub invert_scroll: bool,
    pub swap_buttons: bool,
}

impl Default for MouseCfg {
    fn default() -> Self {
        Self {
            mode: MouseMode::Manual,
            source: MouseSource::Optical,
            sensitivity: 1.0,
            scroll_speed: 1.0,
            invert_x: false,
            invert_y: false,
            invert_scroll: false,
            swap_buttons: false,
        }
    }
}

impl MouseCfg {
    /// Si no hay sensor para la fuente elegida, el puntero lo mueve el stick.
    pub fn stick_moves_pointer(&self, has_optical: bool, has_imu: bool) -> bool {
        match self.source {
            MouseSource::Optical => !has_optical && !has_imu,
            MouseSource::Gyro => !has_imu,
            MouseSource::Stick => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RumbleCfg {
    pub intensity: f32,
    pub from_games: bool,
    pub on_connect: bool,
    pub on_mode_change: bool,
    pub on_player_change: bool,
    pub on_button: bool,
    pub low_battery: bool,
}

impl Default for RumbleCfg {
    fn default() -> Self {
        Self {
            intensity: 0.8,
            from_games: true,
            on_connect: true,
            on_mode_change: true,
            on_player_change: true,
            on_button: false,
            low_battery: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Gamepad,
    /// Panel de atajos: los botones se vuelven botones de mouse y teclas.
    Shortcuts,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Action {
    None,
    /// Botón de mouse 1..8 (izq, der, medio, 4, 5, 6, 7, 8).
    Mouse { button: u8 },
    /// Combinación de teclas, p. ej. ["KEY_LEFTCTRL", "KEY_Z"].
    Keys { keys: Vec<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StickAction {
    None,
    Scroll,
    MouseMove,
    /// Mantiene el botón central y mueve el mouse (orbitar en Blender).
    Orbit,
    Arrows,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutCfg {
    pub bindings: BTreeMap<String, Action>,
    pub layer_button: Option<String>,
    pub layer2: BTreeMap<String, Action>,
    pub stick: StickAction,
    pub stick_speed: f32,
    /// Botón de mouse que se mantiene al orbitar con el stick (4 = lateral trasero).
    pub orbit_button: u8,
    /// Apaga por completo el modo mouse de este Joy-Con (sensor óptico, giroscopio y atajo para activarlo).
    pub no_mouse: bool,
}

impl Default for ShortcutCfg {
    fn default() -> Self {
        Self {
            bindings: BTreeMap::new(),
            layer_button: None,
            layer2: BTreeMap::new(),
            stick: StickAction::Scroll,
            stick_speed: 1.0,
            orbit_button: 4,
            no_mouse: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceCfg {
    pub nickname: String,
    pub gen: Gen,
    pub side: Side,
    pub color: [u8; 3],
    pub remember: bool,
    /// Adaptador que este Joy-Con 2 ya guardó como anfitrión (vinculación de Nintendo).
    pub paired_host: String,
    pub role: Role,
    pub calib: StickCalib,
    pub gyro_bias: [f32; 3],
    pub led: LedCfg,
    pub mouse: MouseCfg,
    pub rumble: RumbleCfg,
    pub shortcuts: ShortcutCfg,
}

impl Default for DeviceCfg {
    fn default() -> Self {
        Self::new(Gen::Jc2, Side::Left)
    }
}

impl DeviceCfg {
    pub fn new(gen: Gen, side: Side) -> Self {
        let color = match (gen, side) {
            (Gen::Jc1, Side::Left) => [0, 190, 230],
            (Gen::Jc1, Side::Right) => [255, 75, 75],
            (Gen::Jc2, Side::Left) => [95, 180, 255],
            (Gen::Jc2, Side::Right) => [255, 110, 120],
        };
        let mut mouse = MouseCfg::default();
        if gen == Gen::Jc2 {
            mouse.mode = MouseMode::Auto;
        } else {
            mouse.source = MouseSource::Gyro;
        }
        Self {
            nickname: String::new(),
            gen,
            side,
            color,
            remember: true,
            paired_host: String::new(),
            role: Role::Gamepad,
            calib: StickCalib::default(),
            gyro_bias: [0.0; 3],
            led: LedCfg::default(),
            mouse,
            rumble: RumbleCfg::default(),
            shortcuts: blender_preset(side),
        }
    }
}

fn keys(k: &[&str]) -> Action {
    Action::Keys {
        keys: k.iter().map(|s| s.to_string()).collect(),
    }
}

/// Preset pensado para Blender.
pub fn blender_preset(side: Side) -> ShortcutCfg {
    let mut b = BTreeMap::new();
    let mut l2 = BTreeMap::new();
    let ins = |m: &mut BTreeMap<String, Action>, btn: Btn, a: Action| {
        m.insert(btn.key().to_string(), a);
    };
    match side {
        Side::Left => {
            ins(&mut b, Btn::Up, keys(&["KEY_KP7"]));
            ins(&mut b, Btn::Down, keys(&["KEY_KP1"]));
            ins(&mut b, Btn::Left, keys(&["KEY_LEFTCTRL", "KEY_KP1"]));
            ins(&mut b, Btn::Right, keys(&["KEY_KP3"]));
            ins(&mut b, Btn::L, keys(&["KEY_LEFTCTRL", "KEY_Z"]));
            ins(&mut b, Btn::ZL, keys(&["KEY_LEFTCTRL", "KEY_LEFTSHIFT", "KEY_Z"]));
            ins(&mut b, Btn::Minus, keys(&["KEY_TAB"]));
            ins(&mut b, Btn::LStick, Action::Mouse { button: 4 });
            ins(&mut b, Btn::Capture, keys(&["KEY_F12"]));
            ins(&mut b, Btn::SL, keys(&["KEY_KP0"]));
            ins(&mut l2, Btn::Up, keys(&["KEY_G"]));
            ins(&mut l2, Btn::Right, keys(&["KEY_R"]));
            ins(&mut l2, Btn::Down, keys(&["KEY_S"]));
            ins(&mut l2, Btn::Left, keys(&["KEY_X"]));
            ins(&mut l2, Btn::L, keys(&["KEY_LEFTSHIFT", "KEY_A"]));
            ins(&mut l2, Btn::Minus, keys(&["KEY_LEFTCTRL", "KEY_TAB"]));
        }
        Side::Right => {
            ins(&mut b, Btn::A, keys(&["KEY_G"]));
            ins(&mut b, Btn::B, keys(&["KEY_S"]));
            ins(&mut b, Btn::X, keys(&["KEY_R"]));
            ins(&mut b, Btn::Y, keys(&["KEY_E"]));
            ins(&mut b, Btn::R, Action::Mouse { button: 1 });
            ins(&mut b, Btn::ZR, Action::Mouse { button: 2 });
            ins(&mut b, Btn::Plus, keys(&["KEY_LEFTSHIFT", "KEY_A"]));
            ins(&mut b, Btn::RStick, Action::Mouse { button: 4 });
            ins(&mut b, Btn::Home, keys(&["KEY_N"]));
            ins(&mut b, Btn::C, keys(&["KEY_SPACE"]));
            ins(&mut b, Btn::SL, keys(&["KEY_KPDOT"]));
            ins(&mut l2, Btn::A, keys(&["KEY_X"]));
            ins(&mut l2, Btn::B, keys(&["KEY_I"]));
            ins(&mut l2, Btn::X, keys(&["KEY_LEFTCTRL", "KEY_R"]));
            ins(&mut l2, Btn::Y, keys(&["KEY_K"]));
        }
    }
    ShortcutCfg {
        bindings: b,
        // SR (en el riel) actúa como "Mayús" para la segunda capa.
        layer_button: Some(Btn::SR.key().to_string()),
        layer2: l2,
        stick: StickAction::Orbit,
        stick_speed: 1.0,
        orbit_button: 4,
        no_mouse: true,
    }
}

/// Asigna F13..F24 (y con Mayús si faltan) a todos los botones del Joy-Con.
pub fn function_key_preset(gen: Gen, side: Side) -> ShortcutCfg {
    let mut b = BTreeMap::new();
    let fkeys = [
        "KEY_F13", "KEY_F14", "KEY_F15", "KEY_F16", "KEY_F17", "KEY_F18", "KEY_F19", "KEY_F20",
        "KEY_F21", "KEY_F22", "KEY_F23", "KEY_F24",
    ];
    let base = if side == Side::Right { 6 } else { 0 };
    for (i, btn) in Btn::for_device(gen, side).into_iter().enumerate() {
        let idx = (base + i) % 12;
        let a = if i < 6 {
            keys(&[fkeys[idx]])
        } else {
            keys(&["KEY_LEFTSHIFT", fkeys[idx]])
        };
        b.insert(btn.key().to_string(), a);
    }
    ShortcutCfg {
        bindings: b,
        layer_button: None,
        layer2: BTreeMap::new(),
        stick: StickAction::Scroll,
        stick_speed: 1.0,
        orbit_button: 4,
        no_mouse: true,
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("miaujoy");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".config").join("miaujoy")
}

pub fn load() -> Config {
    let path = config_dir().join("config.toml");
    match std::fs::read_to_string(&path) {
        Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
            // Guardar el archivo dañado: si no, el siguiente guardado borraría la configuración.
            let _ = std::fs::copy(&path, path.with_extension("toml.dañado"));
            eprintln!("config inválida ({e}), usando valores por defecto");
            Config::default()
        }),
        Err(_) => Config::default(),
    }
}

pub fn save(cfg: &Config) {
    let dir = config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let mut c = cfg.clone();
    c.devices.retain(|k, d| d.remember && !k.starts_with("DE:MO"));
    match toml::to_string_pretty(&c) {
        Ok(s) => {
            let tmp = dir.join("config.toml.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, dir.join("config.toml"));
            }
        }
        Err(e) => eprintln!("no se pudo guardar la configuración: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut c = Config::default();
        c.devices.insert("AA:BB:CC:DD:EE:FF".into(), DeviceCfg::new(Gen::Jc2, Side::Right));
        let s = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(back.devices.len(), 1);
        let d = &back.devices["AA:BB:CC:DD:EE:FF"];
        assert_eq!(d.side, Side::Right);
        assert!(!d.shortcuts.bindings.is_empty());
    }

    #[test]
    fn deadzone() {
        let c = StickCalib::default();
        assert_eq!(c.apply([0.05, 0.0]), [0.0, 0.0]);
        let o = c.apply([1.0, 0.0]);
        assert!((o[0] - 1.0).abs() < 1e-3);
    }
}
