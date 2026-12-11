//! Native (DLL) mods: a profile entry whose local path ends in `.dll`. See `docs/native_mods.md`.
//!
//! A native mod is arbitrary code with the user's full rights. MINT only installs one the user
//! explicitly trusted, recorded as path + SHA-256 in the config, so a changed file is untrusted
//! again. Integration copies each trusted DLL into `Binaries/Win64/mint_native/` as
//! `mintmod_<name>.dll` (so it never stands in for a system or engine DLL of the same name) and
//! lists it in `mint_installed.txt`, one `sha256<TAB>installed name<TAB>source path` line per DLL in
//! load order. The hook loads from there.
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Component, Path};

use fs_err as fs;
use mint_lib::DRGInstallation;
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::installation::report::SkippedMod;
use crate::integrate::IntegrationError;
use crate::providers::{ModInfo, ModSpecification};

pub const DIR: &str = "mint_native";
const MANIFEST: &str = "mint_installed.txt";
/// Installed names carry this prefix; the hook strips it for the mod's name and data folder.
pub const PREFIX: &str = "mintmod_";
/// A copy that could not be deleted (the game had it loaded) is renamed to this, and removed by
/// the next sync. The hook only loads manifest lines, never these.
const REVOKED: &str = ".revoked";

pub fn is_native(info: &ModInfo) -> bool {
    is_native_spec(&info.spec)
}

/// A URL loses its query and fragment; a local path is taken whole ('#' is legal in it).
pub fn is_native_spec(spec: &ModSpecification) -> bool {
    let url = if spec.url.contains("://") {
        spec.url.split(['?', '#']).next().unwrap_or(&spec.url)
    } else {
        &spec.url
    };
    url.to_ascii_lowercase().ends_with(".dll")
}

/// A manifest file name that stays inside `mint_native/`: one plain component, no drive or
/// stream (`:`), ending in `.dll`. The hook applies the same rule. `\` is refused by hand:
/// the hook reads it as a separator on Windows, while `Path` on Linux takes it as a letter.
pub fn is_safe_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(Component::Normal(n)) if n == name)
        && parts.next().is_none()
        && !name.contains([':', '\\'])
        && name.to_ascii_lowercase().ends_with(".dll")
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

/// A native mod ready to install.
pub struct Trusted {
    pub info: ModInfo,
    pub path: std::path::PathBuf,
    pub sha256: String,
}

/// What `sync` installs: the profile's path (the trust key), the file to copy, its hash.
pub type NativeFile = (String, std::path::PathBuf, String);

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

struct Line {
    sha: String,
    name: String,
    source: String,
}

/// The manifest's lines; one whose name would leave `mint_native/` is dropped with a warning.
fn read_manifest(path: &Path) -> Result<Vec<Line>, IntegrationError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    Ok(text
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            let (sha, name) = (f.next()?, f.next()?);
            if !is_safe_name(name) {
                warn!("native mods: ignoring manifest line with unsafe name {name:?}");
                return None;
            }
            Some(Line {
                sha: sha.into(),
                name: name.into(),
                source: f.next().unwrap_or_default().into(),
            })
        })
        .collect())
}

fn write_manifest(dir: &Path, lines: &[Line]) -> Result<(), IntegrationError> {
    let manifest = dir.join(MANIFEST);
    if lines.is_empty() {
        match fs::remove_file(&manifest) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        std::fs::remove_dir(dir).ok(); // Only when empty: data folders stay.
        return Ok(());
    }
    let text: Vec<_> = lines
        .iter()
        .map(|l| format!("{}\t{}\t{}", l.sha, l.name, l.source))
        .collect();
    fs::write(&manifest, text.join("\n"))?;
    Ok(())
}

/// Delete a copy MINT placed; if the running game holds it, rename it aside so it never loads
/// again and the next sync deletes it.
fn remove_copy(path: &Path) -> Result<(), IntegrationError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => {
            let mut aside = path.as_os_str().to_owned();
            aside.push(REVOKED);
            fs::rename(path, aside)?;
            Ok(())
        }
    }
}

/// Make `mint_native/` hold exactly `mods`. Only files MINT placed (listed in the manifest) are
/// removed; a foreign file of the same name is refused unless it is the same bytes. Each mod's
/// data folder is kept. Runs after mods_P.pak is in place, so DLLs never run under an older
/// pak's lobby meta.
pub fn sync(installation: &DRGInstallation, mods: &[NativeFile]) -> Result<(), IntegrationError> {
    let dir = installation.binaries_directory().join(DIR);
    let old = read_manifest(&dir.join(MANIFEST))?;
    let managed = |name: &str| old.iter().any(|o| o.name.eq_ignore_ascii_case(name));

    let mut new: Vec<Line> = Vec::new();
    for (source, path, sha) in mods {
        let stem = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| err(format!("bad native mod path {}", path.display())))?;
        let name = format!("{PREFIX}{stem}");
        if !is_safe_name(&name) {
            return Err(err(format!("bad native mod file name {stem}")));
        }
        if new.iter().any(|n| n.name.eq_ignore_ascii_case(&name)) {
            return Err(err(format!("two native mods are both named {stem}")));
        }
        let target = dir.join(&name);
        if !managed(&name) && target.exists() && sha256_file(&target)? != *sha {
            return Err(err(format!(
                "{} already exists and was not installed by MINT; remove or rename it",
                target.display()
            )));
        }
        new.push(Line {
            sha: sha.clone(),
            name,
            source: source.clone(),
        });
    }

    for o in &old {
        if !new.iter().any(|n| n.name.eq_ignore_ascii_case(&o.name)) {
            remove_copy(&dir.join(&o.name))?;
        }
    }
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            // Only MINT's own renamed copies: `mintmod_<name>.dll.revoked`.
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with(PREFIX) && name.ends_with(&format!(".dll{REVOKED}")) {
                std::fs::remove_file(entry.path()).ok();
            }
        }
    }
    if !new.is_empty() {
        fs::create_dir_all(&dir)?;
    }
    for ((_, path, sha), line) in mods.iter().zip(&new) {
        let target = dir.join(&line.name);
        if sha256_file(&target).ok().as_deref() != Some(sha.as_str()) {
            fs::copy(path, &target)?;
        }
    }
    write_manifest(&dir, &new)?;
    if !new.is_empty() {
        info!(
            "native mods: {} DLL(s) installed into {}",
            new.len(),
            dir.display()
        );
    }
    Ok(())
}

/// What an install leaves in `mint_native/`, manifest first, for the install tracker.
pub fn installed_files(bin: &Path) -> Vec<std::path::PathBuf> {
    let dir = bin.join(DIR);
    let manifest = dir.join(MANIFEST);
    let mut out: Vec<_> = read_manifest(&manifest)
        .unwrap_or_default()
        .into_iter()
        .map(|l| dir.join(l.name))
        .collect();
    out.insert(0, manifest);
    out
}

/// Right after trust is revoked (or the expert switch turned off): drop every installed DLL
/// that is no longer trusted, without waiting for an install. Returns how many were dropped.
/// A DLL that cannot be removed stays in the manifest (so it stays MINT's to remove later) and
/// the first such error is returned.
pub fn prune(
    installation: &DRGInstallation,
    trusted: &BTreeMap<String, String>,
    expert: bool,
) -> Result<usize, IntegrationError> {
    let dir = installation.binaries_directory().join(DIR);
    let old = read_manifest(&dir.join(MANIFEST))?;
    let (mut keep, mut dropped, mut failed) = (Vec::new(), 0, None);
    for line in old {
        // A line from before the source column cannot be judged here: the next install decides.
        if line.source.is_empty() || is_trusted(trusted, expert, &line.source, Some(&line.sha)) {
            keep.push(line);
            continue;
        }
        match remove_copy(&dir.join(&line.name)) {
            Ok(()) => dropped += 1,
            Err(e) => {
                failed.get_or_insert(e);
                keep.push(line);
            }
        }
    }
    if dropped > 0 {
        write_manifest(&dir, &keep)?;
        info!(
            "native mods: {dropped} untrusted DLL(s) removed from {}",
            dir.display()
        );
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(dropped),
    }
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
        let native = |s: &str| is_native_spec(&ModSpecification::new(s.into()));
        assert!(native("C:/m/A.DLL"));
        assert!(native(r"D:\dev\C#\mod\x64\Release\mod.dll"));
        assert!(native("https://example.com/mod.dll?x=1#y"));
        assert!(!native("C:/m/a.dll.zip"));
    }

    #[test]
    fn manifest_names_stay_inside_the_folder() {
        assert!(is_safe_name("mintmod_a.dll"));
        for bad in [
            r"C:evil.dll",
            r"..\x.dll",
            r"a\b.dll",
            "a/b.dll",
            "x.dll:ads",
            "x.exe",
            "",
        ] {
            assert!(!is_safe_name(bad), "{bad}");
        }
    }

    #[test]
    fn sync_installs_and_removes_only_its_own_files() {
        let tmp = tempfile::tempdir().unwrap();
        let installation = DRGInstallation {
            root: tmp.path().join("FSD"),
            installation_type: DRGInstallationType::Steam,
        };
        let dir = installation.binaries_directory().join(DIR);
        let file = |name: &str, bytes: &[u8]| -> NativeFile {
            let path = tmp.path().join(name);
            fs::write(&path, bytes).unwrap();
            let sha = sha256_file(&path).unwrap();
            (path.display().to_string(), path, sha)
        };
        let a = file("a.dll", b"MZ a");
        sync(&installation, std::slice::from_ref(&a)).unwrap();
        assert_eq!(fs::read(dir.join("mintmod_a.dll")).unwrap(), b"MZ a");
        assert_eq!(
            fs::read_to_string(dir.join(MANIFEST)).unwrap(),
            format!("{}\tmintmod_a.dll\t{}", a.2, a.0)
        );

        // A foreign file of another mod's installed name is refused, and kept.
        let b = file("b.dll", b"MZ b");
        fs::write(dir.join("mintmod_b.dll"), b"hand placed").unwrap();
        assert!(sync(&installation, &[b]).is_err());
        assert_eq!(fs::read(dir.join("mintmod_b.dll")).unwrap(), b"hand placed");

        // An old manifest line naming a path outside the folder is never acted on.
        let outside = tmp.path().join("victim.dll");
        fs::write(&outside, b"keep").unwrap();
        let line = format!("{}\t{}\tx\n", a.2, outside.display());
        fs::write(
            dir.join(MANIFEST),
            line + &format!("{}\tmintmod_a.dll\t{}", a.2, a.0),
        )
        .unwrap();

        // Removing every mod deletes MINT's copy and manifest, keeps the foreign file and data.
        fs::create_dir_all(dir.join("a")).unwrap();
        sync(&installation, &[]).unwrap();
        assert!(!dir.join("mintmod_a.dll").exists());
        assert!(!dir.join(MANIFEST).exists());
        assert!(dir.join("mintmod_b.dll").exists());
        assert!(dir.join("a").exists());
        assert!(outside.exists());
    }

    #[test]
    fn prune_drops_what_is_no_longer_trusted() {
        let tmp = tempfile::tempdir().unwrap();
        let installation = DRGInstallation {
            root: tmp.path().join("FSD"),
            installation_type: DRGInstallationType::Steam,
        };
        let dir = installation.binaries_directory().join(DIR);
        let mut mods = Vec::new();
        for name in ["a.dll", "b.dll"] {
            let path = tmp.path().join(name);
            fs::write(&path, name).unwrap();
            let sha = sha256_file(&path).unwrap();
            mods.push((path.display().to_string(), path, sha));
        }
        sync(&installation, &mods).unwrap();
        let mut trusted: BTreeMap<_, _> = mods
            .iter()
            .map(|(s, _, h)| (s.clone(), h.clone()))
            .collect();
        assert_eq!(prune(&installation, &trusted, false).unwrap(), 0);
        trusted.remove(&mods[0].0);
        assert_eq!(prune(&installation, &trusted, false).unwrap(), 1);
        assert!(!dir.join("mintmod_a.dll").exists());
        assert!(dir.join("mintmod_b.dll").exists());
        // Expert off: a hash that no longer matches is dropped too.
        trusted.insert(mods[1].0.clone(), "changed".into());
        assert_eq!(prune(&installation, &trusted, true).unwrap(), 0);
        assert_eq!(prune(&installation, &trusted, false).unwrap(), 1);
        assert!(!dir.join(MANIFEST).exists());

        // A two-column line from before the source column is kept, not judged by an empty path.
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("mintmod_old.dll"), "old").unwrap();
        fs::write(
            dir.join(MANIFEST),
            "abc	mintmod_old.dll
",
        )
        .unwrap();
        assert_eq!(prune(&installation, &BTreeMap::new(), false).unwrap(), 0);
        assert!(dir.join("mintmod_old.dll").exists());

        // Only MINT's own renamed copies are swept.
        fs::write(dir.join("mintmod_x.dll.revoked"), "x").unwrap();
        fs::write(dir.join("theirs.revoked"), "y").unwrap();
        sync(&installation, &[]).unwrap();
        assert!(!dir.join("mintmod_x.dll.revoked").exists());
        assert!(dir.join("theirs.revoked").exists());
    }
}
