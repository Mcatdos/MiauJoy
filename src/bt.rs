//! Gestor Bluetooth (BlueZ vía D-Bus): búsqueda, conexión, reconexión y reparación.

use crate::config::Config;
use crate::engine::EngineMsg;
use crate::jc2::{self, Jc2Params};
use crate::jc2_proto::{self, AdvTarget};
use crate::model::{Gen, ScanItem, Shared, Side};
use bluer::{Adapter, AdapterEvent, Address, Device, DiscoveryFilter, DiscoveryTransport};
use crossbeam_channel::Sender;
use futures::{Stream, StreamExt};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time::timeout;

#[derive(Debug, Clone)]
pub enum BtCmd {
    StartScan,
    StopScan,
    Connect(String),
    Disconnect(String),
    Forget(String),
    /// Borra el dispositivo de BlueZ (incluida su caché GATT) para volver a vincularlo.
    Repair(String),
    ResetAdapter,
    /// Volver a elegir adaptador (cambió la configuración).
    ReselectAdapter,
}

/// El Mutex solo sirve para que el gestor sea `Sync`; siempre se usa con acceso exclusivo.
type DiscStream = std::sync::Mutex<Pin<Box<dyn Stream<Item = AdapterEvent> + Send>>>;
type Kind = (Gen, Side);

async fn classify(dev: &Device) -> Option<Kind> {
    if let Ok(Some(md)) = dev.manufacturer_data().await {
        if let Some(s) = md.get(&jc2_proto::NINTENDO_COMPANY_ID).and_then(|d| jc2_proto::identify_adv(d)) {
            return Some((Gen::Jc2, s));
        }
    }
    if let Ok(Some(name)) = dev.name().await {
        match name.trim() {
            "Joy-Con (L)" => return Some((Gen::Jc1, Side::Left)),
            "Joy-Con (R)" => return Some((Gen::Jc1, Side::Right)),
            _ => {}
        }
    }
    if let Ok(Some(m)) = dev.modalias().await {
        if m.vendor == 0x057e {
            match m.product as u16 {
                0x2006 => return Some((Gen::Jc1, Side::Left)),
                0x2007 => return Some((Gen::Jc1, Side::Right)),
                jc2_proto::PID_JC2_L => return Some((Gen::Jc2, Side::Left)),
                jc2_proto::PID_JC2_R => return Some((Gen::Jc2, Side::Right)),
                _ => {}
            }
        }
    }
    None
}

/// Lo que se sabe de un aparato cercano. BlueZ anuncia el objeto un instante antes de publicar
/// sus datos de fabricante, así que un «no es Joy-Con» no es firme hasta varios intentos.
#[derive(Clone, Copy)]
struct Seen {
    kind: Option<Kind>,
    at: Instant,
    tries: u8,
}

const TRIES: u8 = 4;

/// Resultado de un intento o de una sesión con un Joy-Con.
struct Done {
    addr: String,
    ran: Duration,
    /// El descubrimiento GATT de BlueZ no terminó: conviene borrar su caché.
    stuck: bool,
}

struct BtManager {
    adapter: Adapter,
    host: [u8; 6],
    engine: Sender<EngineMsg>,
    shared: Arc<RwLock<Shared>>,
    cfg: Arc<RwLock<Config>>,
    ui_scan: bool,
    disc: Option<DiscStream>,
    disc_since: Instant,
    disc_ended: Instant,
    paused_until: Option<Instant>,
    /// Desde cuándo falta algún Joy-Con 2 recordado (para buscar cada vez menos).
    missing_since: Option<Instant>,
    jc2_active: HashSet<String>,
    /// Fallos seguidos y momento del último, para espaciar los reintentos.
    fails: HashMap<String, (u32, Instant)>,
    stuck: HashMap<String, u32>,
    /// Clasificación cacheada (también los que NO son Joy-Con, para no consultarlos en cada evento).
    known: HashMap<String, Seen>,
    /// Joy-Con que están llamando a otra consola (ya se avisó en el registro).
    calling_other: HashSet<String>,
    done_tx: mpsc::UnboundedSender<Done>,
}

/// Bucle exterior: si BlueZ se reinicia o se desenchufa el adaptador, vuelve a empezar solo.
pub async fn run(
    mut rx: mpsc::UnboundedReceiver<BtCmd>,
    engine: Sender<EngineMsg>,
    shared: Arc<RwLock<Shared>>,
    cfg: Arc<RwLock<Config>>,
) {
    let mut ui_scan = false;
    loop {
        let wanted = cfg.read().global.adapter.clone();
        match open_adapter(&wanted).await {
            Ok((session, adapter, names)) => {
                {
                    let mut s = shared.write();
                    s.adapter.all = names;
                }
                let again = manage(&mut rx, &engine, &shared, &cfg, session, adapter, &mut ui_scan).await;
                if !again {
                    return;
                }
            }
            Err(msg) => {
                let mut s = shared.write();
                if s.adapter.error.as_deref() != Some(msg.as_str()) {
                    s.log(msg.clone());
                }
                s.adapter.present = false;
                s.adapter.error = Some(msg);
            }
        }
        // Las órdenes dadas sin adaptador no se pueden cumplir; solo se recuerda si se quería buscar.
        while let Ok(c) = rx.try_recv() {
            match c {
                BtCmd::StartScan => ui_scan = true,
                BtCmd::StopScan => ui_scan = false,
                _ => {}
            }
        }
        shared.write().scanning = ui_scan;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn open_adapter(wanted: &str) -> Result<(bluer::Session, Adapter, Vec<String>), String> {
    let no_bluez = |e: bluer::Error| format!("BlueZ no responde ({e}). Ve a «Sistema» y pulsa «Configurar todo».");
    let session = bluer::Session::new().await.map_err(no_bluez)?;
    let mut names = session.adapter_names().await.map_err(no_bluez)?;
    names.sort();
    let mut chosen = None;
    if names.iter().any(|n| n == wanted) {
        chosen = Some(wanted.to_string());
    } else {
        // Automático: el primero que esté encendido o, si no hay, el primero.
        for n in &names {
            if let Ok(a) = session.adapter(n) {
                if a.is_powered().await.unwrap_or(false) {
                    chosen = Some(n.clone());
                    break;
                }
            }
        }
    }
    let name = chosen
        .or_else(|| names.first().cloned())
        .ok_or("No hay adaptador Bluetooth. Conecta uno o actívalo en tu equipo.")?;
    let adapter = session.adapter(&name).map_err(|e| format!("No se pudo usar el adaptador {name}: {e}"))?;
    let _ = adapter.set_powered(true).await;
    Ok((session, adapter, names))
}

/// Atiende un adaptador hasta que desaparece (devuelve true) o la app termina (false).
async fn manage(
    rx: &mut mpsc::UnboundedReceiver<BtCmd>,
    engine: &Sender<EngineMsg>,
    shared: &Arc<RwLock<Shared>>,
    cfg: &Arc<RwLock<Config>>,
    session: bluer::Session,
    adapter: Adapter,
    ui_scan: &mut bool,
) -> bool {
    // Agente "Just Works" para vincular Joy-Con 1 sin PIN.
    let _agent = session.register_agent(bluer::agent::Agent::default()).await.ok();
    let (done_tx, mut done_rx) = mpsc::unbounded_channel();
    let now = Instant::now();
    let mut m = BtManager {
        host: adapter.address().await.map(|a| a.0).unwrap_or([0; 6]),
        adapter,
        engine: engine.clone(),
        shared: shared.clone(),
        cfg: cfg.clone(),
        ui_scan: *ui_scan,
        disc: None,
        disc_since: now,
        disc_ended: now - Duration::from_secs(3600),
        paused_until: None,
        missing_since: None,
        jc2_active: HashSet::new(),
        fails: HashMap::new(),
        stuck: HashMap::new(),
        known: HashMap::new(),
        calling_other: HashSet::new(),
        done_tx,
    };
    m.refresh_adapter().await;
    m.log(format!("Bluetooth listo ({})", m.adapter.name()));
    m.ensure_discovery().await;

    let mut lost = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(700));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let again = loop {
        tokio::select! {
            cmd = rx.recv() => {
                match cmd {
                    None => break false,
                    Some(BtCmd::ReselectAdapter) => break true,
                    Some(cmd) => m.handle(cmd).await,
                }
            }
            ev = next_disc(&mut m.disc) => {
                match ev {
                    Some(AdapterEvent::DeviceAdded(addr)) => {
                        // Objeto nuevo en BlueZ: lo que se creía antes de esa dirección ya no vale.
                        let a = addr.to_string();
                        if m.known.get(&a).is_some_and(|s| s.kind.is_none()) {
                            m.known.remove(&a);
                        }
                        m.on_device(addr).await;
                    }
                    Some(AdapterEvent::DeviceRemoved(addr)) => {
                        let a = addr.to_string();
                        m.known.remove(&a);
                        m.shared.write().scan.retain(|s| s.address != a);
                    }
                    Some(_) => {}
                    None => m.stop_discovery(),
                }
            }
            Some(d) = done_rx.recv() => m.on_done(d).await,
            _ = tick.tick() => {
                if m.refresh_adapter().await {
                    lost = 0;
                    m.tick().await;
                } else {
                    lost += 1;
                    if lost >= 2 {
                        m.log("Se perdió el adaptador Bluetooth o BlueZ se reinició; volviendo a conectar…");
                        break true;
                    }
                }
            }
        }
    };
    *ui_scan = m.ui_scan;
    m.shared.write().connecting.clear();
    again
}

async fn next_disc(d: &mut Option<DiscStream>) -> Option<AdapterEvent> {
    match d {
        Some(s) => s.get_mut().unwrap_or_else(|e| e.into_inner()).next().await,
        None => std::future::pending().await,
    }
}

impl BtManager {
    fn log(&self, msg: impl Into<String>) {
        self.shared.write().log(msg);
    }

    /// Devuelve false si el adaptador ya no responde.
    async fn refresh_adapter(&self) -> bool {
        let Ok(powered) = self.adapter.is_powered().await else {
            return false;
        };
        let mut s = self.shared.write();
        s.adapter.present = true;
        s.adapter.powered = powered;
        if s.adapter.name != self.adapter.name() {
            s.adapter.name = self.adapter.name().to_string();
        }
        s.adapter.address = Address(self.host).to_string();
        s.adapter.error = None;
        s.scanning = self.ui_scan;
        true
    }

    fn connected_keys(&self) -> HashSet<String> {
        self.shared.read().devices.values().map(|d| d.info.key.clone()).collect()
    }

    /// Joy-Con 2 recordados que faltan por conectar.
    fn missing(&self, connected: &HashSet<String>) -> bool {
        let cfg = self.cfg.read();
        cfg.global.auto_reconnect
            && cfg
                .devices
                .iter()
                .any(|(k, d)| d.gen == Gen::Jc2 && d.remember && !connected.contains(k) && !self.jc2_active.contains(k))
    }

    /// Buscar ocupa la radio (sube la latencia de los controles conectados, y molesta al Wi-Fi y a
    /// los audífonos), así que en segundo plano se busca a ratos y cada vez menos.
    fn wants_discovery(&mut self) -> bool {
        if self.paused_until.is_some_and(|t| Instant::now() < t) || !self.shared.read().connecting.is_empty() {
            return false;
        }
        if self.ui_scan {
            return true;
        }
        let connected = self.connected_keys();
        if !self.missing(&connected) {
            self.missing_since = None;
            return false;
        }
        let waited = self.missing_since.get_or_insert_with(Instant::now).elapsed();
        let (on, off) = if waited < Duration::from_secs(90) {
            // Recién abierto, conectado o desconectado: lo normal es que el otro venga enseguida.
            (12, 1) // un ciclo completo de búsqueda de BlueZ dura 10.24 s
        } else if !connected.is_empty() {
            (3, 15)
        } else if waited < Duration::from_secs(600) {
            (12, 3)
        } else {
            (5, 15)
        };
        if self.disc.is_some() {
            self.disc_since.elapsed() < Duration::from_secs(on)
        } else {
            self.disc_ended.elapsed() >= Duration::from_secs(off)
        }
    }

    fn stop_discovery(&mut self) {
        if self.disc.take().is_some() {
            self.disc_ended = Instant::now(); // al soltar el stream BlueZ detiene la búsqueda
        }
    }

    async fn ensure_discovery(&mut self) {
        let want = self.wants_discovery();
        if !want {
            self.stop_discovery();
        } else if self.disc.is_some() {
            // Otro programa o un reinicio de BlueZ pudo detener la búsqueda sin avisar.
            if self.disc_since.elapsed() > Duration::from_secs(8) && !self.adapter.is_discovering().await.unwrap_or(true) {
                self.disc = None;
            }
        }
        if want && self.disc.is_none() {
            let filter = DiscoveryFilter {
                // Los Joy-Con 1 solo aparecen por Bluetooth clásico, que alterna con BLE y hace la
                // búsqueda más lenta: para reconectar Joy-Con 2 basta BLE.
                transport: if self.ui_scan { DiscoveryTransport::Auto } else { DiscoveryTransport::Le },
                duplicate_data: false,
                ..Default::default()
            };
            let _ = self.adapter.set_discovery_filter(filter).await;
            match self.adapter.discover_devices().await {
                Ok(s) => {
                    self.disc = Some(std::sync::Mutex::new(Box::pin(s)));
                    self.disc_since = Instant::now();
                }
                Err(e) => {
                    self.disc_ended = Instant::now();
                    self.paused_until = Some(Instant::now() + Duration::from_secs(5));
                    self.log(format!("No se pudo iniciar la búsqueda: {e}"));
                }
            }
        }
    }

    async fn tick(&mut self) {
        // Sondeo acotado: solo los Joy-Con conocidos, no todo lo que haya cerca.
        if self.disc.is_some() {
            let mut addrs: HashSet<String> =
                self.known.iter().filter(|(_, s)| s.kind.is_some() || s.tries < TRIES).map(|(a, _)| a.clone()).collect();
            addrs.extend(self.cfg.read().devices.iter().filter(|(_, d)| d.gen == Gen::Jc2).map(|(k, _)| k.clone()));
            for a in addrs {
                if let Ok(addr) = Address::from_str(&a) {
                    self.on_device(addr).await;
                }
            }
        }
        let connected = self.connected_keys();
        {
            let mut s = self.shared.write();
            s.scan.retain(|i| connected.contains(&i.address) || i.last_seen.elapsed() < Duration::from_secs(40));
        }
        self.ensure_discovery().await;
    }

    async fn on_device(&mut self, addr: Address) {
        let a = addr.to_string();
        if self.jc2_active.contains(&a) {
            return;
        }
        let Ok(dev) = self.adapter.device(addr) else { return };
        // Sin objeto en BlueZ no hay nada que clasificar: no debe contar como «no es Joy-Con».
        let Ok(rssi) = dev.rssi().await else { return };
        let seen = self.known.get(&a).copied();
        let kind = match seen {
            Some(Seen { kind: Some(k), .. }) => Some(k),
            Some(s) if s.tries >= TRIES && s.at.elapsed() < Duration::from_secs(20) => None,
            _ => {
                let kind = classify(&dev).await;
                if self.known.len() > 512 {
                    self.known.retain(|_, s| s.kind.is_some());
                }
                let tries = seen.filter(|s| s.tries < TRIES).map_or(1, |s| s.tries + 1);
                self.known.insert(a.clone(), Seen { kind, at: Instant::now(), tries });
                kind
            }
        };
        let Some((gen, side)) = kind else { return };
        // BlueZ solo publica la señal (RSSI) de lo que ha oído en esta búsqueda.
        let paired = dev.is_paired().await.unwrap_or(false);
        if rssi.is_none() && !(gen == Gen::Jc1 && paired) {
            return;
        }
        let (remembered, auto) = {
            let c = self.cfg.read();
            (c.devices.get(&a).is_some_and(|d| d.remember), c.global.auto_reconnect)
        };
        {
            let mut s = self.shared.write();
            let item = ScanItem { address: a.clone(), gen, side, rssi, paired, known: remembered, last_seen: Instant::now() };
            match s.scan.iter_mut().find(|i| i.address == a) {
                Some(i) => *i = item,
                None => s.scan.push(item),
            }
        }
        if gen != Gen::Jc2 || !remembered || !auto || self.shared.read().devices.values().any(|d| d.info.key == a) {
            return;
        }
        // ¿A quién llama? Si es a la Switch 2, no hay que robárselo.
        let target = match dev.manufacturer_data().await {
            Ok(Some(md)) => md.get(&jc2_proto::NINTENDO_COMPANY_ID).map(|d| jc2_proto::adv_target(d)),
            _ => None,
        };
        if let Some(AdvTarget::Host(h)) = target {
            if h != self.host {
                if self.calling_other.insert(a.clone()) {
                    self.log(format!("{a}: está llamando a su consola; MiauJoy no interviene (pulsa sincronización para traerlo a la PC)"));
                }
                return;
            }
        }
        self.calling_other.remove(&a);
        let ready = match self.fails.get(&a) {
            Some((n, t)) => t.elapsed() > Duration::from_secs((*n as u64 * 5).min(60)),
            None => true,
        };
        if ready {
            self.log(format!("Joy-Con 2 recordado detectado ({a}), reconectando…"));
            self.connect_jc2(a, side).await;
        }
    }

    async fn on_done(&mut self, d: Done) {
        self.jc2_active.remove(&d.addr);
        self.shared.write().connecting.retain(|a| a != &d.addr);
        self.paused_until = None;
        self.disc_ended = Instant::now() - Duration::from_secs(3600); // volver a buscar ya
        self.missing_since = None;
        if d.ran > Duration::from_secs(2) {
            // La sesión funcionó: fue un corte o el control se fue. Se puede reintentar enseguida,
            // porque si se fue a la consola su anuncio lo dirá.
            self.fails.remove(&d.addr);
            self.stuck.remove(&d.addr);
        } else {
            let n = self.fails.get(&d.addr).map(|x| x.0).unwrap_or(0) + 1;
            self.fails.insert(d.addr.clone(), (n, Instant::now()));
        }
        if d.stuck {
            let n = self.stuck.entry(d.addr.clone()).or_insert(0);
            *n += 1;
            if *n >= 2 {
                *n = 0;
                self.log(format!("{}: reparación automática (se borra su caché en BlueZ)", d.addr));
                self.purge(&d.addr).await;
                self.fails.remove(&d.addr);
            }
        }
    }

    /// Quita el dispositivo de BlueZ, con su vinculación y su caché GATT.
    async fn purge(&mut self, a: &str) {
        let Ok(addr) = Address::from_str(a) else { return };
        if let Ok(d) = self.adapter.device(addr) {
            let _ = timeout(Duration::from_secs(3), d.disconnect()).await;
        }
        let _ = self.adapter.remove_device(addr).await;
        self.known.remove(a);
        self.shared.write().scan.retain(|s| s.address != a);
    }

    async fn handle(&mut self, cmd: BtCmd) {
        match cmd {
            BtCmd::StartScan => {
                self.ui_scan = true;
                self.paused_until = None;
                self.disc = None; // reabrir con el filtro que incluye Bluetooth clásico
                self.ensure_discovery().await;
                self.shared.write().scanning = true;
                self.log("Buscando Joy-Con… mantén presionado el botón de sincronización");
            }
            BtCmd::StopScan => {
                self.ui_scan = false;
                self.stop_discovery();
                self.shared.write().scanning = false;
            }
            BtCmd::Connect(a) => {
                let saved = self.cfg.read().devices.get(&a).map(|d| (d.gen, d.side));
                match self.known.get(&a).and_then(|x| x.kind).or(saved) {
                    Some((Gen::Jc2, side)) => {
                        self.fails.remove(&a);
                        let near = self.shared.read().scan.iter().any(|s| s.address == a);
                        if near {
                            self.connect_jc2(a, side).await;
                        } else {
                            self.log(format!("{a}: todavía no se detecta; mantén pulsado su botón de sincronización"));
                        }
                    }
                    Some((Gen::Jc1, _)) => self.connect_jc1(a),
                    None => self.log(format!("{a}: no es un Joy-Con compatible")),
                }
            }
            BtCmd::Disconnect(a) => {
                // Que no se reconecte solo justo después de pedir que se desconecte.
                self.fails.insert(a.clone(), (6, Instant::now()));
                if let Some(d) = Address::from_str(&a).ok().and_then(|x| self.adapter.device(x).ok()) {
                    let _ = timeout(Duration::from_secs(3), d.disconnect()).await;
                }
            }
            BtCmd::Forget(a) | BtCmd::Repair(a) => {
                self.purge(&a).await;
                self.fails.remove(&a);
                self.stuck.remove(&a);
                self.log(format!(
                    "{a}: eliminado de BlueZ (vinculación y caché). Mantén el botón de sincronización para volver a vincularlo."
                ));
            }
            BtCmd::ResetAdapter => {
                self.log("Reiniciando el adaptador Bluetooth…");
                self.stop_discovery();
                let _ = self.adapter.set_powered(false).await;
                tokio::time::sleep(Duration::from_millis(1500)).await;
                match self.adapter.set_powered(true).await {
                    Ok(_) => self.log("Adaptador encendido de nuevo"),
                    Err(e) => self.log(format!("No se pudo encender el adaptador: {e} (¿rfkill?)")),
                }
            }
            BtCmd::ReselectAdapter => {}
        }
    }

    fn connect_jc1(&mut self, a: String) {
        let Some(dev) = Address::from_str(&a).ok().and_then(|x| self.adapter.device(x).ok()) else { return };
        // La búsqueda activa interfiere con la vinculación clásica.
        self.stop_discovery();
        self.shared.write().connecting.push(a.clone());
        let (shared, done) = (self.shared.clone(), self.done_tx.clone());
        tokio::spawn(async move {
            let log = |m: String| shared.write().log(m);
            log(format!("Vinculando Joy-Con 1 {a}…"));
            if !dev.is_paired().await.unwrap_or(false) {
                match timeout(Duration::from_secs(30), dev.pair()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => log(format!("{a}: falló la vinculación: {e}")),
                    Err(_) => log(format!("{a}: tiempo agotado al vincular")),
                }
            }
            let _ = dev.set_trusted(true).await;
            match timeout(Duration::from_secs(20), dev.connect()).await {
                Ok(Ok(())) => log(format!("{a}: conectado; esperando al driver hid-nintendo…")),
                Ok(Err(e)) => log(format!("{a}: no se pudo conectar: {e}")),
                Err(_) => log(format!("{a}: tiempo agotado al conectar")),
            }
            let _ = done.send(Done { addr: a, ran: Duration::MAX, stuck: false });
        });
    }

    async fn connect_jc2(&mut self, a: String, side: Side) {
        if self.jc2_active.contains(&a) {
            return;
        }
        let Some(dev) = Address::from_str(&a).ok().and_then(|x| self.adapter.device(x).ok()) else { return };
        self.jc2_active.insert(a.clone());
        self.missing_since = None;
        // Conectar en BLE mientras se busca suele fallar.
        self.stop_discovery();
        self.shared.write().connecting.push(a.clone());

        let host = Address(self.host).to_string();
        let params = {
            let c = self.cfg.read();
            Jc2Params {
                host_addr: (self.host != [0; 6]).then_some(self.host),
                nintendo_pairing: c.global.nintendo_pairing
                    && c.devices.get(&a).map(|d| d.paired_host != host).unwrap_or(true),
            }
        };
        let (engine, shared, done) = (self.engine.clone(), self.shared.clone(), self.done_tx.clone());
        tokio::spawn(async move {
            let log = |m: String| shared.write().log(m);
            let mut ran = Duration::ZERO;
            let mut stuck = false;
            let mut ok = false;
            for attempt in 1..=2 {
                log(format!("Conectando Joy-Con 2 {a} (intento {attempt}/2)…"));
                match link(&dev).await {
                    Ok(()) => {
                        ok = true;
                        break;
                    }
                    Err((s, e)) => {
                        stuck |= s;
                        log(format!("{a}: {e}"));
                        let _ = timeout(Duration::from_secs(3), dev.disconnect()).await;
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                }
            }
            if ok {
                shared.write().connecting.retain(|x| x != &a);
                let t0 = Instant::now();
                let res = jc2::run(dev, side, engine, params).await;
                ran = t0.elapsed();
                if let Err(e) = res {
                    log(format!("{a}: sesión terminada: {e}"));
                }
            } else {
                log(format!("{a}: no se pudo conectar. Mantén el botón de sincronización; se reintentará solo."));
            }
            let _ = done.send(Done { addr: a, ran, stuck });
        });
    }
}

/// Conecta y espera a que BlueZ conozca los servicios GATT. El bool indica si se atascó ahí.
async fn link(dev: &Device) -> Result<(), (bool, String)> {
    if !dev.is_connected().await.unwrap_or(false) {
        match timeout(Duration::from_secs(12), dev.connect()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err((false, format!("error al conectar: {e}"))),
            Err(_) => return Err((false, "tiempo agotado al conectar".into())),
        }
    }
    let t0 = Instant::now();
    while !dev.is_services_resolved().await.unwrap_or(false) {
        if !dev.is_connected().await.unwrap_or(false) {
            return Err((false, "se desconectó antes de estar listo".into()));
        }
        if t0.elapsed() > Duration::from_secs(10) {
            return Err((true, "el descubrimiento de servicios se atascó".into()));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}
