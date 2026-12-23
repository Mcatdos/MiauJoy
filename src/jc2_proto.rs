//! Protocolo BLE de los Joy-Con 2 (funciones puras, sin E/S).
//!
//! Basado en ingeniería inversa comunitaria: linux-switch2 (PROTOCOL.md),
//! ndeadly/switch2_controller_research, BlueRetro y bit-axis-labs.

use crate::model::{Btn, InputState, Side};

pub const NINTENDO_COMPANY_ID: u16 = 0x0553;
pub const PID_JC2_R: u16 = 0x2066;
pub const PID_JC2_L: u16 = 0x2067;

pub const SVC_CONTROLLER: &str = "ab7de9be-89fe-49ad-828f-118f09df7fd0";
pub const CHR_COMMON_INPUT: &str = "ab7de9be-89fe-49ad-828f-118f09df7fd2";
pub const CHR_SIDE_INPUT_L: &str = "cc1bbbb5-7354-4d32-a716-a81cb241a32a";
pub const CHR_SIDE_INPUT_R: &str = "d5a9e01e-2ffc-4cca-b20c-8b67142bf442";
pub const CHR_VIBRATION_L: &str = "289326cb-a471-485d-a8f4-240c14f18241";
pub const CHR_VIBRATION_R: &str = "fa19b0fb-cd1f-46a7-84a1-bbb09e00c149";
pub const CHR_COMMAND: &str = "649d4ac9-8eb7-4e6c-af44-1ea54fe5f005";
pub const CHR_REPLY: &str = "c765a961-d9d8-4d36-a20a-5315b111836a";

/// Máscara de funciones: botones + sticks + IMU + mouse óptico + vibración.
pub const FEATURES_JOYCON: u8 = 0x01 | 0x02 | 0x04 | 0x10 | 0x20;
/// Máscara temporal usada durante el arranque BLE (IMU + óptico + magnetómetro).
pub const FEATURES_STARTUP: u8 = 0x94;

pub const RUMBLE_MAX: u16 = 450;
pub const RUMBLE_HF: u16 = 0x187;
pub const RUMBLE_LF: u16 = 0x112;

/// Identifica un Joy-Con 2 a partir de los datos de fabricante del anuncio BLE.
/// Formato: 01 00 03 7e 05 <pid LE>
pub fn identify_adv(data: &[u8]) -> Option<Side> {
    if data.len() < 7 || data[3] != 0x7e || data[4] != 0x05 {
        return None;
    }
    match u16::from_le_bytes([data[5], data[6]]) {
        PID_JC2_L => Some(Side::Left),
        PID_JC2_R => Some(Side::Right),
        _ => None,
    }
}

/// A quién va dirigido el anuncio BLE de un Joy-Con 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdvTarget {
    /// Botón de sincronización: acepta a cualquiera.
    Anyone,
    /// Llama al anfitrión con el que está vinculado (dirección en orden normal).
    Host([u8; 6]),
}

/// Datos de fabricante (sin el ID de compañía): el byte 9 es el estado y 10..16 la
/// dirección del anfitrión al revés; toda en cero significa modo de sincronización.
pub fn adv_target(data: &[u8]) -> AdvTarget {
    match data.get(10..16) {
        Some(a) if a.iter().any(|&b| b != 0) => {
            let mut h = [0u8; 6];
            for (i, b) in a.iter().rev().enumerate() {
                h[i] = *b;
            }
            AdvTarget::Host(h)
        }
        _ => AdvTarget::Anyone,
    }
}

fn reversed(mut a: [u8; 6]) -> [u8; 6] {
    a.reverse();
    a
}

/// Primer comando de arranque; la dirección viaja con los bytes al revés.
pub fn init_cmd(host: [u8; 6]) -> Vec<u8> {
    let mut p = vec![0x01, 0x00];
    p.extend_from_slice(&reversed(host));
    command(0x03, 0x0d, &p)
}

/// Desvío de fábrica del giroscopio (rad/s en flash) convertido a grados/segundo.
pub fn parse_gyro_bias(d: &[u8]) -> Option<[f32; 3]> {
    if d.len() < 16 {
        return None;
    }
    let mut out = [0f32; 3];
    for (i, o) in out.iter_mut().enumerate() {
        let v = f32::from_le_bytes(d[4 + i * 4..8 + i * 4].try_into().ok()?);
        // Fuera de este rango no es un desvío creíble (flash borrada o formato distinto).
        if !v.is_finite() || v.abs() > 0.5 {
            return None;
        }
        *o = v.to_degrees();
    }
    Some(out)
}

/// Porcentaje a partir del voltaje, con la curva típica de una celda de litio.
pub fn battery_from_mv(mv: f32) -> f32 {
    const CURVE: [(f32, f32); 11] = [
        (3300.0, 0.0),
        (3500.0, 5.0),
        (3620.0, 12.0),
        (3700.0, 22.0),
        (3750.0, 34.0),
        (3800.0, 48.0),
        (3850.0, 58.0),
        (3920.0, 70.0),
        (4000.0, 82.0),
        (4080.0, 92.0),
        (4160.0, 100.0),
    ];
    if mv <= CURVE[0].0 {
        return 0.0;
    }
    for w in CURVE.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if mv <= x1 {
            return y0 + (mv - x0) / (x1 - x0) * (y1 - y0);
        }
    }
    100.0
}

/// Construye un comando con la cabecera de 8 bytes: cmd 91 01 sub 00 len 00 00 payload
pub fn command(cmd: u8, sub: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + payload.len());
    v.extend_from_slice(&[cmd, 0x91, 0x01, sub, 0x00, payload.len() as u8, 0x00, 0x00]);
    v.extend_from_slice(payload);
    v
}

pub fn flash_read_cmd(addr: u32, len: u8) -> Vec<u8> {
    let a = addr.to_le_bytes();
    command(0x02, 0x04, &[len, 0x7e, 0x00, 0x00, a[0], a[1], a[2], a[3]])
}

/// Extrae los datos de una respuesta de lectura de flash.
pub fn parse_flash_reply(reply: &[u8], addr: u32, len: usize) -> Option<Vec<u8>> {
    let a = addr.to_le_bytes();
    // Formato documentado: cabecera(8) + [len, meta x3, addr LE32] + datos
    if reply.len() >= 16 + len && reply[12..16] == a {
        return Some(reply[16..16 + len].to_vec());
    }
    // Búsqueda defensiva del eco de la dirección (algunas variantes de firmware).
    for i in 0..reply.len().saturating_sub(4) {
        if reply[i..i + 4] == a && reply.len() >= i + 4 + len {
            return Some(reply[i + 4..i + 4 + len].to_vec());
        }
    }
    None
}

pub fn leds_cmd(pattern: u8) -> Vec<u8> {
    command(0x09, 0x07, &[pattern & 0x0f, 0, 0, 0, 0, 0, 0, 0])
}

pub fn features_cmd(sub: u8, mask: u8) -> Vec<u8> {
    command(0x0c, sub, &[mask, 0, 0, 0])
}

/// Lista de direcciones del anfitrión para la vinculación de Nintendo (bytes al revés).
pub fn pairing_step1(host: [u8; 6]) -> Vec<u8> {
    let mut p = vec![0x00, 0x02];
    let h1 = reversed(host);
    p.extend_from_slice(&h1);
    let mut h2 = h1;
    h2[0] = h2[0].wrapping_sub(1);
    p.extend_from_slice(&h2);
    command(0x15, 0x01, &p)
}

pub const PAIR_STEP2_KEY: [u8; 16] = [
    0xea, 0xbd, 0x47, 0x13, 0x89, 0x35, 0x42, 0xc6, 0x79, 0xee, 0x07, 0xf2, 0x53, 0x2c, 0x6c, 0x31,
];
pub const PAIR_STEP3_KEY: [u8; 16] = [
    0x40, 0xb0, 0x8a, 0x5f, 0xcd, 0x1f, 0x9b, 0x41, 0x12, 0x5c, 0xac, 0xc6, 0x3f, 0x38, 0xa0, 0x73,
];

pub fn pairing_step(sub: u8, key: &[u8; 16]) -> Vec<u8> {
    let mut p = vec![0x00];
    p.extend_from_slice(key);
    command(0x15, sub, &p)
}

/// Empaqueta un cuadro de vibración HD (5 bytes).
pub fn rumble_frame(hf: u16, ha: u16, lf: u16, la: u16) -> [u8; 5] {
    let hf = hf & 0x3ff;
    let lf = lf & 0x3ff;
    let ha = ha.min(RUMBLE_MAX);
    let la = la.min(RUMBLE_MAX);
    [
        (hf & 0xff) as u8,
        (((hf >> 8) & 0x03) | (ha << 2)) as u8,
        ((ha >> 6) | (lf << 4)) as u8,
        ((lf >> 4) | (la << 6)) as u8,
        (la >> 2) as u8,
    ]
}

/// Paquete BLE de vibración de 17 bytes: 00, 50|seq, cuadro x3.
pub fn rumble_packet(seq: u8, lo: f32, hi: f32) -> [u8; 17] {
    let la = (lo.clamp(0.0, 1.0) * RUMBLE_MAX as f32) as u16;
    let ha = (hi.clamp(0.0, 1.0) * RUMBLE_MAX as f32) as u16;
    let f = rumble_frame(RUMBLE_HF, ha, RUMBLE_LF, la);
    let mut p = [0u8; 17];
    p[1] = 0x50 | (seq & 0x0f);
    for k in 0..3 {
        p[2 + k * 5..7 + k * 5].copy_from_slice(&f);
    }
    p
}

#[inline]
fn stick12(b: &[u8]) -> (u16, u16) {
    let x = b[0] as u16 | ((b[1] as u16 & 0x0f) << 8);
    let y = (b[1] as u16 >> 4) | ((b[2] as u16) << 4);
    (x, y)
}

/// Calibración de fábrica de un stick (valores de 12 bits).
#[derive(Clone, Copy, Debug)]
pub struct StickFactory {
    pub cx: f32,
    pub cy: f32,
    pub xp: f32,
    pub yp: f32,
    pub xn: f32,
    pub yn: f32,
}

impl Default for StickFactory {
    fn default() -> Self {
        Self {
            cx: 2048.0,
            cy: 2048.0,
            xp: 1400.0,
            yp: 1400.0,
            xn: 1400.0,
            yn: 1400.0,
        }
    }
}

impl StickFactory {
    pub fn parse(d: &[u8]) -> Option<Self> {
        if d.len() < 9 || d[..9].iter().all(|&b| b == 0xff) {
            return None;
        }
        let (cx, cy) = stick12(&d[0..3]);
        let (xp, yp) = stick12(&d[3..6]);
        let (xn, yn) = stick12(&d[6..9]);
        let ok = |v: u16| (300..=2047).contains(&v);
        let mid = |v: u16| (1000..=3100).contains(&v);
        if !(ok(xp) && ok(yp) && ok(xn) && ok(yn) && mid(cx) && mid(cy)) {
            return None;
        }
        Some(Self {
            cx: cx as f32,
            cy: cy as f32,
            xp: xp as f32,
            yp: yp as f32,
            xn: xn as f32,
            yn: yn as f32,
        })
    }

    /// Calibración de usuario: magia 0xa1b2 + bloque de 9 bytes.
    pub fn parse_user(d: &[u8]) -> Option<Self> {
        if d.len() >= 11 && d[0] == 0xb2 && d[1] == 0xa1 {
            Self::parse(&d[2..11])
        } else {
            None
        }
    }

    pub fn normalize(&self, x: u16, y: u16) -> [f32; 2] {
        let dx = x as f32 - self.cx;
        let dy = y as f32 - self.cy;
        let nx = if dx >= 0.0 { dx / self.xp } else { dx / self.xn };
        let ny = if dy >= 0.0 { dy / self.yp } else { dy / self.yn };
        [nx.clamp(-1.2, 1.2), ny.clamp(-1.2, 1.2)]
    }
}

/// Lee `len` bits empezando en `start` (orden LSB primero) con signo.
pub fn bits_signed(buf: &[u8], start: usize, len: usize) -> i32 {
    let mut v: u32 = 0;
    for i in 0..len {
        let bit = start + i;
        let byte = bit / 8;
        if byte >= buf.len() {
            return 0;
        }
        if buf[byte] >> (bit % 8) & 1 == 1 {
            v |= 1 << i;
        }
    }
    let shift = 32 - len as u32;
    ((v << shift) as i32) >> shift
}

/// Decodificador con estado (para deltas del sensor óptico acumulativo).
#[derive(Default)]
pub struct Decoder {
    pub side: Option<Side>,
    pub stick: StickFactory,
    last_optical: Option<(u16, u16)>,
    pub surface: bool,
    cover_in: u8,
    cover_out: u8,
    /// Desvío de fábrica del giroscopio en grados/segundo.
    pub gyro_bias: [f32; 3],
    /// Voltaje filtrado, para que el porcentaje no baile.
    mv: f32,
}

impl Decoder {
    pub fn new(side: Side) -> Self {
        Self {
            side: Some(side),
            ..Default::default()
        }
    }

    fn side(&self) -> Side {
        self.side.unwrap_or(Side::Left)
    }

    fn unbias(&self, g: [f32; 3]) -> [f32; 3] {
        [g[0] - self.gyro_bias[0], g[1] - self.gyro_bias[1], g[2] - self.gyro_bias[2]]
    }

    fn update_surface(&mut self, cover: u8) {
        // Política de linux-switch2: entra tras 2 reportes <= 0xf0, sale tras 3 >= 0xfa.
        if cover <= 0xf0 {
            self.cover_in = self.cover_in.saturating_add(1);
            self.cover_out = 0;
            if self.cover_in >= 2 {
                self.surface = true;
            }
        } else if cover >= 0xfa {
            self.cover_out = self.cover_out.saturating_add(1);
            self.cover_in = 0;
            if self.cover_out >= 3 {
                self.surface = false;
            }
        }
    }

    /// Reporte nativo de lado (0x07 izq / 0x08 der), 63 bytes sin ID.
    pub fn parse_side(&mut self, r: &[u8], out: &mut InputState) -> bool {
        if r.len() < 14 {
            return false;
        }
        let (x, y) = stick12(&r[5..8]);
        if x == 0 && y == 0 {
            return false; // reporte de relleno durante los cambios de modo
        }
        let side = self.side();
        let power = r[1];
        let b2 = r[2];
        let b3 = r[3];
        let mut btn = 0u32;
        let mut set = |cond: bool, b: Btn| {
            if cond {
                btn |= b.bit();
            }
        };
        match side {
            Side::Left => {
                set(b2 & 0x01 != 0, Btn::Down);
                set(b2 & 0x02 != 0, Btn::Right);
                set(b2 & 0x04 != 0, Btn::Left);
                set(b2 & 0x08 != 0, Btn::Up);
                set(b2 & 0x10 != 0, Btn::L);
                set(b2 & 0x20 != 0, Btn::ZL);
                set(b2 & 0x40 != 0, Btn::Minus);
                set(b2 & 0x80 != 0, Btn::LStick);
                set(b3 & 0x01 != 0, Btn::Capture);
            }
            Side::Right => {
                set(b2 & 0x01 != 0, Btn::B);
                set(b2 & 0x02 != 0, Btn::A);
                set(b2 & 0x04 != 0, Btn::Y);
                set(b2 & 0x08 != 0, Btn::X);
                set(b2 & 0x10 != 0, Btn::R);
                set(b2 & 0x20 != 0, Btn::ZR);
                set(b2 & 0x40 != 0, Btn::Plus);
                set(b2 & 0x80 != 0, Btn::RStick);
                set(b3 & 0x01 != 0, Btn::Home);
                set(b3 & 0x10 != 0, Btn::C);
            }
        }
        set(b3 & 0x04 != 0, Btn::G);
        set(b3 & 0x40 != 0, Btn::SR);
        set(b3 & 0x80 != 0, Btn::SL);
        out.buttons = btn;
        out.stick = self.stick.normalize(x, y);
        out.optical = [
            i16::from_le_bytes([r[9], r[10]]) as i32,
            i16::from_le_bytes([r[11], r[12]]) as i32,
        ];
        out.coveredness = r[13];
        out.has_optical = true;
        self.update_surface(r[13]);
        let level = (power >> 2) & 0x0f;
        out.battery = Some(((level.min(9) as u32 * 100) / 9) as u8);
        out.charging = power & 0x02 != 0;

        // El byte de estado NFC antes de la longitud aparece siempre en el derecho y, según el
        // firmware, también en el izquierdo: se localiza la longitud en vez de suponerla.
        let is_len = |o: usize| matches!(r.get(o), Some(0x28 | 0x1e));
        let start = if is_len(14) {
            15
        } else if is_len(15) {
            16
        } else {
            return true;
        };
        let m = &r[start..];
        match r[start - 1] {
            0x28 if m.len() >= 40 => {
                // G3 (el giro más reciente) y A2 (la aceleración más reciente).
                const DPS: f32 = 500.0 / 16384.0;
                let g = |b: usize| bits_signed(m, b - 120, 15) as f32 * DPS;
                let a = |b: usize| bits_signed(m, b - 120, 14) as f32 / 4096.0;
                out.gyro = self.unbias([g(350), g(366), g(382)]);
                out.accel = [a(397), a(411), a(425)];
                out.has_imu = true;
            }
            0x1e if m.len() >= 30 => {
                // Formato compacto: solo la aceleración está documentada.
                let a = |o: usize| i16::from_le_bytes([m[o], m[o + 1]]) as f32 / 4096.0;
                out.accel = [a(18), a(22), a(26)];
            }
            _ => {}
        }
        true
    }

    /// Reporte común 0x05 (63 bytes sin ID).
    pub fn parse_common(&mut self, r: &[u8], out: &mut InputState) -> bool {
        if r.len() < 0x3c {
            return false;
        }
        let side = self.side();
        let so = if side == Side::Left { 0x0a } else { 0x0d };
        let (x, y) = stick12(&r[so..so + 3]);
        if x == 0 && y == 0 {
            return false; // reporte de relleno durante los cambios de modo
        }
        let b = &r[4..8];
        let mut btn = 0u32;
        let mut set = |cond: bool, x: Btn| {
            if cond {
                btn |= x.bit();
            }
        };
        match side {
            Side::Right => {
                set(b[0] & 0x01 != 0, Btn::Y);
                set(b[0] & 0x02 != 0, Btn::X);
                set(b[0] & 0x04 != 0, Btn::B);
                set(b[0] & 0x08 != 0, Btn::A);
                set(b[0] & 0x10 != 0, Btn::SR);
                set(b[0] & 0x20 != 0, Btn::SL);
                set(b[0] & 0x40 != 0, Btn::R);
                set(b[0] & 0x80 != 0, Btn::ZR);
                set(b[1] & 0x02 != 0, Btn::Plus);
                set(b[1] & 0x04 != 0, Btn::RStick);
                set(b[1] & 0x10 != 0, Btn::Home);
                set(b[1] & 0x40 != 0, Btn::C);
                set(b[3] & 0x01 != 0, Btn::G);
            }
            Side::Left => {
                set(b[1] & 0x01 != 0, Btn::Minus);
                set(b[1] & 0x08 != 0, Btn::LStick);
                set(b[1] & 0x20 != 0, Btn::Capture);
                set(b[2] & 0x01 != 0, Btn::Down);
                set(b[2] & 0x02 != 0, Btn::Up);
                set(b[2] & 0x04 != 0, Btn::Right);
                set(b[2] & 0x08 != 0, Btn::Left);
                set(b[2] & 0x10 != 0, Btn::SR);
                set(b[2] & 0x20 != 0, Btn::SL);
                set(b[2] & 0x40 != 0, Btn::L);
                set(b[2] & 0x80 != 0, Btn::ZL);
                set(b[3] & 0x02 != 0, Btn::G);
            }
        }
        out.buttons = btn;
        out.stick = self.stick.normalize(x, y);

        let ox = u16::from_le_bytes([r[0x10], r[0x11]]);
        let oy = u16::from_le_bytes([r[0x12], r[0x13]]);
        out.optical = match self.last_optical {
            Some((px, py)) => [ox.wrapping_sub(px) as i16 as i32, oy.wrapping_sub(py) as i16 as i32],
            None => [0, 0],
        };
        self.last_optical = Some((ox, oy));
        out.coveredness = r[0x14];
        out.has_optical = true;
        self.update_surface(r[0x14]);

        let mv = u16::from_le_bytes([r[0x1f], r[0x20]]) as f32;
        if (2500.0..5000.0).contains(&mv) {
            self.mv = if self.mv == 0.0 { mv } else { self.mv + (mv - self.mv) * 0.002 };
            let pct = battery_from_mv(self.mv).round() as u8;
            // Histéresis de 1 punto para no refrescar la interfaz por ruido.
            if out.battery.map(|b| b.abs_diff(pct) > 1).unwrap_or(true) {
                out.battery = Some(pct);
            }
        }
        out.charging = r[0x21] > 0;
        let s16 = |o: usize| i16::from_le_bytes([r[o], r[o + 1]]) as f32;
        out.accel = [s16(0x30) / 4096.0, s16(0x32) / 4096.0, s16(0x34) / 4096.0];
        const DPS: f32 = 40.0 / 32767.0 * 57.295_78;
        out.gyro = self.unbias([s16(0x36) * DPS, s16(0x38) * DPS, s16(0x3a) * DPS]);
        out.has_imu = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adv() {
        assert_eq!(identify_adv(&[1, 0, 3, 0x7e, 5, 0x67, 0x20]), Some(Side::Left));
        assert_eq!(identify_adv(&[1, 0, 3, 0x7e, 5, 0x66, 0x20]), Some(Side::Right));
        assert_eq!(identify_adv(&[1, 0, 3, 0x7e, 5, 0x69, 0x20]), None);
    }

    #[test]
    fn adv_host() {
        // Ejemplos de anuncios documentados (sin el ID de compañía).
        let sync = [1, 0, 3, 0x7e, 5, 0x69, 0x20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0x0f];
        assert_eq!(adv_target(&sync), AdvTarget::Anyone);
        let wake = [1, 0, 3, 0x7e, 5, 0x69, 0x20, 0, 1, 0x81, 0x5f, 0x11, 0x85, 0xeb, 0xf1, 0x48, 0x0f];
        assert_eq!(adv_target(&wake), AdvTarget::Host([0x48, 0xf1, 0xeb, 0x85, 0x11, 0x5f]));
        assert_eq!(adv_target(&sync[..7]), AdvTarget::Anyone);
    }

    #[test]
    fn pairing_addresses_are_reversed() {
        // Captura documentada: 00 02 81eb3aebf148 80eb3aebf148
        let c = pairing_step1([0x48, 0xf1, 0xeb, 0x3a, 0xeb, 0x81]);
        assert_eq!(c[8..], [0, 2, 0x81, 0xeb, 0x3a, 0xeb, 0xf1, 0x48, 0x80, 0xeb, 0x3a, 0xeb, 0xf1, 0x48]);
    }

    #[test]
    fn motion_offsets() {
        // La longitud puede ir en 14 (izquierdo observado) o 15 (con byte NFC), en ambos lados.
        for side in [Side::Left, Side::Right] {
            for start in [15usize, 16] {
                let mut r = [0u8; 63];
                r[5..8].copy_from_slice(&[0x00, 0x08, 0x80]);
                r[start - 1] = 0x28;
                // A2.X = 4096 (1 g) en el bit 397 del mapa normalizado
                let bit = (start - 15) * 8 + 397 + 12;
                r[bit / 8] |= 1 << (bit % 8);
                let mut st = InputState::default();
                assert!(Decoder::new(side).parse_side(&r, &mut st));
                assert!(st.has_imu);
                assert!((st.accel[0] - 1.0).abs() < 1e-4, "{side:?} {start} {:?}", st.accel);
            }
        }
    }

    #[test]
    fn filler_reports_are_ignored() {
        let mut st = InputState::default();
        assert!(!Decoder::new(Side::Left).parse_common(&[0u8; 63], &mut st));
        assert!(!Decoder::new(Side::Right).parse_side(&[0u8; 63], &mut st));
        assert!(!Decoder::new(Side::Left).parse_side(&[], &mut st));
    }

    #[test]
    fn gyro_bias() {
        let mut d = vec![0u8; 4];
        for v in [0.02f32, -0.01, 0.0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        let b = parse_gyro_bias(&d).unwrap();
        assert!((b[0] - 1.1459).abs() < 1e-3);
        assert!(parse_gyro_bias(&[0xff; 16]).is_none());
    }

    #[test]
    fn battery_curve() {
        assert_eq!(battery_from_mv(3000.0), 0.0);
        assert_eq!(battery_from_mv(4200.0), 100.0);
        assert!(battery_from_mv(3800.0) > battery_from_mv(3700.0));
    }

    #[test]
    fn cmd_header() {
        assert_eq!(command(0x03, 0x0a, &[9, 0, 0, 0]), vec![3, 0x91, 1, 0x0a, 0, 4, 0, 0, 9, 0, 0, 0]);
        assert_eq!(
            flash_read_cmd(0x13040, 0x10)[8..],
            [0x10, 0x7e, 0x00, 0x00, 0x40, 0x30, 0x01, 0x00]
        );
    }

    #[test]
    fn flash_reply() {
        let mut r = vec![0x02, 0x01, 0x01, 0x04, 0, 0x78, 0, 0, 0x09, 0, 0, 0, 0xa8, 0x30, 0x01, 0x00];
        r.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(parse_flash_reply(&r, 0x130a8, 9).unwrap(), vec![1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn stick_cal() {
        // centro 2048/2048, rangos 1500
        let d = [0x00, 0x08, 0x80, 0xdc, 0xc5, 0x5d, 0xdc, 0xc5, 0x5d];
        let c = StickFactory::parse(&d).unwrap();
        assert_eq!(c.cx, 2048.0);
        assert_eq!(c.cy, 2048.0);
        assert_eq!(c.xp, 1500.0);
        assert_eq!(c.yp, 1500.0);
        let n = c.normalize(2048 + 1500, 2048);
        assert!((n[0] - 1.0).abs() < 1e-4 && n[1].abs() < 1e-4);
        assert!(StickFactory::parse(&[0xff; 9]).is_none());
    }

    #[test]
    fn rumble_pack() {
        let p = rumble_packet(3, 0.0, 0.0);
        assert_eq!(p[0], 0);
        assert_eq!(p[1], 0x53);
        assert_eq!(&p[2..7], &p[7..12]);
        let f = rumble_frame(0x187, 450, 0x112, 450);
        // reconstruye hi amp
        let ha = ((f[1] as u16) >> 2) | (((f[2] as u16) & 0x0f) << 6);
        assert_eq!(ha, 450);
        let la = ((f[3] as u16) >> 6) | ((f[4] as u16) << 2);
        assert_eq!(la, 450);
        let lf = ((f[2] as u16) >> 4) | (((f[3] as u16) & 0x3f) << 4);
        assert_eq!(lf, 0x112);
    }

    #[test]
    fn side_report_left() {
        let mut d = Decoder::new(Side::Left);
        let mut r = [0u8; 63];
        r[1] = 0x20; // nivel 8
        r[2] = 0x08 | 0x10; // Up + L
        r[3] = 0x80; // SL
        r[5..8].copy_from_slice(&[0x00, 0x08, 0x80]);
        r[9..11].copy_from_slice(&5i16.to_le_bytes());
        r[13] = 0xff;
        let mut s = InputState::default();
        assert!(d.parse_side(&r, &mut s));
        assert!(crate::model::pressed(s.buttons, Btn::Up));
        assert!(crate::model::pressed(s.buttons, Btn::L));
        assert!(crate::model::pressed(s.buttons, Btn::SL));
        assert!(!crate::model::pressed(s.buttons, Btn::Down));
        assert_eq!(s.optical[0], 5);
        assert_eq!(s.battery, Some(88));
    }

    #[test]
    fn common_report_right() {
        let mut d = Decoder::new(Side::Right);
        let mut r = [0u8; 63];
        r[4] = 0x08 | 0x80; // A + ZR
        r[5] = 0x40; // C
        r[0x0d..0x10].copy_from_slice(&[0x00, 0x08, 0x80]);
        r[0x1f..0x21].copy_from_slice(&3600u16.to_le_bytes());
        r[0x30..0x32].copy_from_slice(&4096i16.to_le_bytes());
        let mut s = InputState::default();
        assert!(d.parse_common(&r, &mut s));
        assert!(crate::model::pressed(s.buttons, Btn::A));
        assert!(crate::model::pressed(s.buttons, Btn::ZR));
        assert!(crate::model::pressed(s.buttons, Btn::C));
        assert_eq!(s.battery, Some(11));
        assert!((s.accel[0] - 1.0).abs() < 1e-4);
        // óptico acumulativo con desborde
        r[0x10..0x12].copy_from_slice(&65530u16.to_le_bytes());
        d.parse_common(&r, &mut s);
        r[0x10..0x12].copy_from_slice(&4u16.to_le_bytes());
        d.parse_common(&r, &mut s);
        assert_eq!(s.optical[0], 10);
    }

    #[test]
    fn bits() {
        let buf = [0b1111_0000u8, 0b0000_0001];
        assert_eq!(bits_signed(&buf, 4, 5), -1);
        assert_eq!(bits_signed(&buf, 4, 6), 31);
    }
}
