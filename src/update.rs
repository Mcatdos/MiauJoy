//! Actualización automática del AppImage desde GitHub (repositorio público, sin token).
//!
//! `release/manifest.json` dice versión, tamaño y SHA-256; el AppImage nuevo solo sustituye al
//! actual si los tres coinciden.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;

const BASE: &str = "https://raw.githubusercontent.com/Mcatdos/MiauJoy/main/release";
const MAX_SIZE: u64 = 64 * 1024 * 1024;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    file: String,
    size: u64,
    sha256: String,
}

pub enum Outcome {
    UpToDate,
    Updated(String),
    /// Hay versión nueva pero no se está usando el AppImage.
    Available(String),
}

fn parse_version(v: &str) -> Option<[u32; 3]> {
    let mut it = v.trim().split('.').map(|x| x.parse().ok());
    let out = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(out)
}

fn newer(remote: &str, local: &str) -> bool {
    matches!((parse_version(remote), parse_version(local)), (Some(r), Some(l)) if r > l)
}

fn base() -> String {
    std::env::var("MIAUJOY_UPDATE_URL").unwrap_or_else(|_| BASE.into())
}

fn curl(url: &str, extra: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--retry", "2", "--connect-timeout", "10", "-m", "180"])
        .args(extra)
        .arg(url)
        .output()
        .map_err(|e| format!("no se pudo usar curl: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!("no se pudo descargar: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Comprueba que los bytes son exactamente el AppImage anunciado.
fn verify(data: &[u8], m: &Manifest) -> Result<(), String> {
    if data.len() as u64 != m.size || data.get(..4) != Some(b"\x7fELF") || data.get(8..11) != Some(b"AI\x02") {
        return Err("la descarga llegó incompleta; inténtalo en unos minutos".into());
    }
    let sum: String = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
    if !sum.eq_ignore_ascii_case(m.sha256.trim()) {
        return Err("la descarga no coincide con la publicada; inténtalo en unos minutos".into());
    }
    Ok(())
}

pub fn check(appimage: Option<&Path>) -> Result<Outcome, String> {
    let base = base();
    let m: Manifest = serde_json::from_slice(&curl(&format!("{base}/manifest.json"), &[])?)
        .map_err(|e| format!("manifiesto inválido: {e}"))?;
    if !newer(&m.version, env!("CARGO_PKG_VERSION")) {
        return Ok(Outcome::UpToDate);
    }
    let Some(target) = appimage else {
        return Ok(Outcome::Available(m.version));
    };
    if m.file.contains('/') || m.size > MAX_SIZE {
        return Err("manifiesto inválido".into());
    }
    let data = curl(&format!("{base}/{}", m.file), &["--max-filesize", &m.size.to_string()])?;
    verify(&data, &m)?;

    use std::os::unix::fs::PermissionsExt;
    let tmp = target.with_extension("nuevo");
    let write = || -> std::io::Result<()> {
        std::fs::write(&tmp, &data)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        // El programa en marcha corre desde su copia en caché: sustituir el archivo es seguro.
        std::fs::rename(&tmp, target)
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("no se pudo reemplazar {}: {e}", target.display())
    })?;
    Ok(Outcome::Updated(m.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("1.0.10", "1.0.9"));
        assert!(newer("2.0.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("basura", "1.0.0"));
        assert!(!newer("1.0.0.1", "1.0.0"));
    }

    #[test]
    fn rejects_tampered_download() {
        let mut data = b"\x7fELF\x02\x01\x01\0AI\x02 contenido".to_vec();
        let sha: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        let m = Manifest { version: "9.9.9".into(), file: "x".into(), size: data.len() as u64, sha256: sha };
        assert!(verify(&data, &m).is_ok());
        *data.last_mut().unwrap() ^= 1;
        assert!(verify(&data, &m).is_err());
        assert!(verify(&data[..10], &m).is_err());
    }
}
