//! MiauJoy — conecta Joy-Con 2 (Switch 2) y Joy-Con (Switch 1) a Linux.

mod bt;
mod config;
mod demo;
mod engine;
mod instance;
mod jc1;
mod jc2;
mod jc2_proto;
mod model;
mod setup;
mod tray;
mod ui;
mod update;
mod vdev;

use parking_lot::{Mutex, RwLock};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub enum AppEvent {
    Show,
    Quit,
}

const HELP: &str = "\
MiauJoy: Joy-Con 2 y Joy-Con en Linux

  (sin opciones)  abre la ventana
  --hidden        inicia en la bandeja del sistema
  --headless      funciona sin ventana ni bandeja
  --install       instala la app y prepara el sistema
  --uninstall     deshace la instalación (conserva tu configuración)
  --check         muestra el estado del sistema
  --update        busca una versión nueva
  --demo          simula dos Joy-Con
  --version       muestra la versión";

fn finish(r: Result<String, String>) -> ! {
    match r {
        Ok(m) => {
            println!("{m}");
            std::process::exit(0)
        }
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(1)
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    // sudo pide la contraseña en la terminal; si no hay, se usa la ventana de autorización.
    let terminal = || std::fs::File::open("/dev/tty").is_ok();
    if has("--help") || has("-h") {
        finish(Ok(HELP.into()));
    }
    if has("--version") || has("-V") {
        finish(Ok(format!("MiauJoy {}", env!("CARGO_PKG_VERSION"))));
    }
    if has("--check") {
        for c in setup::run_checks().checks {
            println!("[{:?}] {} — {}", c.status, c.title, c.detail);
        }
        return;
    }
    if has("--install") {
        finish(setup::install_all(terminal()));
    }
    if has("--uninstall") {
        finish(setup::uninstall(terminal()));
    }
    if has("--update") {
        finish(update::check(setup::appimage().as_deref()).map(|o| match o {
            update::Outcome::UpToDate => format!("Ya tienes la última versión ({})", env!("CARGO_PKG_VERSION")),
            update::Outcome::Updated(v) => format!("Actualizado a la versión {v}"),
            update::Outcome::Available(v) => format!("Hay una versión nueva ({v}) en github.com/Mcatdos/MiauJoy"),
        }));
    }
    let Some(mut instance) = instance::acquire() else {
        println!("MiauJoy ya está abierto");
        return;
    };
    let headless = has("--headless");

    let cfg = Arc::new(RwLock::new(config::load()));
    let shared = Arc::new(RwLock::new(model::Shared::default()));
    // Con tope: si algo se atasca, la entrada se junta en vez de acumularse en memoria.
    let (etx, erx) = crossbeam_channel::bounded(1024);
    let (bt_tx, bt_rx) = tokio::sync::mpsc::unbounded_channel();
    let repaint: Arc<Mutex<Option<eframe::egui::Context>>> = Arc::new(Mutex::new(None));
    let hide_flag = Arc::new(AtomicBool::new(cfg.read().global.hide_originals));

    // Pocos hilos: el trabajo de E/S es ligero y así se ahorra RAM y energía.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("miaujoy-io")
        .enable_all()
        .build()
        .expect("runtime tokio");

    rt.spawn(bt::run(bt_rx, etx.clone(), shared.clone(), cfg.clone()));
    rt.spawn(jc1::watcher(etx.clone(), hide_flag.clone()));

    let eng = engine::Engine::new(
        erx,
        engine::EngineHandles {
            cfg: cfg.clone(),
            shared: shared.clone(),
            bt: bt_tx.clone(),
            repaint: repaint.clone(),
            hide_flag: hide_flag.clone(),
        },
    );
    std::thread::Builder::new()
        .name("miaujoy-engine".into())
        .spawn(move || eng.run())
        .expect("hilo del motor");

    {
        let shared = shared.clone();
        std::thread::spawn(move || {
            let r = setup::run_checks();
            let mut s = shared.write();
            if r.needs_fix() {
                s.log("Faltan ajustes del sistema: abre «Sistema» y pulsa «Configurar todo»");
            }
            s.setup = Some(r);
        });
    }
    if has("--demo") {
        demo::spawn(etx.clone());
    } else if cfg.read().global.auto_update {
        let shared = shared.clone();
        std::thread::spawn(move || {
            // Sin conexión no se molesta a nadie: solo se avisa si de verdad hubo cambio.
            if let Ok(update::Outcome::Updated(v)) = update::check(setup::appimage().as_deref()) {
                let mut s = shared.write();
                s.log(format!("MiauJoy se actualizó a la versión {v}; se usará al volver a abrirlo"));
                s.updated = Some(v);
            }
        });
    }

    let (app_tx, app_rx) = crossbeam_channel::unbounded::<AppEvent>();
    if let Some(l) = instance.listener.take() {
        instance::listen(l, app_tx.clone());
    }
    if headless {
        // Sin interfaz: el motor y el Bluetooth trabajan en sus hilos.
        loop {
            std::thread::park();
        }
    }
    let tray_ok = Arc::new(AtomicBool::new(false));
    if cfg.read().global.tray {
        rt.spawn(tray::spawn(app_tx.clone(), shared.clone(), bt_tx.clone(), tray_ok.clone()));
    }

    let quit = Arc::new(AtomicBool::new(false));
    let restart = Arc::new(AtomicBool::new(false));
    let handles = ui::UiHandles {
        cfg: cfg.clone(),
        shared: shared.clone(),
        engine: etx.clone(),
        bt: bt_tx.clone(),
        repaint: repaint.clone(),
        tray_ok: tray_ok.clone(),
        restart: restart.clone(),
    };

    let mut show = !(has("--hidden") || cfg.read().global.start_hidden);
    if !show {
        // Si no hay bandeja del sistema, no se puede iniciar oculto. Al iniciar sesión puede tardar.
        for _ in 0..20 {
            if tray_ok.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        show = !tray_ok.load(Ordering::Relaxed);
    }
    loop {
        if show {
            ui::run(handles.clone(), quit.clone(), app_rx.clone());
            *repaint.lock() = None;
            shared.write().ui_live = false;
            // Devolver al sistema la memoria que usaba la ventana.
            #[cfg(target_env = "gnu")]
            unsafe {
                libc::malloc_trim(0);
            }
        }
        let keep = tray_ok.load(Ordering::Relaxed) && cfg.read().global.tray;
        if quit.load(Ordering::Relaxed) || !keep {
            break;
        }
        show = match app_rx.recv() {
            Ok(AppEvent::Show) => true,
            Ok(AppEvent::Quit) | Err(_) => break,
        };
    }
    config::save(&cfg.read());
    // Al salir, el kernel destruye los dispositivos virtuales automáticamente.
    rt.shutdown_timeout(Duration::from_millis(300));
    drop(instance);
    if restart.load(Ordering::Relaxed) {
        if let Some(a) = setup::appimage() {
            use std::os::unix::process::CommandExt;
            let e = std::process::Command::new(a).exec();
            eprintln!("No se pudo reabrir: {e}");
        }
    }
}
