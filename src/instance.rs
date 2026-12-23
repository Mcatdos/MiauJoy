//! Una sola instancia: abrir la app otra vez muestra la ventana de la que ya está en marcha.

use crate::AppEvent;
use crossbeam_channel::Sender;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

fn socket_path() -> PathBuf {
    match std::env::var("XDG_RUNTIME_DIR") {
        Ok(d) if !d.is_empty() => PathBuf::from(d).join("miaujoy.sock"),
        // Sin carpeta de sesión, una propia del usuario (nunca /tmp, que es compartida).
        _ => crate::config::config_dir().join("miaujoy.sock"),
    }
}

/// Mientras exista, esta es la instancia dueña (el candado lo libera el sistema al terminar el
/// proceso, aunque sea de golpe).
pub struct Guard {
    _lock: std::fs::File,
    pub listener: Option<UnixListener>,
}

/// `None` si ya había otra instancia (y se le pidió mostrarse).
pub fn acquire() -> Option<Guard> {
    let path = socket_path();
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let lock = std::fs::File::create(path.with_extension("lock"));
    let Ok(lock) = lock else {
        // Sin dónde poner el candado: mejor abrir que no abrir. El socket queda desactivado.
        return Some(Guard { _lock: std::fs::File::open("/dev/null").ok()?, listener: None });
    };
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        // La otra puede estar arrancando todavía y no escuchar aún.
        for _ in 0..20 {
            if let Ok(mut s) = UnixStream::connect(&path) {
                let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
                let _ = s.write_all(b"show");
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        return None;
    }
    let _ = std::fs::remove_file(&path); // resto de un cierre brusco
    Some(Guard { _lock: lock, listener: UnixListener::bind(&path).ok() })
}

pub fn listen(l: UnixListener, app: Sender<AppEvent>) {
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            };
            let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
            let mut b = [0u8; 4];
            if s.read_exact(&mut b).is_ok() && &b == b"show" {
                let _ = app.send(AppEvent::Show);
            }
        }
    });
}
