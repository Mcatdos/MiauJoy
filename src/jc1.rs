//! Joy-Con de Switch 1: usa el driver del kernel hid-nintendo (evdev + sysfs).

use crate::engine::EngineMsg;
use crate::model::{Btn, CtrlOut, DeviceInfo, Gen, InputState, Side};
use crossbeam_channel::Sender;
use evdev::{AbsoluteAxisCode as Abs, Device, EventSummary, KeyCode as K};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use parking_lot::Mutex;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

const VID: u16 = 0x057e;
const PID_L: u16 = 0x2006;
const PID_R: u16 = 0x2007;

fn sys_hid_dir(event_path: &Path) -> Option<PathBuf> {
    let name = event_path.file_name()?.to_str()?;
    std::fs::canonicalize(format!("/sys/class/input/{name}/device/device")).ok()
}

fn find_leds(hid: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(hid.join("leds"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.to_string_lossy().contains("player"))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|p| {
        p.to_string_lossy()
            .rsplit('-')
            .next()
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(9)
    });
    v
}

fn read_battery(hid: &Path) -> (Option<u8>, bool) {
    let Ok(rd) = std::fs::read_dir(hid.join("power_supply")) else {
        return (None, false);
    };
    for e in rd.flatten() {
        let p = e.path();
        if let Ok(cap) = std::fs::read_to_string(p.join("capacity")) {
            if let Ok(v) = cap.trim().parse::<u8>() {
                let st = std::fs::read_to_string(p.join("status")).unwrap_or_default();
                return (Some(v), st.trim() == "Charging");
            }
        }
        let lvl = std::fs::read_to_string(p.join("capacity_level")).unwrap_or_default();
        let pct = match lvl.trim() {
            "Full" => 100,
            "High" => 75,
            "Normal" => 50,
            "Low" => 25,
            "Critical" => 5,
            _ => continue,
        };
        let st = std::fs::read_to_string(p.join("status")).unwrap_or_default();
        return (Some(pct), st.trim() == "Charging");
    }
    (None, false)
}

struct AxisNorm {
    min: f32,
    max: f32,
}

impl AxisNorm {
    fn norm(&self, v: i32) -> f32 {
        let c = (self.max + self.min) * 0.5;
        let half = ((self.max - self.min) * 0.5).max(1.0);
        ((v as f32 - c) / half).clamp(-1.2, 1.2)
    }
}

fn read_hex(p: &Path) -> Option<u16> {
    u16::from_str_radix(std::fs::read_to_string(p).ok()?.trim(), 16).ok()
}

/// Nodos eventN que son un Joy-Con 1 (sin contar su IMU). Se mira solo sysfs: abrir todos los
/// dispositivos de entrada cada segundo gastaría CPU y despertaría ratones y teclados dormidos.
fn list_joycons() -> Vec<(PathBuf, u64)> {
    let Ok(rd) = std::fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            if !name.starts_with("event") {
                return None;
            }
            let dev = e.path().join("device");
            if read_hex(&dev.join("id/vendor"))? != VID || !matches!(read_hex(&dev.join("id/product"))?, PID_L | PID_R) {
                return None;
            }
            if std::fs::read_to_string(dev.join("name")).unwrap_or_default().contains("IMU") {
                return None;
            }
            // El inodo distingue un eventN reutilizado de uno que ya se atendió.
            let ino = std::fs::metadata(e.path()).map(|m| m.ino()).unwrap_or(0);
            Some((Path::new("/dev/input").join(name), ino))
        })
        .collect()
}

/// Vigila los Joy-Con de Switch 1 y abre una sesión por cada uno que aparezca.
pub async fn watcher(engine: Sender<EngineMsg>, hide: Arc<AtomicBool>) {
    let active: Arc<Mutex<HashSet<(PathBuf, u64)>>> = Arc::default();
    let mut denied: HashSet<PathBuf> = HashSet::new();
    loop {
        for id in list_joycons() {
            if active.lock().contains(&id) {
                continue;
            }
            let path = id.0.clone();
            let dev = match Device::open(&path) {
                Ok(d) => d,
                Err(e) => {
                    // udev puede tardar un momento en dar permiso: se reintenta en la siguiente vuelta.
                    if denied.insert(path.clone()) && e.kind() == std::io::ErrorKind::PermissionDenied {
                        let _ = engine.send(EngineMsg::Log(format!(
                            "Joy-Con 1 detectado pero sin permiso para leer {}; si no aparece, usa «Sistema» > «Configurar todo»",
                            path.display()
                        )));
                    }
                    continue;
                }
            };
            denied.remove(&path);
            active.lock().insert(id.clone());
            let (engine, active) = (engine.clone(), active.clone());
            let hide = hide.load(Ordering::Relaxed);
            tokio::spawn(async move {
                if let Err(e) = session(path, dev, engine.clone(), hide).await {
                    let _ = engine.send(EngineMsg::Log(format!("Joy-Con 1: {e}")));
                }
                // Pausa breve: tras cerrarse, el nodo puede seguir un instante en /dev.
                tokio::time::sleep(Duration::from_secs(2)).await;
                active.lock().remove(&id);
            });
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}

/// La IMU es otro dispositivo de entrada colgado del mismo HID.
fn find_imu(hid: &Path) -> Option<Device> {
    for input in std::fs::read_dir(hid.join("input")).ok()?.flatten() {
        let dir = input.path();
        if !std::fs::read_to_string(dir.join("name")).unwrap_or_default().contains("IMU") {
            continue;
        }
        for ev in std::fs::read_dir(&dir).ok()?.flatten() {
            let n = ev.file_name();
            if n.to_string_lossy().starts_with("event") {
                return Device::open(Path::new("/dev/input").join(n)).ok();
            }
        }
    }
    None
}

async fn session(path: PathBuf, dev: Device, engine: Sender<EngineMsg>, hide: bool) -> anyhow::Result<()> {
    let pid = dev.input_id().product();
    let side = if pid == PID_L { Side::Left } else { Side::Right };
    let uniq = dev.unique_name().unwrap_or("").to_string();
    let key = if uniq.is_empty() {
        format!("JC1-{}", path.display())
    } else {
        uniq.to_uppercase()
    };

    let mut axes = std::collections::HashMap::new();
    if let Ok(it) = dev.get_absinfo() {
        for (code, info) in it {
            axes.insert(
                code,
                AxisNorm {
                    min: info.minimum() as f32,
                    max: info.maximum() as f32,
                },
            );
        }
    }
    let hid = sys_hid_dir(&path);
    let leds = hid.as_ref().map(|h| find_leds(h)).unwrap_or_default();

    let mut stream = dev.into_event_stream()?;
    if hide {
        let _ = stream.device_mut().grab();
    }

    // IMU (dispositivo separado en hid-nintendo)
    let imu = hid.as_deref().and_then(find_imu);
    let mut imu_scale = [1.0f32; 6];
    if let Some(d) = &imu {
        if let Ok(it) = d.get_absinfo() {
            for (code, info) in it {
                let r = info.resolution().max(1) as f32;
                match code {
                    Abs::ABS_X => imu_scale[0] = 1.0 / r,
                    Abs::ABS_Y => imu_scale[1] = 1.0 / r,
                    Abs::ABS_Z => imu_scale[2] = 1.0 / r,
                    Abs::ABS_RX => imu_scale[3] = 1.0 / r,
                    Abs::ABS_RY => imu_scale[4] = 1.0 / r,
                    Abs::ABS_RZ => imu_scale[5] = 1.0 / r,
                    _ => {}
                }
            }
        }
    }
    let mut imu_stream = match imu {
        Some(d) => d.into_event_stream().ok(),
        None => None,
    };

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<CtrlOut>();
    let info = DeviceInfo {
        id: crate::model::next_dev_id(),
        key: key.clone(),
        gen: Gen::Jc1,
        side,
        firmware: None,
    };
    let id = info.id;
    let _ = engine.send(EngineMsg::Connected { info, out: out_tx });

    let mut st = InputState::default();
    let (bat, chg) = hid.as_ref().map(|h| read_battery(h)).unwrap_or((None, false));
    st.battery = bat;
    st.charging = chg;
    let mut ff: Option<evdev::FFEffect> = None;
    let mut bat_tick = tokio::time::interval(Duration::from_secs(20));
    let (mut hatx, mut haty) = (0i32, 0i32);

    let res: anyhow::Result<()> = loop {
        tokio::select! {
            ev = stream.next_event() => {
                let ev = match ev { Ok(e) => e, Err(e) => break Err(e.into()) };
                match ev.destructure() {
                    EventSummary::Key(_, code, val) => {
                        if let Some(b) = map_key(side, code) {
                            if val != 0 { st.buttons |= b.bit() } else { st.buttons &= !b.bit() }
                        }
                    }
                    EventSummary::AbsoluteAxis(_, code, val) => {
                        let n = axes.get(&code).map(|a| a.norm(val)).unwrap_or(0.0);
                        match code {
                            Abs::ABS_X | Abs::ABS_RX => st.stick[0] = n,
                            // evdev: arriba = negativo; internamente arriba = positivo
                            Abs::ABS_Y | Abs::ABS_RY => st.stick[1] = -n,
                            Abs::ABS_HAT0X => hatx = val,
                            Abs::ABS_HAT0Y => haty = val,
                            _ => {}
                        }
                        if matches!(code, Abs::ABS_HAT0X | Abs::ABS_HAT0Y) {
                            for (b, on) in [(Btn::Left, hatx < 0), (Btn::Right, hatx > 0), (Btn::Up, haty < 0), (Btn::Down, haty > 0)] {
                                if on { st.buttons |= b.bit() } else { st.buttons &= !b.bit() }
                            }
                        }
                    }
                    EventSummary::Synchronization(..) => {
                        let _ = engine.try_send(EngineMsg::Input { id, state: st, surface: false });
                    }
                    _ => {}
                }
            }
            ev = next_imu(&mut imu_stream) => {
                match ev {
                    Some(EventSummary::AbsoluteAxis(_, code, val)) => {
                        let v = val as f32;
                        match code {
                            Abs::ABS_X => st.accel[0] = v * imu_scale[0],
                            Abs::ABS_Y => st.accel[1] = v * imu_scale[1],
                            Abs::ABS_Z => st.accel[2] = v * imu_scale[2],
                            Abs::ABS_RX => st.gyro[0] = v * imu_scale[3],
                            Abs::ABS_RY => st.gyro[1] = v * imu_scale[4],
                            Abs::ABS_RZ => st.gyro[2] = v * imu_scale[5],
                            _ => {}
                        }
                        st.has_imu = true;
                    }
                    // Sin esto, el giroscopio solo se actualizaba al mover el stick o pulsar algo.
                    Some(EventSummary::Synchronization(..)) => {
                        let _ = engine.try_send(EngineMsg::Input { id, state: st, surface: false });
                    }
                    Some(_) => {}
                    None => { imu_stream = None; }
                }
            }
            out = out_rx.recv() => {
                match out {
                    None | Some(CtrlOut::Disconnect) => break Ok(()),
                    Some(CtrlOut::Led(pat)) => {
                        for (i, l) in leds.iter().enumerate().take(4) {
                            let v = if pat & (1 << i) != 0 { "1" } else { "0" };
                            let _ = std::fs::write(l.join("brightness"), v);
                        }
                    }
                    Some(CtrlOut::Grab(g)) => {
                        let d = stream.device_mut();
                        let _ = if g { d.grab() } else { d.ungrab() };
                    }
                    Some(CtrlOut::Rumble { lo, hi, ms }) => {
                        let strong = (lo.clamp(0.0, 1.0) * 65535.0) as u16;
                        let weak = (hi.clamp(0.0, 1.0) * 65535.0) as u16;
                        let len = if ms == u32::MAX { 0 } else { ms.min(65535) as u16 };
                        if ms == 0 || (strong == 0 && weak == 0) {
                            if let Some(e) = ff.as_mut() { let _ = e.stop(); }
                        } else {
                            let data = evdev::FFEffectData {
                                direction: 0,
                                trigger: Default::default(),
                                replay: evdev::FFReplay { length: len, delay: 0 },
                                kind: evdev::FFEffectKind::Rumble { strong_magnitude: strong, weak_magnitude: weak },
                            };
                            let done = match ff.as_mut() {
                                Some(e) => e.update(data).and_then(|_| e.play(1)).is_ok(),
                                None => false,
                            };
                            if !done {
                                if let Ok(mut e) = stream.device_mut().upload_ff_effect(data) {
                                    let _ = e.play(1);
                                    ff = Some(e);
                                }
                            }
                        }
                    }
                }
            }
            _ = bat_tick.tick() => {
                if let Some(h) = &hid {
                    let (b, c) = read_battery(h);
                    st.battery = b;
                    st.charging = c;
                }
            }
        }
    };
    let reason = match &res {
        Ok(_) => "desconectado por el usuario".into(),
        Err(e) => format!("dispositivo cerrado ({e})"),
    };
    let _ = engine.send(EngineMsg::Disconnected { id, reason });
    res
}

async fn next_imu(s: &mut Option<evdev::EventStream>) -> Option<EventSummary> {
    match s {
        Some(st) => st.next_event().await.ok().map(|e| e.destructure()),
        None => std::future::pending().await,
    }
}

/// Mapeo de códigos de hid-nintendo a botones unificados.
fn map_key(side: Side, k: K) -> Option<Btn> {
    Some(match (side, k) {
        (_, K::BTN_DPAD_UP) => Btn::Up,
        (_, K::BTN_DPAD_DOWN) => Btn::Down,
        (_, K::BTN_DPAD_LEFT) => Btn::Left,
        (_, K::BTN_DPAD_RIGHT) => Btn::Right,
        (_, K::BTN_SELECT) => Btn::Minus,
        (_, K::BTN_START) => Btn::Plus,
        (_, K::BTN_THUMBL) => Btn::LStick,
        (_, K::BTN_THUMBR) => Btn::RStick,
        (_, K::BTN_Z) => Btn::Capture,
        (_, K::BTN_MODE) => Btn::Home,
        (_, K::BTN_EAST) => Btn::A,
        (_, K::BTN_SOUTH) => Btn::B,
        (_, K::BTN_NORTH) => Btn::X,
        (_, K::BTN_WEST) => Btn::Y,
        (Side::Left, K::BTN_TL) => Btn::L,
        (Side::Left, K::BTN_TL2) => Btn::ZL,
        (Side::Left, K::BTN_TR) => Btn::SL,
        (Side::Left, K::BTN_TR2) => Btn::SR,
        (Side::Right, K::BTN_TR) => Btn::R,
        (Side::Right, K::BTN_TR2) => Btn::ZR,
        (Side::Right, K::BTN_TL) => Btn::SL,
        (Side::Right, K::BTN_TL2) => Btn::SR,
        _ => return None,
    })
}
