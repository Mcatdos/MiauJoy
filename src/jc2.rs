//! Sesión BLE con un Joy-Con 2 (inicialización, entrada, vibración y LEDs).
//!
//! Todo se lee directamente de los sockets de notificación, sin tareas ni colas intermedias:
//! menos latencia y ninguna cola que pueda crecer sin límite.

use crate::engine::EngineMsg;
use crate::jc2_proto as p;
use crate::model::{CtrlOut, DeviceInfo, Gen, InputState, Side};
use anyhow::{anyhow, bail, Context, Result};
use bluer::gatt::remote::Characteristic;
use bluer::Uuid;
use crossbeam_channel::{Sender, TrySendError};
use futures::{Stream, StreamExt};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::pin::Pin;
use std::str::FromStr;
use std::time::{Duration, Instant};
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

/// Cabe cualquier notificación del Joy-Con 2 (63 bytes de entrada, respuestas de hasta ~90).
type Packet = [u8; 256];
type BusStream = Pin<Box<dyn Stream<Item = Vec<u8>> + Send>>;

fn uuid(s: &str) -> Uuid {
    Uuid::from_str(s).expect("uuid válido")
}

/// Origen de notificaciones de una característica.
enum Notify {
    Off,
    /// Socket directo con bluetoothd (AcquireNotify): sin pasar por D-Bus en cada paquete.
    Fd(AsyncFd<OwnedFd>),
    /// Respaldo por señales D-Bus si otro programa ya tiene el socket.
    Bus(BusStream),
}

impl Notify {
    async fn open(c: &Characteristic) -> Result<Self> {
        if let Ok(reader) = c.notify_io().await {
            let raw = reader.into_raw_fd()?;
            // SAFETY: into_raw_fd cede la propiedad del descriptor.
            let fd = unsafe { OwnedFd::from_raw_fd(raw) };
            // SAFETY: el descriptor es un socket válido y propio, y vive lo mismo que el AsyncFd.
            return Ok(Notify::Fd(unsafe { AsyncFd::register(fd) }?));
        }
        // StopNotify se envía al soltar el stream.
        let s = c.notify().await?;
        Ok(Notify::Bus(Box::pin(s)))
    }

    /// Siguiente notificación. `None` = el canal se cerró (y queda apagado).
    async fn next(&mut self, buf: &mut Packet) -> Option<usize> {
        let r = match self {
            Notify::Off => std::future::pending().await,
            Notify::Fd(fd) => loop {
                let Ok(mut guard) = fd.readable().await else { break None };
                let got = guard.try_io(|f| {
                    // SAFETY: buf es válido durante toda la llamada.
                    let n = unsafe { libc::recv(f.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
                    if n < 0 {
                        Err(std::io::Error::last_os_error())
                    } else {
                        Ok(n as usize)
                    }
                });
                match got {
                    // Al desconectarse el control, bluetoothd cierra el socket y recv devuelve 0
                    // una y otra vez. Hay que tratarlo como fin: si no, es un bucle infinito.
                    Ok(Ok(0)) | Ok(Err(_)) => break None,
                    Ok(Ok(n)) => break Some(n),
                    Err(_would_block) => continue,
                }
            },
            Notify::Bus(s) => s.next().await.map(|v| {
                let n = v.len().min(buf.len());
                buf[..n].copy_from_slice(&v[..n]);
                n
            }),
        };
        if r.is_none() {
            *self = Notify::Off;
        }
        r
    }

    fn is_off(&self) -> bool {
        matches!(self, Notify::Off)
    }
}

/// Escritura sin respuesta que nunca frena la lectura de los controles.
struct Out {
    ch: Characteristic,
    io: Option<bluer::gatt::CharacteristicWriter>,
}

impl Out {
    async fn open(ch: Characteristic) -> Self {
        let io = timeout(Duration::from_secs(2), ch.write_io()).await.ok().and_then(|r| r.ok());
        Self { ch, io }
    }

    /// Devuelve false si el paquete no pudo salir ahora (radio saturada).
    fn send(&self, pkt: &[u8]) -> bool {
        if let Some(io) = &self.io {
            return io.try_send(pkt).is_ok();
        }
        let (ch, pkt) = (self.ch.clone(), pkt.to_vec());
        tokio::spawn(async move {
            let _ = timeout(Duration::from_secs(1), ch.write(&pkt)).await;
        });
        true
    }
}

struct Chars {
    side_in: Characteristic,
    common_in: Option<Characteristic>,
    cmd: Characteristic,
    reply: Characteristic,
    vib: Option<Characteristic>,
}

async fn find_chars(dev: &bluer::Device, side: Side) -> Result<Chars> {
    let svc_uuid = uuid(p::SVC_CONTROLLER);
    let (side_uuid, vib_uuid) = match side {
        Side::Left => (uuid(p::CHR_SIDE_INPUT_L), uuid(p::CHR_VIBRATION_L)),
        Side::Right => (uuid(p::CHR_SIDE_INPUT_R), uuid(p::CHR_VIBRATION_R)),
    };
    let (mut side_in, mut common_in, mut cmd, mut reply, mut vib) = (None, None, None, None, None);
    for svc in dev.services().await? {
        if svc.uuid().await? != svc_uuid {
            continue;
        }
        for c in svc.characteristics().await? {
            let u = c.uuid().await?;
            if u == side_uuid {
                side_in = Some(c);
            } else if u == uuid(p::CHR_COMMON_INPUT) {
                common_in = Some(c);
            } else if u == uuid(p::CHR_COMMAND) {
                cmd = Some(c);
            } else if u == uuid(p::CHR_REPLY) {
                reply = Some(c);
            } else if u == vib_uuid {
                vib = Some(c);
            }
        }
    }
    Ok(Chars {
        side_in: side_in.context("no se encontró la característica de entrada")?,
        common_in,
        cmd: cmd.context("no se encontró la característica de comandos")?,
        reply: reply.context("no se encontró la característica de respuestas")?,
        vib,
    })
}

/// Comandos con respuesta, solo durante el arranque.
struct Commander {
    cmd: Characteristic,
    replies: Notify,
}

impl Commander {
    /// Envía un comando y espera su respuesta (con un reintento). `Err` = se cayó la conexión.
    async fn send(&mut self, pkt: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut buf: Packet = [0; 256];
        for _ in 0..2 {
            match timeout(Duration::from_secs(2), self.cmd.write(pkt)).await {
                Ok(Ok(())) => {}
                _ => {
                    sleep(Duration::from_millis(30)).await;
                    continue;
                }
            }
            let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
            while let Ok(got) = tokio::time::timeout_at(deadline, self.replies.next(&mut buf)).await {
                let Some(n) = got else { bail!("el control se desconectó durante el arranque") };
                if n >= 4 && buf[0] == pkt[0] && buf[3] == pkt[3] {
                    // Pausa que el control necesita entre comandos (medida por linux-switch2).
                    sleep(Duration::from_millis(10)).await;
                    return Ok(Some(buf[..n].to_vec()));
                }
            }
        }
        Ok(None)
    }

    async fn flash(&mut self, addr: u32, len: u8) -> Result<Option<Vec<u8>>> {
        let r = self.send(&p::flash_read_cmd(addr, len)).await?;
        Ok(r.and_then(|r| p::parse_flash_reply(&r, addr, len as usize)))
    }
}

pub struct Jc2Params {
    pub host_addr: Option<[u8; 6]>,
    /// Hacer la vinculación propia de Nintendo en esta conexión.
    pub nintendo_pairing: bool,
}

/// Envía la entrada al motor. Si el motor va atrasado no se encola: se conserva el último
/// estado y se suman los movimientos del sensor óptico para el siguiente envío.
struct Feed {
    tx: Sender<EngineMsg>,
    id: u32,
    carry: [i32; 2],
}

impl Feed {
    fn send(&mut self, state: &InputState, surface: bool) {
        let mut st = *state;
        st.optical[0] += self.carry[0];
        st.optical[1] += self.carry[1];
        let optical = st.optical;
        self.carry = match self.tx.try_send(EngineMsg::Input { id: self.id, state: st, surface }) {
            Err(TrySendError::Full(_)) => optical,
            _ => [0, 0],
        };
    }
}

/// Qué reporte se está usando para la entrada.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// Midiendo la frecuencia del reporte nativo.
    MeasureSide,
    /// Midiendo la del reporte común.
    MeasureCommon,
    Common,
    Side,
}

const MEASURE: Duration = Duration::from_millis(600);

/// Ejecuta la sesión completa. Devuelve cuando el control se desconecta.
pub async fn run(dev: bluer::Device, side: Side, engine: Sender<EngineMsg>, params: Jc2Params) -> Result<()> {
    let key = dev.address().to_string().to_uppercase();
    let elog = |m: String| {
        let _ = engine.send(EngineMsg::Log(format!("{key}: {m}")));
    };
    let chars = find_chars(&dev, side).await?;
    let mut buf: Packet = [0; 256];

    let mut cm = Commander {
        cmd: chars.cmd.clone(),
        replies: Notify::open(&chars.reply).await.context("suscribir respuestas")?,
    };
    let mut side_in = Notify::open(&chars.side_in).await.context("suscribir entrada")?;
    let mut common_in = Notify::Off;

    // --- Secuencia de arranque BLE conocida (linux-switch2) ---
    cm.send(&p::init_cmd(params.host_addr.unwrap_or([0xff; 6]))).await?;
    cm.send(&p::command(0x07, 0x01, &[])).await?;
    cm.send(&p::command(0x16, 0x01, &[])).await?;
    let mut paired = false;
    if let (true, Some(h)) = (params.nintendo_pairing, params.host_addr) {
        // El control guarda esta PC como anfitrión (sustituye a la consola).
        let a = cm.send(&p::pairing_step1(h)).await?;
        let b = cm.send(&p::pairing_step(0x04, &p::PAIR_STEP2_KEY)).await?;
        let c = cm.send(&p::pairing_step(0x02, &p::PAIR_STEP3_KEY)).await?;
        paired = a.is_some() && b.is_some() && c.is_some();
    }
    let fin = cm.send(&p::command(0x15, 0x03, &[0x00])).await?;
    cm.send(&p::features_cmd(0x02, p::FEATURES_STARTUP)).await?;
    cm.send(&p::command(0x11, 0x03, &[])).await?;
    let mut vib_setup = vec![0x01];
    vib_setup.extend_from_slice(&[0xff; 8]);
    vib_setup.extend_from_slice(&[0x35, 0x00, 0x46, 0x00]);
    vib_setup.extend_from_slice(&[0x00; 8]);
    cm.send(&p::command(0x0a, 0x08, &vib_setup)).await?;
    cm.send(&p::features_cmd(0x04, p::FEATURES_STARTUP)).await?;
    cm.send(&p::command(0x03, 0x0a, &[0x09, 0x00, 0x00, 0x00])).await?;

    // Esperar el primer reporte real antes de continuar.
    match timeout(Duration::from_secs(3), side_in.next(&mut buf)).await {
        Ok(Some(_)) => {}
        Ok(None) => bail!("el control se desconectó durante el arranque"),
        // Algunos firmwares no emiten hasta habilitar funciones; seguimos igual.
        Err(_) => elog("sin reporte inicial, continuando".into()),
    }
    sleep(Duration::from_millis(10)).await;

    let firmware = cm
        .send(&p::command(0x10, 0x01, &[]))
        .await?
        .and_then(|r| (r.len() >= 11).then(|| format!("{}.{}.{}", r[8], r[9], r[10])));

    // Calibración del stick (la del usuario en la consola manda sobre la de fábrica) y del giro.
    let mut decoder = p::Decoder::new(side);
    let mut cal = cm.flash(0x1fc040, 11).await?.and_then(|d| p::StickFactory::parse_user(&d));
    if cal.is_none() {
        cal = cm.flash(0x130a8, 9).await?.and_then(|d| p::StickFactory::parse(&d));
    }
    match cal {
        Some(c) => decoder.stick = c,
        None => elog("sin calibración de fábrica legible, usando valores típicos".into()),
    }
    if let Some(b) = cm.flash(0x13040, 16).await?.and_then(|d| p::parse_gyro_bias(&d)) {
        decoder.gyro_bias = b;
    }

    cm.send(&p::features_cmd(0x02, p::FEATURES_JOYCON)).await?;
    cm.send(&p::features_cmd(0x04, p::FEATURES_JOYCON)).await?;
    cm.send(&p::command(0x08, 0x02, &[0x01, 0x00, 0x00, 0x00])).await?;
    cm.send(&p::leds_cmd(0x01)).await?;
    // Las respuestas ya no hacen falta: cerrar el canal ahorra tráfico de radio.
    drop(cm);

    let cmd_out = Out::open(chars.cmd.clone()).await;
    let vib_out = match chars.vib.clone() {
        Some(v) => Some(Out::open(v).await),
        None => None,
    };
    let mut events = dev.events().await?;

    // Registrar el control en el motor.
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<CtrlOut>();
    let id = crate::model::next_dev_id();
    let info = DeviceInfo { id, key: key.clone(), gen: Gen::Jc2, side, firmware };
    let _ = engine.send(EngineMsg::Connected { info, out: out_tx });
    if paired && fin.is_some() {
        let _ = engine.send(EngineMsg::HostPaired(key.clone()));
    }

    let mut buf2: Packet = [0; 256];
    // Lo que llegó durante el arranque ya es viejo: descartarlo para no empezar con retraso ni
    // falsear la medida de frecuencia.
    while let Ok(Some(_)) = timeout(Duration::ZERO, side_in.next(&mut buf2)).await {}
    let mut feed = Feed { tx: engine.clone(), id, carry: [0, 0] };
    let mut state = InputState::default();
    let mut last_input = Instant::now();
    let mut rumble: Option<(f32, f32, Option<Instant>)> = None;
    let mut led_pending: Option<u8> = None;
    let mut seq: u8 = 0;
    let mut mode = Mode::MeasureSide;
    let mut mode_since = Instant::now();
    let mut count = 0u32;
    let mut side_hz = 0f32;
    let mut tried_recover = false;
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let result: Result<()> = loop {
        // `biased`: la entrada siempre se atiende antes que la vibración o los LEDs.
        tokio::select! {
            biased;
            n = common_in.next(&mut buf) => {
                match n {
                    Some(n) if decoder.parse_common(&buf[..n], &mut state) => {
                        last_input = Instant::now();
                        tried_recover = false;
                        count += 1;
                        if !side_in.is_off() {
                            side_in = Notify::Off; // ya llega el común: liberar ancho de banda
                            mode_since = Instant::now();
                            count = 0;
                        }
                        feed.send(&state, decoder.surface);
                    }
                    Some(_) => {}
                    None if side_in.is_off() => break Err(anyhow!("conexión perdida")),
                    None => {}
                }
            }
            n = side_in.next(&mut buf2) => {
                match n {
                    Some(n) if decoder.parse_side(&buf2[..n], &mut state) => {
                        last_input = Instant::now();
                        tried_recover = false;
                        count += 1;
                        feed.send(&state, decoder.surface);
                    }
                    Some(_) => {}
                    None if common_in.is_off() => break Err(anyhow!("conexión perdida")),
                    None => {}
                }
            }
            ev = events.next() => {
                if matches!(ev, None | Some(bluer::DeviceEvent::PropertyChanged(bluer::DeviceProperty::Connected(false)))) {
                    break Err(anyhow!("conexión perdida"));
                }
            }
            out = out_rx.recv() => {
                match out {
                    None | Some(CtrlOut::Disconnect) => break Ok(()),
                    Some(CtrlOut::Led(pat)) => led_pending = (!cmd_out.send(&p::leds_cmd(pat))).then_some(pat),
                    Some(CtrlOut::Rumble { lo, hi, ms }) => {
                        rumble = if ms == 0 || (lo <= 0.001 && hi <= 0.001) {
                            // Dos paquetes de silencio en los siguientes ticks, por si uno se pierde.
                            Some((0.0, 0.0, Some(Instant::now() + Duration::from_millis(25))))
                        } else {
                            Some((lo, hi, (ms != u32::MAX).then(|| Instant::now() + Duration::from_millis(ms as u64))))
                        };
                        if let (Some(v), Some((lo, hi, _))) = (&vib_out, rumble) {
                            seq = seq.wrapping_add(1);
                            v.send(&p::rumble_packet(seq, lo, hi));
                        }
                    }
                    Some(CtrlOut::Grab(_)) => {}
                }
            }
            _ = tick.tick() => {
                if let (Some(v), Some((lo, hi, until))) = (&vib_out, rumble) {
                    seq = seq.wrapping_add(1);
                    if until.is_some_and(|u| Instant::now() >= u) {
                        // Solo se da por terminada cuando el silencio salió de verdad.
                        if v.send(&p::rumble_packet(seq, 0.0, 0.0)) {
                            rumble = None;
                        }
                    } else {
                        v.send(&p::rumble_packet(seq, lo, hi));
                    }
                }
                if let Some(pat) = led_pending {
                    if cmd_out.send(&p::leds_cmd(pat)) {
                        led_pending = None;
                    }
                }

                // Elegir el reporte más rápido que entregue este control en esta PC.
                let spent = mode_since.elapsed();
                let hz = count as f32 / spent.as_secs_f32().max(0.001);
                match mode {
                    Mode::MeasureSide if spent >= MEASURE => {
                        side_hz = hz;
                        mode = Mode::Side;
                        if let Some(ci) = &chars.common_in {
                            if let Ok(Ok(n)) = timeout(Duration::from_secs(2), Notify::open(ci)).await {
                                common_in = n;
                                mode = Mode::MeasureCommon;
                            }
                        }
                        (mode_since, count) = (Instant::now(), 0);
                    }
                    Mode::MeasureCommon if spent >= MEASURE && side_in.is_off() => {
                        if hz < side_hz * 0.75 {
                            if let Ok(Ok(n)) = timeout(Duration::from_secs(2), Notify::open(&chars.side_in)).await {
                                side_in = n;
                                common_in = Notify::Off;
                                mode = Mode::Side;
                            }
                        } else {
                            mode = Mode::Common;
                        }
                        let best = if mode == Mode::Side { side_hz } else { hz };
                        elog(format!(
                            "entrada a {best:.0} reportes/s ({}){}",
                            if mode == Mode::Side { "nativo" } else { "común" },
                            if best < 45.0 { "; va lento: aplica «Latencia de Joy-Con 2» en Sistema" } else { "" }
                        ));
                    }
                    Mode::MeasureCommon if spent >= Duration::from_millis(1500) => {
                        // El control no manda el reporte común: quedarse con el nativo.
                        common_in = Notify::Off;
                        mode = Mode::Side;
                        elog(format!("entrada a {side_hz:.0} reportes/s (nativo)"));
                    }
                    _ => {}
                }

                // Sin datos: primero volver a suscribirse, luego dar la conexión por muerta.
                let silent = last_input.elapsed();
                if silent > Duration::from_millis(900) && !tried_recover {
                    tried_recover = true;
                    // Solo puede haber un suscriptor por característica: soltar antes de reabrir.
                    (common_in, side_in) = (Notify::Off, Notify::Off);
                    sleep(Duration::from_millis(60)).await;
                    if let Ok(Ok(n)) = timeout(Duration::from_millis(1500), Notify::open(&chars.side_in)).await {
                        side_in = n;
                        mode = Mode::Side;
                    }
                }
                if silent > Duration::from_millis(3000) {
                    break Err(anyhow!("el control dejó de enviar datos"));
                }
            }
        }
    };

    let reason = match &result {
        Ok(()) => "desconectado por el usuario".to_string(),
        Err(e) => e.to_string(),
    };
    let _ = engine.send(EngineMsg::Disconnected { id, reason });
    let _ = timeout(Duration::from_secs(3), dev.disconnect()).await;
    result
}
