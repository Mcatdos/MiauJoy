//! Comprobación y configuración automática del sistema (CachyOS / Arch).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const UDEV_RULES_PATH: &str = "/etc/udev/rules.d/70-miaujoy.rules";
pub const MODULES_PATH: &str = "/etc/modules-load.d/miaujoy.conf";
pub const BLUEZ_MAIN: &str = "/etc/bluetooth/main.conf";
const RULES_VERSION: &str = "# miaujoy-rules v3";

pub const UDEV_RULES: &str = r#"# miaujoy-rules v3
# Reglas de MiauJoy: permisos para crear controles virtuales y usar los Joy-Con.
KERNEL=="uinput", SUBSYSTEM=="misc", MODE="0660", GROUP="input", OPTIONS+="static_node=uinput", TAG+="uaccess"
# Joy-Con 1 (botones, sticks e IMU de hid-nintendo). El hidraw no se abre a propósito: con él,
# Steam y SDL leerían el Joy-Con por su cuenta y los juegos verían dos controles.
SUBSYSTEM=="input", ATTRS{id/vendor}=="057e", MODE="0660", GROUP="input", TAG+="uaccess"
# LEDs de jugador de los Joy-Con 1 (para elegir qué luces se encienden)
ACTION=="add", SUBSYSTEM=="leds", KERNEL=="*:player-*", RUN+="/bin/chmod 0666 /sys%p/brightness"
ACTION=="add", SUBSYSTEM=="leds", KERNEL=="*:home", RUN+="/bin/chmod 0666 /sys%p/brightness"
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Missing,
    Info,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub title: String,
    pub detail: String,
    pub status: Status,
    /// Líneas de shell (como root) que lo corrigen.
    pub fix: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SetupReport {
    pub checks: Vec<Check>,
}

impl SetupReport {
    pub fn needs_fix(&self) -> bool {
        self.checks.iter().any(|c| !c.fix.is_empty() && matches!(c.status, Status::Missing | Status::Warn))
    }
}

fn cmd_ok(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd).args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

fn cmd_out(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn exists(p: &str) -> bool {
    Path::new(p).exists()
}

fn have_cmd(name: &str) -> bool {
    std::env::var("PATH")
        .unwrap_or_else(|_| "/usr/bin:/bin".into())
        .split(':')
        .any(|d| Path::new(d).join(name).exists())
}

fn module_available(m: &str) -> bool {
    exists(&format!("/sys/module/{m}")) || cmd_ok("modinfo", &["-n", m])
}

fn kernel_version() -> (u32, u32) {
    let r = cmd_out("uname", &["-r"]);
    let mut it = r.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty());
    let a = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let b = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    (a, b)
}

/// Orden para instalar BlueZ según la distribución.
fn install_bluez_cmd() -> Option<&'static str> {
    [
        ("pacman", "pacman -S --needed --noconfirm bluez bluez-utils"),
        ("apt-get", "apt-get install -y bluez"),
        ("dnf", "dnf install -y bluez"),
        ("zypper", "zypper --non-interactive install bluez"),
        ("xbps-install", "xbps-install -Sy bluez"),
    ]
    .into_iter()
    .find(|(c, _)| have_cmd(c))
    .map(|(_, cmd)| cmd)
}

/// Conexión LE para Joy-Con 2: intervalo fijo de 7.5 ms (el mínimo del estándar). El tiempo de
/// supervisión sube de 0.42 s a 1 s para que una interferencia breve del Wi-Fi no corte el control.
const LE_PARAMS: [(&str, &str); 4] = [
    ("MinConnectionInterval", "6"),
    ("MaxConnectionInterval", "6"),
    ("ConnectionLatency", "0"),
    ("ConnectionSupervisionTimeout", "100"),
];

/// Devuelve el contenido nuevo de main.conf con la sección [LE] ajustada.
pub fn patch_main_conf(orig: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_le = false;
    let mut le_found = false;
    let mut written: Vec<&str> = Vec::new();
    let flush_missing = |out: &mut Vec<String>, written: &Vec<&str>| {
        for (k, v) in LE_PARAMS {
            if !written.contains(&k) {
                out.push(format!("{k} = {v}"));
            }
        }
    };
    for line in orig.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            if in_le {
                flush_missing(&mut out, &written);
            }
            in_le = t.eq_ignore_ascii_case("[LE]");
            if in_le {
                le_found = true;
            }
            out.push(line.to_string());
            continue;
        }
        if in_le {
            let key = t.trim_start_matches('#').split('=').next().unwrap_or("").trim();
            if let Some((k, v)) = LE_PARAMS.iter().find(|(k, _)| *k == key) {
                if !written.contains(k) {
                    out.push(format!("{k} = {v}"));
                    written.push(k);
                }
                continue;
            }
        }
        out.push(line.to_string());
    }
    if in_le {
        flush_missing(&mut out, &written);
    }
    if !le_found {
        out.push(String::new());
        out.push("[LE]".into());
        out.push("# Ajustado por MiauJoy para Joy-Con 2 (intervalo 7.5 ms)".into());
        for (k, v) in LE_PARAMS {
            out.push(format!("{k} = {v}"));
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

fn le_params_ok(conf: &str) -> bool {
    let mut in_le = false;
    let mut found = 0;
    for line in conf.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_le = t.eq_ignore_ascii_case("[LE]");
            continue;
        }
        if in_le && !t.starts_with('#') {
            if let Some((k, v)) = t.split_once('=') {
                let (k, v) = (k.trim(), v.trim());
                let ok = if k == "ConnectionSupervisionTimeout" {
                    v.parse::<u32>().is_ok_and(|n| (42..=3200).contains(&n))
                } else {
                    LE_PARAMS.contains(&(k, v))
                };
                found += ok as usize;
            }
        }
    }
    found == LE_PARAMS.len()
}

pub fn run_checks() -> SetupReport {
    let mut checks = Vec::new();
    let has_pacman = have_cmd("pacman");

    // 1. BlueZ
    let bluez = exists("/usr/lib/bluetooth/bluetoothd") || have_cmd("bluetoothctl");
    checks.push(Check {
        title: "BlueZ (pila Bluetooth)".into(),
        detail: if bluez { "Instalado".into() } else { "No instalado".into() },
        status: if bluez { Status::Ok } else { Status::Missing },
        fix: if bluez { vec![] } else { install_bluez_cmd().map(|c| vec![c.to_string()]).unwrap_or_default() },
    });

    // 2. Servicio bluetooth
    let systemd = exists("/run/systemd/system");
    let active = !systemd || cmd_out("systemctl", &["is-active", "bluetooth"]) == "active";
    let enabled = !systemd || cmd_out("systemctl", &["is-enabled", "bluetooth"]) == "enabled";
    checks.push(Check {
        title: "Servicio bluetooth".into(),
        detail: format!(
            "{} · {}",
            if active { "en ejecución" } else { "detenido" },
            if enabled { "arranca con el sistema" } else { "no arranca solo" }
        ),
        status: if active && enabled { Status::Ok } else { Status::Missing },
        fix: if active && enabled {
            vec![]
        } else {
            vec!["systemctl enable --now bluetooth.service".into()]
        },
    });

    // 3. Adaptador y rfkill
    let adapters: Vec<String> = std::fs::read_dir("/sys/class/bluetooth")
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with("hci")).collect())
        .unwrap_or_default();
    let mut blocked = false;
    if let Ok(rd) = std::fs::read_dir("/sys/class/rfkill") {
        for e in rd.flatten() {
            let p = e.path();
            if std::fs::read_to_string(p.join("type")).unwrap_or_default().trim() == "bluetooth" {
                let soft = std::fs::read_to_string(p.join("soft")).unwrap_or_default().trim() == "1";
                let hard = std::fs::read_to_string(p.join("hard")).unwrap_or_default().trim() == "1";
                blocked |= soft || hard;
            }
        }
    }
    checks.push(Check {
        title: "Adaptador Bluetooth".into(),
        detail: if adapters.is_empty() {
            "No se detectó ninguno: hace falta Bluetooth 4.0 o superior".into()
        } else if blocked {
            format!("{} bloqueado por rfkill", adapters.join(", "))
        } else {
            format!("{} disponible", adapters.join(", "))
        },
        status: if adapters.is_empty() {
            Status::Missing
        } else if blocked {
            Status::Warn
        } else {
            Status::Ok
        },
        fix: if blocked { vec!["rfkill unblock bluetooth".into()] } else { vec![] },
    });

    // 4. Parámetros LE para Joy-Con 2
    let main_conf = std::fs::read_to_string(BLUEZ_MAIN).unwrap_or_default();
    let le_ok = le_params_ok(&main_conf);
    let mut le_fix = vec![];
    if !le_ok {
        let patched = patch_main_conf(&main_conf);
        le_fix.push("mkdir -p /etc/bluetooth".into());
        le_fix.push(format!("[ -f {BLUEZ_MAIN} ] && cp -n {BLUEZ_MAIN} {BLUEZ_MAIN}.miaujoy.bak || true"));
        le_fix.push(format!("cat > {BLUEZ_MAIN} <<'MIAUJOY_EOF'\n{patched}MIAUJOY_EOF"));
        le_fix.push("RESTART_BT=1".into());
    }
    checks.push(Check {
        title: "Latencia de Joy-Con 2 (BlueZ [LE])".into(),
        detail: if le_ok {
            "Intervalo de conexión de 7.5 ms configurado".into()
        } else {
            "Con los valores por defecto la entrada llega con retraso y el giroscopio a saltos".into()
        },
        status: if le_ok { Status::Ok } else { Status::Warn },
        fix: le_fix,
    });

    // 5. uinput
    let uinput_mod = module_available("uinput") || exists("/dev/uinput");
    let uinput_rw = crate::vdev::uinput_available();
    let rules = std::fs::read_to_string(UDEV_RULES_PATH).unwrap_or_default();
    let rules_ok = rules.contains(RULES_VERSION);
    checks.push(Check {
        title: "Controles virtuales (/dev/uinput)".into(),
        detail: if uinput_rw && !rules_ok {
            "Listo para jugar; falta actualizar la regla de Joy-Con 1".into()
        } else if uinput_rw {
            "Con permiso de escritura".into()
        } else if uinput_mod {
            "Existe pero sin permiso para tu usuario".into()
        } else {
            "Módulo uinput no cargado".into()
        },
        // Con permiso ya se puede jugar; la regla propia solo añade las luces del Joy-Con 1.
        status: match (uinput_rw, rules_ok) {
            (true, true) => Status::Ok,
            // La regla de versiones anteriores hacía que algunos juegos vieran el Joy-Con 1 doble.
            (true, false) if !rules.is_empty() => Status::Warn,
            (true, false) => Status::Info,
            _ => Status::Missing,
        },
        fix: if uinput_rw && rules_ok {
            vec![]
        } else {
            vec![
                format!("cat > {UDEV_RULES_PATH} <<'MIAUJOY_EOF'\n{UDEV_RULES}MIAUJOY_EOF"),
                format!("printf 'uinput\\nhid_nintendo\\n' > {MODULES_PATH}"),
                "modprobe uinput || true".into(),
                "udevadm control --reload-rules".into(),
                "udevadm trigger --subsystem-match=misc --subsystem-match=input --subsystem-match=hidraw".into(),
                "udevadm trigger --action=add --subsystem-match=leds".into(),
                "udevadm settle --timeout=5 || true".into(),
            ]
        },
    });

    // 6. Driver de Joy-Con 1
    let hn = module_available("hid_nintendo");
    let hn_loaded = exists("/sys/module/hid_nintendo");
    checks.push(Check {
        title: "Driver de Joy-Con 1 (hid-nintendo)".into(),
        detail: if hn_loaded {
            "Cargado".into()
        } else if hn {
            "Disponible, se cargará al conectar".into()
        } else {
            "No disponible en este kernel".into()
        },
        status: if hn { Status::Ok } else { Status::Warn },
        fix: if hn && !hn_loaded { vec!["modprobe hid_nintendo || true".into()] } else { vec![] },
    });

    // 7. Joy-Con 2 por BLE: lo maneja MiauJoy en espacio de usuario.
    let (kmaj, kmin) = kernel_version();
    let k74 = kmaj > 7 || (kmaj == 7 && kmin >= 4);
    checks.push(Check {
        title: "Driver de Joy-Con 2".into(),
        detail: if k74 {
            format!("Kernel {kmaj}.{kmin}: hid-switch2 da soporte por USB; por Bluetooth lo controla MiauJoy")
        } else {
            format!("Kernel {kmaj}.{kmin}: MiauJoy implementa el protocolo BLE completo, no hace falta driver extra")
        },
        status: Status::Ok,
        fix: vec![],
    });

    // 8. Conflictos
    let joycond = cmd_out("systemctl", &["is-active", "joycond"]) == "active";
    checks.push(Check {
        title: "Conflicto: joycond".into(),
        detail: if joycond {
            "joycond está activo y pelea por los Joy-Con 1 (LEDs y emparejado)".into()
        } else {
            "No activo".into()
        },
        status: if joycond { Status::Warn } else { Status::Ok },
        fix: if joycond { vec!["systemctl disable --now joycond".into()] } else { vec![] },
    });
    let sw2_plugin = has_pacman && cmd_ok("pacman", &["-Qq", "bluez-switch2"]);
    let sw2_mod = exists("/sys/module/hid_switch2");
    checks.push(Check {
        title: "Conflicto: bluez-switch2 / hid_switch2".into(),
        detail: if sw2_plugin {
            "El plugin bluez-switch2 toma los Joy-Con 2 antes que MiauJoy; desinstálalo o no uses ambos".into()
        } else if sw2_mod {
            "Módulo hid_switch2 cargado (solo afecta a USB, sin conflicto por Bluetooth)".into()
        } else {
            "No instalado".into()
        },
        status: if sw2_plugin { Status::Warn } else { Status::Ok },
        fix: vec![],
    });

    SetupReport { checks }
}

/// Genera el script que corrige todo lo que falta.
pub fn build_fix_script(r: &SetupReport) -> String {
    let mut s = String::from("#!/bin/bash\n# Generado por MiauJoy\nset -u\nRESTART_BT=0\n");
    for c in &r.checks {
        if c.fix.is_empty() || matches!(c.status, Status::Ok) {
            continue;
        }
        s.push_str(&format!("echo '>> {}'\n", c.title.replace('\'', "")));
        for l in &c.fix {
            s.push_str(l);
            s.push('\n');
        }
    }
    s.push_str("if [ \"$RESTART_BT\" = 1 ]; then systemctl restart bluetooth.service; fi\necho 'Listo.'\n");
    s
}

/// Ejecuta un script como root. Viaja por la entrada estándar: así no queda ningún archivo
/// temporal que otro usuario pudiera cambiar antes de que se ejecute con privilegios.
pub fn run_as_root(script: &str, terminal: bool) -> Result<String, String> {
    let is_root = unsafe { libc::geteuid() } == 0;
    let (prog, args): (&str, &[&str]) = if is_root {
        ("bash", &["-s"])
    } else if terminal && have_cmd("sudo") {
        ("sudo", &["bash", "-s"])
    } else {
        ("pkexec", &["/bin/bash", "-s"])
    };
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(if terminal { Stdio::inherit() } else { Stdio::piped() })
        .spawn()
        .map_err(|e| format!("no se pudo ejecutar {prog}: {e}"))?;
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(script.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    match out.status.code() {
        Some(0) => Ok(text),
        Some(126) => Err("Autorización cancelada".into()),
        Some(127) => Err(
            "No hay un agente de autorización gráfico. Abre una terminal y ejecuta: ~/.local/bin/miaujoy --install".into(),
        ),
        _ => Err(text),
    }
}

/// Aplica todo lo que falta (pide la contraseña una vez).
pub fn run_fix(r: &SetupReport, terminal: bool) -> Result<String, String> {
    run_as_root(&build_fix_script(r), terminal)
}

pub fn restart_bluetooth() -> Result<String, String> {
    run_as_root("systemctl restart bluetooth.service", false).map(|_| "Servicio bluetooth reiniciado".into())
}

/// Recarga el driver hid-nintendo (útil si un Joy-Con 1 conecta pero no aparece).
pub fn reload_hid_nintendo() -> Result<String, String> {
    run_as_root("modprobe -r hid_nintendo; modprobe hid_nintendo", false).map(|_| "Driver hid-nintendo recargado".into())
}

// ------------------------------------------------------------------ instalación por usuario

const DESKTOP: &str = include_str!("../packaging/miaujoy.desktop");
const ICON: &[u8] = include_bytes!("../packaging/miaujoy.svg");

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

fn data_home() -> PathBuf {
    match std::env::var("XDG_DATA_HOME") {
        Ok(x) if !x.is_empty() => PathBuf::from(x),
        _ => home().join(".local/share"),
    }
}

pub fn installed_path() -> PathBuf {
    home().join(".local/bin/miaujoy")
}

/// Ruta del AppImage en ejecución, si la app se abrió desde uno.
pub fn appimage() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file())
}

/// ¿Conviene ofrecer la instalación? (se abrió desde un AppImage suelto, p. ej. en Descargas)
pub fn needs_install() -> bool {
    appimage().is_some_and(|a| std::fs::canonicalize(&a).ok() != std::fs::canonicalize(installed_path()).ok())
}

/// Copia el AppImage a ~/.local/bin/miaujoy y lo añade al menú de aplicaciones.
pub fn install_user() -> Result<String, String> {
    let src = appimage().ok_or("solo se puede instalar desde el AppImage")?;
    let dst = installed_path();
    let e = |e: std::io::Error| e.to_string();
    let icon = data_home().join("icons/hicolor/scalable/apps/miaujoy.svg");
    let menu = data_home().join("applications/miaujoy.desktop");
    for p in [&dst, &icon, &menu] {
        std::fs::create_dir_all(p.parent().unwrap()).map_err(e)?;
    }
    if std::fs::canonicalize(&src).ok() != std::fs::canonicalize(&dst).ok() {
        // Copiar al lado y renombrar: nunca queda a medias aunque se corte la luz.
        let tmp = dst.with_extension("nuevo");
        std::fs::copy(&src, &tmp).map_err(e)?;
        std::fs::rename(&tmp, &dst).map_err(e)?;
    }
    std::fs::write(&icon, ICON).map_err(e)?;
    std::fs::write(&menu, DESKTOP.replace("Exec=miaujoy", &format!("Exec=\"{}\"", dst.display()))).map_err(e)?;
    let _ = Command::new("update-desktop-database").arg(menu.parent().unwrap()).output();
    if autostart_path().exists() {
        let _ = set_autostart(true); // que apunte a la copia instalada
    }
    Ok(format!("Instalado en {} y añadido al menú de aplicaciones", dst.display()))
}

/// Deshace la instalación. La configuración del usuario (~/.config/miaujoy) se conserva.
pub fn uninstall(terminal: bool) -> Result<String, String> {
    let _ = std::fs::remove_file(data_home().join("applications/miaujoy.desktop"));
    let _ = std::fs::remove_file(data_home().join("icons/hicolor/scalable/apps/miaujoy.svg"));
    let _ = std::fs::remove_file(autostart_path());
    let _ = std::fs::remove_file(installed_path());
    run_as_root(
        &format!(
            "rm -f {UDEV_RULES_PATH} {MODULES_PATH}\n\
             [ -f {BLUEZ_MAIN}.miaujoy.bak ] && mv {BLUEZ_MAIN}.miaujoy.bak {BLUEZ_MAIN}\n\
             udevadm control --reload-rules\nexit 0\n"
        ),
        terminal,
    )?;
    Ok("MiauJoy desinstalado; tu configuración sigue en ~/.config/miaujoy".into())
}

/// Instala y prepara el sistema de una vez.
pub fn install_all(terminal: bool) -> Result<String, String> {
    let mut msg = Vec::new();
    if appimage().is_some() {
        msg.push(install_user()?);
    }
    let r = run_checks();
    if r.needs_fix() || r.checks.iter().any(|c| c.status == Status::Info && !c.fix.is_empty()) {
        run_fix(&r, terminal)?;
        // Comprobar de verdad cómo quedó en vez de darlo por hecho.
        let left: Vec<_> = run_checks().checks.into_iter().filter(|c| c.status == Status::Missing).collect();
        if left.is_empty() {
            msg.push("Sistema configurado: ya puedes conectar tus Joy-Con".into());
        } else {
            let l: Vec<_> = left.iter().map(|c| format!("{} ({})", c.title, c.detail)).collect();
            msg.push(format!("Todavía falta: {}. Si acabas de actualizar el kernel, reinicia la PC", l.join("; ")));
        }
    }
    if msg.is_empty() {
        msg.push("Todo estaba listo".into());
    }
    Ok(msg.join(". "))
}

// ------------------------------------------------------------------ inicio automático

pub fn autostart_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::PathBuf::from(home).join(".config/autostart/miaujoy.desktop")
}

pub fn set_autostart(on: bool) -> std::io::Result<()> {
    let p = autostart_path();
    if !on {
        let _ = std::fs::remove_file(&p);
        return Ok(());
    }
    let exe = [Some(installed_path()).filter(|p| p.exists()), appimage(), std::env::current_exe().ok()]
        .into_iter()
        .flatten()
        .next()
        .unwrap_or_default();
    let exe = exe.display();
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(
        &p,
        format!(
            "[Desktop Entry]\nType=Application\nName=MiauJoy\nComment=Joy-Con en segundo plano\nExec=\"{exe}\" --hidden\nIcon=miaujoy\nX-GNOME-Autostart-enabled=true\n"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_adds_section() {
        let s = patch_main_conf("[General]\nName = PC\n");
        assert!(s.contains("[LE]"));
        assert!(le_params_ok(&s));
    }

    #[test]
    fn patch_replaces_commented() {
        let src = "[General]\n[LE]\n#MinConnectionInterval=7\n#MaxConnectionInterval=9\nAutoconnecttimeout=10\n[GATT]\nCache = always\n";
        let s = patch_main_conf(src);
        assert!(le_params_ok(&s));
        assert!(s.contains("Cache = always"));
        assert!(s.contains("Autoconnecttimeout=10"));
        assert_eq!(s.matches("[LE]").count(), 1);
    }

    #[test]
    fn supervision_from_older_versions_is_accepted() {
        let old = "[LE]\nMinConnectionInterval=6\nMaxConnectionInterval=6\nConnectionLatency=0\nConnectionSupervisionTimeout=42\n";
        assert!(le_params_ok(old));
        assert!(!le_params_ok(&old.replace("Interval=6", "Interval=24")));
    }

    #[test]
    fn script_has_eof() {
        let mut r = SetupReport::default();
        r.checks.push(Check { title: "x".into(), detail: "".into(), status: Status::Missing, fix: vec!["echo hi".into()] });
        let s = build_fix_script(&r);
        assert!(s.contains("echo hi"));
    }
}
