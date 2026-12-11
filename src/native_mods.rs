//! Native (DLL) mods: a profile entry whose local path ends in `.dll`. See `docs/native_mods.md`.
//!
//! A native mod is arbitrary code with the user's full rights. MINT only installs one the user
//! explicitly trusted, recorded as path + SHA-256 in the config, so a changed file is untrusted
//! again. Integration copies each trusted DLL into `Binaries/Win64/mint_native/` as
//! `mintmod_<name>.dll` (so it never stands in for a system or engine DLL of the same name).
//!
//! Two lists live beside the copies, kept apart on purpose:
//! - `mint_installed.txt`, the hook's execution allowlist (format in `mint_lib::native_manifest`).
//!   It is removed before an install touches anything and published atomically at its end, so an
//!   interrupted or failed install leaves nothing loadable. A revoke rewrites it first.
//! - `mint_owned.txt`, the copies MINT placed and must clean up. A copy that cannot be deleted yet
//!   (the game holds it) stays owned but is no longer allowed to run.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fs_err as fs;
use mint_lib::DRGInstallation;
pub use mint_lib::native_manifest::DIR;
use mint_lib::native_manifest::{self as manifest, Entry, MANIFEST, PREFIX, STATUS, is_safe_name};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::installation::report::SkippedMod;
use crate::integrate::IntegrationError;
use crate::providers::{ModInfo, ModSpecification};

const OWNED: &str = "mint_owned.txt";
/// A copy that could not be deleted (the game had it loaded) is renamed to this, and removed by
/// the next install. The hook only loads allowlisted names, never these.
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

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    Ok(hex::encode(Sha256::digest(fs::read(path)?)))
}

/// Is the DLL at `path`, whose contents hash to `sha`, trusted? Only that exact file is.
pub fn is_trusted(trusted: &BTreeMap<String, String>, path: &str, sha: Option<&str>) -> bool {
    trusted
        .get(path)
        .is_some_and(|t| sha.is_some_and(|s| s.eq_ignore_ascii_case(t)))
}

/// The trust the GUI holds right now. An install checks against it right before it publishes,
/// under this lock, and the GUI holds the lock while it changes trust and prunes: no install can
/// publish a DLL between its revoke and the prune. `None` outside the GUI (the CLI), where the
/// install's own copy of the config is the only trust there is.
static LIVE_TRUST: Mutex<Option<BTreeMap<String, String>>> = Mutex::new(None);

pub fn with_live_trust<R>(f: impl FnOnce(&mut Option<BTreeMap<String, String>>) -> R) -> R {
    f(&mut LIVE_TRUST.lock().unwrap_or_else(|e| e.into_inner()))
}

/// A native mod ready to install.
pub struct Trusted {
    pub info: ModInfo,
    pub path: PathBuf,
    pub sha256: String,
}

/// What `publish` installs: the profile's path (the trust key), the file to copy, its hash.
pub type NativeFile = (String, PathBuf, String);

/// Keep the native mods the user trusted; every other one goes into `skipped`, loudly.
pub fn filter_trusted(
    trusted: &BTreeMap<String, String>,
    native: Vec<(ModInfo, PathBuf)>,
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
        let Ok(sha) = sha256_file(&path) else {
            skip("native DLL could not be read");
            continue;
        };
        if !is_trusted(trusted, &info.spec.url, Some(&sha)) {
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

fn dir_of(installation: &DRGInstallation) -> PathBuf {
    installation.binaries_directory().join(DIR)
}

/// Replace `path` whole: readers see the old file or the new one, never a part.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        std::fs::remove_file(&tmp).ok();
    }
    result
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The allowlist, whole or an error. Absent means empty.
fn read_allowlist(dir: &Path) -> Result<Vec<Entry>, String> {
    match std::fs::read_to_string(dir.join(MANIFEST)) {
        Ok(text) => manifest::parse(&text),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Every copy MINT placed and has not removed yet: the ownership list plus any safe name an
/// allowlist line mentions, even in an allowlist that does not parse (only cleanup reads this).
fn read_owned(dir: &Path) -> BTreeSet<String> {
    let text = |name| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let mut owned: BTreeSet<String> = text(OWNED)
        .lines()
        .filter(|l| is_safe_name(l))
        .map(str::to_owned)
        .collect();
    owned.extend(
        text(MANIFEST)
            .lines()
            .filter_map(|l| l.split('\t').nth(1))
            .filter(|n| is_safe_name(n))
            .map(str::to_owned),
    );
    owned
}

fn write_owned(dir: &Path, owned: &BTreeSet<String>) -> std::io::Result<()> {
    if owned.is_empty() {
        return remove_if_present(&dir.join(OWNED));
    }
    let text: String = owned.iter().map(|n| format!("{n}\n")).collect();
    write_atomic(&dir.join(OWNED), &text)
}

/// Delete a copy MINT placed; if the running game holds it, rename it aside so the next install
/// deletes it. Either way it no longer has its allowlisted name.
fn remove_copy(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => {
            let mut aside = path.as_os_str().to_owned();
            aside.push(REVOKED);
            std::fs::rename(path, aside)
        }
    }
}

/// First step of every install, before the pak or anything else changes: no native DLL may run
/// until `publish` has checked the new set. Cleanup ownership is kept.
pub fn disable(installation: &DRGInstallation) -> Result<(), IntegrationError> {
    let dir = dir_of(installation);
    if !dir.join(MANIFEST).exists() {
        return Ok(());
    }
    write_owned(&dir, &read_owned(&dir))?;
    remove_if_present(&dir.join(MANIFEST))?;
    Ok(())
}

/// Last step of an install, once mods_P.pak and its lobby meta (which list these DLLs) are in
/// place: make `mint_native/` hold exactly `mods`, each copy verified against the hash the user
/// trusted, then publish the allowlist. Only files MINT placed are removed; a foreign file of the
/// same name is refused unless it is the same bytes. Each mod's data folder is kept.
pub fn publish(
    installation: &DRGInstallation,
    mods: &[NativeFile],
) -> Result<(), IntegrationError> {
    publish_checked(installation, mods, &LIVE_TRUST)
}

fn publish_checked(
    installation: &DRGInstallation,
    mods: &[NativeFile],
    live: &Mutex<Option<BTreeMap<String, String>>>,
) -> Result<(), IntegrationError> {
    let dir = dir_of(installation);
    // Normally gone already (`disable`); a caller that skipped it still never leaves the old
    // allowlist live while files change.
    disable(installation)?;
    let mut owned = read_owned(&dir);

    let mut new: Vec<Entry> = Vec::new();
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
        if !owned.contains(&name) && target.exists() && sha256_file(&target)? != *sha {
            return Err(err(format!(
                "{} already exists and was not installed by MINT; remove or rename it",
                target.display()
            )));
        }
        new.push(Entry {
            sha256: sha.clone(),
            name,
            source: source.clone(),
        });
    }

    if !new.is_empty() {
        fs::create_dir_all(&dir)?;
        // Owned before the first byte is copied, so an interrupted copy is still cleaned up.
        owned.extend(new.iter().map(|e| e.name.clone()));
        write_owned(&dir, &owned)?;
    }
    for ((source, path, _), entry) in mods.iter().zip(&new) {
        let target = dir.join(&entry.name);
        if sha256_file(&target).ok().as_deref() != Some(entry.sha256.as_str()) {
            fs::copy(path, &target)?;
        }
        if sha256_file(&target)? != entry.sha256 {
            remove_copy(&target).ok();
            return Err(err(format!(
                "the copy of {source} does not match the file you trusted (it changed since you reviewed it); review it again"
            )));
        }
    }

    for name in owned.clone() {
        if new.iter().any(|n| n.name == name) {
            continue;
        }
        match remove_copy(&dir.join(&name)) {
            Ok(()) => {
                owned.remove(&name);
            }
            Err(e) => warn!("native mods: cannot remove old {name} yet: {e}"),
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

    // Trust may have been revoked while this install ran on its copy of the config.
    {
        let live = live.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(live) = live.as_ref()
            && let Some(e) = new
                .iter()
                .find(|e| !is_trusted(live, &e.source, Some(&e.sha256)))
        {
            return Err(err(format!(
                "trust for {} changed during installation; no native mod will load. Run Install again",
                e.source
            )));
        }
        if !new.is_empty() {
            write_atomic(&dir.join(MANIFEST), &manifest::render(&new))?;
        }
    }
    write_owned(&dir, &owned)?;
    if owned.is_empty() {
        std::fs::remove_dir(&dir).ok(); // Only when empty: data folders stay.
    }
    if !new.is_empty() {
        info!(
            "native mods: {} DLL(s) installed into {}",
            new.len(),
            dir.display()
        );
    }
    Ok(())
}

/// The DLLs the hook is allowed to load now. Empty when there are none or the list is invalid
/// (the hook then loads none either).
pub fn installed(installation: &DRGInstallation) -> Vec<Entry> {
    read_allowlist(&dir_of(installation)).unwrap_or_default()
}

/// What an install leaves in `mint_native/`, allowlist first, for the install tracker.
pub fn installed_files(bin: &Path) -> Vec<PathBuf> {
    let dir = bin.join(DIR);
    let mut out = vec![dir.join(MANIFEST)];
    out.extend(
        read_allowlist(&dir)
            .unwrap_or_default()
            .into_iter()
            .map(|e| dir.join(e.name)),
    );
    out
}

/// What the hook reported at the last game start: when, and per DLL `(name, sha256, outcome)`.
pub type LoadStatus = (std::time::SystemTime, Vec<(String, String, String)>);

pub fn load_status(installation: &DRGInstallation) -> Option<LoadStatus> {
    let path = dir_of(installation).join(STATUS);
    let when = std::fs::metadata(&path).ok()?.modified().ok()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let rows = text
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\t');
            Some((f.next()?.into(), f.next()?.into(), f.next()?.into()))
        })
        .collect();
    Some((when, rows))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// DLLs taken off the allowlist.
    pub dropped: usize,
    /// Of those, copies still on disk because the game holds them. They will not load again
    /// and the next install removes them.
    pub locked: usize,
}

/// Right after trust is revoked: take every installed DLL that is no longer trusted off the
/// allowlist at once, then delete its copy. An allowlist that cannot be read or validated is
/// dropped whole. An error means the allowlist could not be rewritten: the revoke has NOT
/// taken effect on disk.
pub fn prune(
    installation: &DRGInstallation,
    trusted: &BTreeMap<String, String>,
) -> Result<Pruned, IntegrationError> {
    let dir = dir_of(installation);
    let (keep, drop): (Vec<_>, Vec<String>) = match read_allowlist(&dir) {
        Ok(entries) => {
            let (keep, drop): (Vec<_>, Vec<_>) = entries
                .into_iter()
                .partition(|e| is_trusted(trusted, &e.source, Some(&e.sha256)));
            if drop.is_empty() {
                return Ok(Pruned::default());
            }
            (keep, drop.into_iter().map(|e| e.name).collect())
        }
        Err(e) => {
            warn!("native mods: dropping an allowlist that does not validate: {e}");
            (Vec::new(), read_owned(&dir).into_iter().collect())
        }
    };
    // Authorization first: once this lands, nothing dropped can run, whatever happens next.
    let mut owned = read_owned(&dir);
    if keep.is_empty() {
        remove_if_present(&dir.join(MANIFEST))?;
    } else {
        write_atomic(&dir.join(MANIFEST), &manifest::render(&keep))?;
    }
    let mut pruned = Pruned::default();
    for name in drop {
        pruned.dropped += 1;
        match remove_copy(&dir.join(&name)) {
            Ok(()) => {
                owned.remove(&name);
            }
            Err(e) => {
                warn!(
                    "native mods: {name} is no longer allowed to load, but cannot be removed yet: {e}"
                );
                pruned.locked += 1;
            }
        }
    }
    if let Err(e) = write_owned(&dir, &owned) {
        warn!("native mods: cannot update {OWNED}: {e}");
    }
    info!(
        "native mods: {} untrusted DLL(s) taken off the allowlist in {}",
        pruned.dropped,
        dir.display()
    );
    Ok(pruned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_lib::DRGInstallationType;

    struct Game {
        tmp: tempfile::TempDir,
        installation: DRGInstallation,
        dir: PathBuf,
    }

    fn game() -> Game {
        let tmp = tempfile::tempdir().unwrap();
        let installation = DRGInstallation {
            root: tmp.path().join("FSD"),
            installation_type: DRGInstallationType::Steam,
        };
        let dir = installation.binaries_directory().join(DIR);
        Game {
            tmp,
            installation,
            dir,
        }
    }

    impl Game {
        fn file(&self, name: &str, bytes: &[u8]) -> NativeFile {
            let path = self.tmp.path().join(name);
            fs::write(&path, bytes).unwrap();
            let sha = sha256_file(&path).unwrap();
            (path.display().to_string(), path, sha)
        }
        fn allowed(&self) -> Vec<String> {
            read_allowlist(&self.dir)
                .unwrap()
                .into_iter()
                .map(|e| e.name)
                .collect()
        }
        fn publish(&self, mods: &[NativeFile]) -> Result<(), IntegrationError> {
            publish_checked(&self.installation, mods, &Mutex::new(None))
        }
    }

    fn trust(mods: &[&NativeFile]) -> BTreeMap<String, String> {
        mods.iter()
            .map(|(s, _, h)| (s.clone(), h.clone()))
            .collect()
    }

    #[test]
    fn trust_is_by_path_and_exact_hash() {
        let trusted = BTreeMap::from([("C:/m/a.dll".to_string(), "abc".to_string())]);
        assert!(is_trusted(&trusted, "C:/m/a.dll", Some("ABC")));
        assert!(!is_trusted(&trusted, "C:/m/a.dll", Some("def")));
        assert!(!is_trusted(&trusted, "C:/m/a.dll", None));
        assert!(!is_trusted(&trusted, "C:/m/b.dll", Some("abc")));
        let native = |s: &str| is_native_spec(&ModSpecification::new(s.into()));
        assert!(native("C:/m/A.DLL"));
        assert!(native(r"D:\dev\C#\mod\x64\Release\mod.dll"));
        assert!(native("https://example.com/mod.dll?x=1#y"));
        assert!(!native("C:/m/a.dll.zip"));
    }

    #[test]
    fn publish_installs_and_removes_only_its_own_files() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        assert_eq!(fs::read(g.dir.join("mintmod_a.dll")).unwrap(), b"MZ a");
        assert_eq!(
            read_allowlist(&g.dir).unwrap(),
            vec![Entry {
                sha256: a.2.clone(),
                name: "mintmod_a.dll".into(),
                source: a.0.clone(),
            }]
        );

        // A foreign file of another mod's installed name is refused, and kept.
        let b = g.file("b.dll", b"MZ b");
        fs::write(g.dir.join("mintmod_b.dll"), b"hand placed").unwrap();
        assert!(g.publish(&[b]).is_err());
        assert_eq!(
            fs::read(g.dir.join("mintmod_b.dll")).unwrap(),
            b"hand placed"
        );

        // Removing every mod deletes MINT's copies and lists, keeps the foreign file and data.
        fs::create_dir_all(g.dir.join("a")).unwrap();
        g.publish(&[]).unwrap();
        assert!(!g.dir.join("mintmod_a.dll").exists());
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.dir.join(OWNED).exists());
        assert!(g.dir.join("mintmod_b.dll").exists());
        assert!(g.dir.join("a").exists());
    }

    #[test]
    fn a_copy_that_does_not_match_the_trusted_hash_is_never_published() {
        let g = game();
        let mut a = g.file("a.dll", b"MZ a");
        a.2 = sha256_file(&g.file("other.dll", b"MZ reviewed").1).unwrap();
        assert!(g.publish(&[a]).is_err());
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.dir.join("mintmod_a.dll").exists());
    }

    #[test]
    fn a_failed_or_interrupted_install_leaves_nothing_loadable() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();

        // Partial: the second copy fails after the first succeeded.
        let b = g.file("b.dll", b"MZ b");
        let mut gone = g.file("gone.dll", b"MZ gone");
        fs::remove_file(&gone.1).unwrap();
        gone.0 = "gone".into();
        assert!(g.publish(&[b.clone(), gone]).is_err());
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(
            g.dir.join("mintmod_b.dll").exists(),
            "copied before the failure"
        );

        // Interrupted: disabled at the start, the process died before publish.
        g.publish(std::slice::from_ref(&a)).unwrap();
        disable(&g.installation).unwrap();
        assert!(!g.dir.join(MANIFEST).exists());
        // The next install still knows every copy MINT placed and removes the stale ones.
        g.publish(&[]).unwrap();
        assert!(!g.dir.join("mintmod_a.dll").exists());
        assert!(!g.dir.join("mintmod_b.dll").exists());
    }

    #[test]
    fn a_revoke_during_install_stops_the_publish() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        let live = Mutex::new(Some(BTreeMap::new())); // revoked after the install started
        assert!(publish_checked(&g.installation, std::slice::from_ref(&a), &live).is_err());
        assert!(!g.dir.join(MANIFEST).exists());
        *live.lock().unwrap() = Some(trust(&[&a]));
        publish_checked(&g.installation, std::slice::from_ref(&a), &live).unwrap();
        assert_eq!(g.allowed(), ["mintmod_a.dll"]);
    }

    #[test]
    fn prune_drops_what_is_no_longer_trusted() {
        let g = game();
        let (a, b) = (g.file("a.dll", b"MZ a"), g.file("b.dll", b"MZ b"));
        g.publish(&[a.clone(), b.clone()]).unwrap();
        let mut trusted = trust(&[&a, &b]);
        assert_eq!(prune(&g.installation, &trusted).unwrap(), Pruned::default());
        trusted.remove(&a.0);
        let one = Pruned {
            dropped: 1,
            locked: 0,
        };
        assert_eq!(prune(&g.installation, &trusted).unwrap(), one);
        assert!(!g.dir.join("mintmod_a.dll").exists());
        assert_eq!(g.allowed(), ["mintmod_b.dll"]);
        // A hash that no longer matches is dropped too.
        trusted.insert(b.0.clone(), "changed".into());
        assert_eq!(prune(&g.installation, &trusted).unwrap(), one);
        assert!(!g.dir.join(MANIFEST).exists());

        // Only MINT's own renamed copies are swept.
        fs::create_dir_all(&g.dir).unwrap();
        fs::write(g.dir.join("mintmod_x.dll.revoked"), "x").unwrap();
        fs::write(g.dir.join("theirs.revoked"), "y").unwrap();
        g.publish(&[]).unwrap();
        assert!(!g.dir.join("mintmod_x.dll.revoked").exists());
        assert!(g.dir.join("theirs.revoked").exists());
    }

    #[test]
    fn a_revoked_dll_that_cannot_be_removed_still_never_loads() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        // Make the copy undeletable on every OS: a non-empty directory in its place, and a
        // non-empty directory where it would be renamed to.
        let copy = g.dir.join("mintmod_a.dll");
        fs::remove_file(&copy).unwrap();
        for d in [copy.clone(), g.dir.join("mintmod_a.dll.revoked")] {
            fs::create_dir_all(d.join("held")).unwrap();
        }
        let pruned = prune(&g.installation, &BTreeMap::new()).unwrap();
        assert_eq!(
            pruned,
            Pruned {
                dropped: 1,
                locked: 1
            }
        );
        assert!(!g.dir.join(MANIFEST).exists(), "off the allowlist anyway");
        assert!(
            read_owned(&g.dir).contains("mintmod_a.dll"),
            "still MINT's to clean up"
        );
    }

    #[test]
    fn an_allowlist_that_does_not_validate_is_dropped_whole() {
        let g = game();
        let a = g.file("a.dll", b"MZ a");
        g.publish(std::slice::from_ref(&a)).unwrap();
        // An old manifest without a header or trust source, and a line naming a path outside.
        let outside = g.tmp.path().join("victim.dll");
        fs::write(&outside, b"keep").unwrap();
        fs::write(
            g.dir.join(MANIFEST),
            format!(
                "{}\tmintmod_a.dll\n{}\t{}\tx\n",
                a.2,
                a.2,
                outside.display()
            ),
        )
        .unwrap();
        fs::remove_file(g.dir.join(OWNED)).unwrap();
        assert!(installed(&g.installation).is_empty());
        let pruned = prune(&g.installation, &trust(&[&a])).unwrap();
        assert_eq!(pruned.dropped, 1);
        assert!(!g.dir.join(MANIFEST).exists());
        assert!(!g.dir.join("mintmod_a.dll").exists());
        assert!(outside.exists());
    }
}
