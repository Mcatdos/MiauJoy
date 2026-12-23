//! Runtime AppImage tipo 2 para MiauJoy.
//!
//! Estructura del archivo: [este ELF con la marca "AI\x02" en el byte 8] + [imagen squashfs].
//! En lugar de montar con FUSE (CachyOS no trae fuse2), extrae la imagen una sola vez a
//! ~/.cache/miaujoy-appimage/<huella>/ y ejecuta AppRun. Arranques siguientes: instantáneos.
//! Compatible con --appimage-extract y --appimage-offset.

use backhand::{FilesystemReader, InnerNode};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Fin del ELF del runtime = inicio de la imagen squashfs.
fn elf_end(f: &mut File) -> io::Result<u64> {
    let mut h = [0u8; 64];
    f.seek(SeekFrom::Start(0))?;
    f.read_exact(&mut h)?;
    if &h[0..4] != b"\x7fELF" || h[4] != 2 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "no es un ELF de 64 bits"));
    }
    let shoff = u64::from_le_bytes(h[0x28..0x30].try_into().unwrap());
    let shentsize = u16::from_le_bytes([h[0x3a], h[0x3b]]) as u64;
    let shnum = u16::from_le_bytes([h[0x3c], h[0x3d]]) as u64;
    Ok(shoff + shentsize * shnum)
}

/// Huella FNV-1a del superbloque squashfs (incluye fecha de creación y tamaño).
fn fingerprint(f: &mut File, off: u64) -> io::Result<String> {
    let mut sb = [0u8; 96];
    f.seek(SeekFrom::Start(off))?;
    f.read_exact(&mut sb)?;
    if &sb[0..4] != b"hsqs" {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "no se encontró la imagen squashfs"));
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in sb {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    Ok(format!("{hash:016x}"))
}

fn extract(exe: &Path, off: u64, dest: &Path) -> Result<(), String> {
    let f = File::open(exe).map_err(|e| e.to_string())?;
    let fs_reader = FilesystemReader::from_reader_with_offset(BufReader::new(f), off).map_err(|e| e.to_string())?;
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    for node in fs_reader.files() {
        let rel = node.fullpath.strip_prefix("/").unwrap_or(&node.fullpath);
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = dest.join(rel);
        let mode = (node.header.permissions as u32) & 0o7777;
        match &node.inner {
            InnerNode::Dir(_) => {
                fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                let _ = fs::set_permissions(&out, fs::Permissions::from_mode(mode | 0o700));
            }
            InnerNode::File(file) => {
                if let Some(p) = out.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                let mut w = File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
                let mut r = fs_reader.file(file).reader();
                io::copy(&mut r, &mut w).map_err(|e| e.to_string())?;
                w.flush().map_err(|e| e.to_string())?;
                fs::set_permissions(&out, fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())?;
            }
            InnerNode::Symlink(l) => {
                let _ = fs::remove_file(&out);
                symlink(&l.link, &out).map_err(|e| e.to_string())?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn cache_root() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_CACHE_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("miaujoy-appimage");
        }
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".cache/miaujoy-appimage")
}

fn main() -> ExitCode {
    let exe = match fs::read_link("/proc/self/exe") {
        Ok(p) => p,
        Err(e) => {
            eprintln!("AppImage: no se pudo localizar el ejecutable: {e}");
            return ExitCode::from(1);
        }
    };
    let mut f = match File::open(&exe) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("AppImage: {e}");
            return ExitCode::from(1);
        }
    };
    let off = match elf_end(&mut f) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("AppImage: {e}");
            return ExitCode::from(1);
        }
    };
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("--appimage-offset") => {
            println!("{off}");
            return ExitCode::SUCCESS;
        }
        Some("--appimage-extract") => {
            let dest = PathBuf::from("squashfs-root");
            return match extract(&exe, off, &dest) {
                Ok(()) => {
                    println!("Extraído en {}", dest.display());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("AppImage: error al extraer: {e}");
                    ExitCode::from(1)
                }
            };
        }
        _ => {}
    }

    let fp = match fingerprint(&mut f, off) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("AppImage: {e}");
            return ExitCode::from(1);
        }
    };
    drop(f);
    let root = cache_root();
    let target = root.join(&fp);
    if !target.join(".complete").exists() {
        let tmp = root.join(format!(".tmp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        if let Err(e) = extract(&exe, off, &tmp) {
            eprintln!("AppImage: error al preparar la aplicación: {e}");
            let _ = fs::remove_dir_all(&tmp);
            return ExitCode::from(1);
        }
        let _ = File::create(tmp.join(".complete"));
        let _ = fs::remove_dir_all(&target);
        if fs::rename(&tmp, &target).is_err() {
            // Otra instancia ganó la carrera; usar la suya.
            let _ = fs::remove_dir_all(&tmp);
        }
        // Borrar versiones antiguas para no acumular espacio.
        if let Ok(rd) = fs::read_dir(&root) {
            for e in rd.flatten() {
                let p = e.path();
                if p != target && !p.file_name().map(|n| n.to_string_lossy().starts_with(".tmp-")).unwrap_or(false) {
                    let _ = fs::remove_dir_all(p);
                }
            }
        }
    }

    let err = Command::new(target.join("AppRun"))
        .args(&args[1..])
        .env("APPIMAGE", &exe)
        .env("APPDIR", &target)
        .env("ARGV0", args.first().cloned().unwrap_or_default())
        .env("OWD", std::env::current_dir().unwrap_or_default())
        .exec();
    eprintln!("AppImage: no se pudo ejecutar AppRun: {err}");
    ExitCode::from(1)
}
