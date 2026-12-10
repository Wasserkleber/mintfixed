//! Native (DLL) mods: a profile entry whose local path ends in `.dll`. See `docs/native_mods.md`.
//!
//! A native mod is arbitrary code with the user's full rights. MINT only installs one the user
//! explicitly trusted, recorded as path + SHA-256 in the config, so a changed file is untrusted
//! again. Integration copies each trusted DLL into `Binaries/Win64/mint_native/` and lists it in
//! `mint_installed.txt` (`sha256<TAB>file name` per line, in load order); the hook loads from there.
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use fs_err as fs;
use mint_lib::DRGInstallation;
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::installation::report::SkippedMod;
use crate::integrate::IntegrationError;
use crate::providers::{ModInfo, ModSpecification};

pub const DIR: &str = "mint_native";
const MANIFEST: &str = "mint_installed.txt";

pub fn is_native(info: &ModInfo) -> bool {
    is_native_spec(&info.spec)
}

pub fn is_native_spec(spec: &ModSpecification) -> bool {
    let url = spec.url.split(['?', '#']).next().unwrap_or(&spec.url);
    url.to_ascii_lowercase().ends_with(".dll")
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    Ok(hex::encode(Sha256::digest(fs::read(path)?)))
}

/// Is the DLL at `path`, whose contents hash to `sha`, trusted?
pub fn is_trusted(
    trusted: &BTreeMap<String, String>,
    expert: bool,
    path: &str,
    sha: Option<&str>,
) -> bool {
    trusted
        .get(path)
        .is_some_and(|t| expert || sha.is_some_and(|s| s.eq_ignore_ascii_case(t)))
}

/// A native mod ready to install: file name in the game folder, source, hash.
pub struct Trusted {
    pub info: ModInfo,
    pub path: std::path::PathBuf,
    pub sha256: String,
}

/// Keep the native mods the user trusted; every other one goes into `skipped`, loudly.
pub fn filter_trusted(
    trusted: &BTreeMap<String, String>,
    expert: bool,
    native: Vec<(ModInfo, std::path::PathBuf)>,
    skipped: &mut Vec<SkippedMod>,
) -> Vec<Trusted> {
    let mut out = Vec::new();
    for (info, path) in native {
        let mut skip = |reason| {
            warn!("native mod {} NOT installed: {reason}", path.display());
            skipped.push(SkippedMod {
                name: info.name.clone(),
                location: path.display().to_string(),
                reason,
            });
        };
        if info.provider != "file" {
            skip("native DLL mods must be local files");
            continue;
        }
        let sha = match sha256_file(&path) {
            Ok(sha) => sha,
            Err(_) => {
                skip("native DLL could not be read");
                continue;
            }
        };
        if !is_trusted(trusted, expert, &info.spec.url, Some(&sha)) {
            skip("native DLL not trusted (never reviewed, or the file changed since)");
            continue;
        }
        warn!(
            "native mod {} (sha256 {sha}) will be installed: it runs as native code with your full rights, at your own risk",
            path.display()
        );
        out.push(Trusted {
            info,
            path,
            sha256: sha,
        });
    }
    out
}

fn err(msg: String) -> IntegrationError {
    IntegrationError::GenericError { msg }
}

/// Make `mint_native/` hold exactly `mods`. Only files MINT placed (listed in the manifest) are
/// removed; a foreign file of the same name is refused unless it is the same bytes. Each mod's
/// data folder is kept.
pub fn sync(
    installation: &DRGInstallation,
    mods: &[(&Path, &str)],
) -> Result<(), IntegrationError> {
    let dir = installation.binaries_directory().join(DIR);
    let manifest = dir.join(MANIFEST);
    let old: Vec<String> = match fs::read_to_string(&manifest) {
        Ok(text) => text
            .lines()
            .filter_map(|l| l.split_once('\t').map(|(_, name)| name.to_string()))
            .collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let managed = |name: &str| old.iter().any(|o| o.eq_ignore_ascii_case(name));

    let mut names: Vec<String> = Vec::new();
    for &(path, sha) in mods {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| err(format!("bad native mod path {}", path.display())))?;
        if names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            return Err(err(format!("two native mods are both named {name}")));
        }
        let target = dir.join(&name);
        if !managed(&name) && target.exists() && sha256_file(&target)? != sha {
            return Err(err(format!(
                "{} already exists and was not installed by MINT; remove or rename it",
                target.display()
            )));
        }
        names.push(name);
    }

    for name in &old {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            match fs::remove_file(dir.join(name)) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
    }
    if mods.is_empty() {
        match fs::remove_file(&manifest) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        std::fs::remove_dir(&dir).ok(); // Only when empty: data folders stay.
        return Ok(());
    }

    fs::create_dir_all(&dir)?;
    let mut lines = Vec::new();
    for (&(path, sha), name) in mods.iter().zip(&names) {
        let target = dir.join(name);
        if sha256_file(&target).ok().as_deref() != Some(sha) {
            fs::copy(path, &target)?;
        }
        lines.push(format!("{sha}\t{name}"));
    }
    fs::write(&manifest, lines.join("\n"))?;
    info!(
        "native mods: {} DLL(s) installed into {}",
        mods.len(),
        dir.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_lib::DRGInstallationType;

    #[test]
    fn trust_is_by_path_and_hash_unless_expert() {
        let trusted = BTreeMap::from([("C:/m/a.dll".to_string(), "abc".to_string())]);
        assert!(is_trusted(&trusted, false, "C:/m/a.dll", Some("ABC")));
        assert!(!is_trusted(&trusted, false, "C:/m/a.dll", Some("def")));
        assert!(is_trusted(&trusted, true, "C:/m/a.dll", Some("def")));
        assert!(!is_trusted(&trusted, true, "C:/m/b.dll", Some("abc")));
        assert!(is_native_spec(&ModSpecification::new("C:/m/A.DLL".into())));
        assert!(!is_native_spec(&ModSpecification::new(
            "C:/m/a.dll.zip".into()
        )));
    }

    #[test]
    fn sync_installs_and_removes_only_its_own_files() {
        let tmp = tempfile::tempdir().unwrap();
        let installation = DRGInstallation {
            root: tmp.path().join("FSD"),
            installation_type: DRGInstallationType::Steam,
        };
        let dir = installation.binaries_directory().join(DIR);
        let src = tmp.path().join("a.dll");
        fs::write(&src, b"MZ a").unwrap();
        let sha_a = sha256_file(&src).unwrap();
        sync(&installation, &[(&src, &sha_a)]).unwrap();
        assert_eq!(fs::read(dir.join("a.dll")).unwrap(), b"MZ a");
        assert_eq!(
            fs::read_to_string(dir.join(MANIFEST)).unwrap(),
            format!("{sha_a}\ta.dll")
        );

        // A foreign file of another mod's name is refused, and kept.
        let b = tmp.path().join("b.dll");
        fs::write(&b, b"MZ b").unwrap();
        fs::write(dir.join("b.dll"), b"hand placed").unwrap();
        let sha_b = sha256_file(&b).unwrap();
        assert!(sync(&installation, &[(&b, &sha_b)]).is_err());
        assert_eq!(fs::read(dir.join("b.dll")).unwrap(), b"hand placed");

        // Removing every mod deletes MINT's copy and manifest, keeps the foreign file and data.
        fs::create_dir_all(dir.join("a")).unwrap();
        sync(&installation, &[]).unwrap();
        assert!(!dir.join("a.dll").exists());
        assert!(!dir.join(MANIFEST).exists());
        assert!(dir.join("b.dll").exists());
        assert!(dir.join("a").exists());
    }
}
