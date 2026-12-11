//! Disposable, independently addressable metadata for each complete mod archive.
//! No cooked assets, merged registry rows or conflict decisions are cached.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use super::mod_inputs::{ModPak, Package};

const DIR: &str = "integration-mod-cache-v2";
const ENABLED: &str = "integration-mod-cache-enabled";
const LEGACY: &str = "integration-package-cache-v1.jsonl";
const MAGIC: &[u8; 8] = b"MINTMOD2";
const HEADER: usize = MAGIC.len() + 32 * 3;
const MAX_BYTES: u64 = 32 * 1024 * 1024;

pub(crate) fn configured(root: &Path) -> bool {
    root.join(ENABLED).is_file()
}

pub(crate) fn set_enabled(root: &Path, enabled: bool) -> io::Result<()> {
    if enabled {
        fs::create_dir_all(root)?;
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(ENABLED))?;
        Ok(())
    } else {
        remove_if_present(&root.join(ENABLED))
    }
}

pub(super) fn enabled(root: &Path) -> bool {
    let one = Some(std::ffi::OsStr::new("1"));
    std::env::var_os("MINTFIXED_DISABLE_INTEGRATION_CACHE").as_deref() != one
        && (configured(root)
            || std::env::var_os("MINTFIXED_ENABLE_INTEGRATION_CACHE").as_deref() == one)
}

pub(crate) fn clear(root: &Path) -> io::Result<()> {
    let dir = root.join(DIR);
    if dir.try_exists()? {
        let _lock = lock(&dir, false)?;
        for entry in entries(&dir)? {
            remove_if_present(&entry.path)?;
        }
        clean_temps(&dir)?;
    }
    remove_if_present(&root.join(LEGACY))
}

pub(super) struct ModCache {
    dir: PathBuf,
    build: [u8; 32],
}

impl ModCache {
    pub(super) fn new(root: &Path, build: [u8; 32]) -> Self {
        Self {
            dir: root.join(DIR),
            build,
        }
    }

    fn path(&self, hash: &[u8; 32]) -> PathBuf {
        self.dir.join(format!(
            "{}-{}.bin",
            hex::encode(self.build),
            hex::encode(hash)
        ))
    }

    pub(super) fn load(&self, hash: &[u8; 32]) -> Option<Vec<(String, Package)>> {
        let path = self.path(hash);
        let result = read_entry(&path, &self.build, hash);
        match result {
            Ok((file, packages)) => {
                // Persist access time on every hit without rewriting the payload.
                // A concurrent eviction can remove the file; that is only a future miss.
                let _ = file.set_modified(SystemTime::now());
                Some(packages)
            }
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::debug!(%error, "Ignoring unusable integration mod cache entry");
                }
                None
            }
        }
    }

    /// Run once after all source reads and validation. No cache lock is held during
    /// package parsing. The filesystem lock covers only eviction and atomic writes.
    pub(super) fn finish(&self, paks: &[ModPak<'_>]) {
        let started = std::time::Instant::now();
        let result = (|| -> io::Result<usize> {
            fs::create_dir_all(&self.dir)?;
            {
                let _lock = lock(&self.dir, true)?;
                clean_temps(&self.dir)?;
                trim(&self.dir, None, 0, MAX_BYTES)?;
            }
            let mut written = 0;
            for pak in paks {
                if pak.cache_hit {
                    continue;
                }
                let Some(hash) = pak.source_hash() else {
                    continue;
                };
                // Failed parser/row results are never cached. A later install must
                // still encounter the original diagnostics rather than a stale failure.
                let Some(rows) = pak
                    .packages
                    .iter()
                    .map(|(path, package)| {
                        let package = package.as_ref().ok()?;
                        package.row.as_ref().ok()?;
                        Some((path.as_str(), package))
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                if self.store(hash, &rows)? {
                    written += 1;
                }
            }
            Ok(written)
        })();
        match result {
            Ok(written) => tracing::info!(
                written,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "Integration metadata cache persistence"
            ),
            Err(error) => {
                tracing::warn!(%error, "Integration metadata cache maintenance failed; installation continues")
            }
        }
    }

    // Serialize outside the directory lock. Independent files prevent lost updates
    // to unrelated mods when another Mintfixed instance installs into the same cache.
    fn store(&self, hash: &[u8; 32], rows: &[(&str, &Package)]) -> io::Result<bool> {
        let payload =
            postcard::to_allocvec(&rows).map_err(|error| io::Error::other(error.to_string()))?;
        let len = (HEADER + payload.len()) as u64;
        let path = self.path(hash);
        if len > MAX_BYTES {
            return Ok(false);
        }
        let _lock = lock(&self.dir, true)?;
        trim(&self.dir, Some(&path), len, MAX_BYTES)?;
        let mut file = tempfile::Builder::new()
            .prefix("pending-")
            .suffix(".tmp")
            .tempfile_in(&self.dir)?;
        file.write_all(MAGIC)?;
        file.write_all(&self.build)?;
        file.write_all(hash)?;
        file.write_all(&Sha256::digest(&payload))?;
        file.write_all(&payload)?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(true)
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid integration mod cache entry",
    )
}

fn read_entry(
    path: &Path,
    build: &[u8; 32],
    hash: &[u8; 32],
) -> io::Result<(File, Vec<(String, Package)>)> {
    // Open writable when possible so that the last-use time is updated on Windows too.
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .or_else(|_| File::open(path))?;
    let mut bytes = Vec::new();
    (&mut file).take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() < HEADER
        || bytes.len() as u64 > MAX_BYTES
        || &bytes[..8] != MAGIC
        || &bytes[8..40] != build
        || &bytes[40..72] != hash
        || bytes[72..HEADER] != Sha256::digest(&bytes[HEADER..])[..]
    {
        return Err(invalid());
    }
    let (rows, rest): (Vec<(String, Package)>, _) =
        postcard::take_from_bytes(&bytes[HEADER..]).map_err(|_| invalid())?;
    if !rest.is_empty() || rows.iter().any(|(_, package)| package.row.is_err()) {
        return Err(invalid());
    }
    Ok((file, rows))
}

fn lock(dir: &Path, wait: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".lock"))?;
    // File::lock is supported by the workspace's current nightly toolchain on
    // Windows and Linux. Dropping this handle releases the OS lock on all exits.
    if wait {
        file.lock()?;
    } else {
        file.try_lock()
            .map_err(|error| io::Error::other(format!("Integration cache is busy: {error:?}")))?;
    }
    Ok(file)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn clean_temps(dir: &Path) -> io::Result<()> {
    // All writers use the same OS lock, so these can only be abandoned files.
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("pending-") && name.ends_with(".tmp") && entry.file_type()?.is_file() {
            remove_if_present(&entry.path())?;
        }
    }
    Ok(())
}

struct Entry {
    path: PathBuf,
    bytes: u64,
    used: SystemTime,
}

fn entries(dir: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(key) = name.strip_suffix(".bin") else {
            continue;
        };
        let Some((build, hash)) = key.split_once('-') else {
            continue;
        };
        if [build, hash]
            .iter()
            .any(|part| part.len() != 64 || !part.bytes().all(|b| b.is_ascii_hexdigit()))
            || !entry.file_type()?.is_file()
        {
            continue;
        }
        let meta = entry.metadata()?;
        entries.push(Entry {
            path: entry.path(),
            bytes: meta.len(),
            used: meta.modified().unwrap_or(UNIX_EPOCH),
        });
    }
    Ok(entries)
}

fn trim(dir: &Path, replacing: Option<&Path>, incoming: u64, limit: u64) -> io::Result<()> {
    if incoming > limit {
        return Err(invalid());
    }
    let mut entries = entries(dir)?;
    entries.retain(|entry| Some(entry.path.as_path()) != replacing);
    let mut bytes = entries
        .iter()
        .fold(0_u64, |total, entry| total.saturating_add(entry.bytes));
    entries.sort_by(|a, b| a.used.cmp(&b.used).then_with(|| a.path.cmp(&b.path)));
    for entry in entries {
        if bytes <= limit - incoming {
            break;
        }
        remove_if_present(&entry.path)?;
        bytes = bytes.saturating_sub(entry.bytes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrate::blueprint_guard::{BlueprintScan, Dependency, RequiredSymbol};

    fn package() -> Package {
        let mut scan = BlueprintScan::default();
        scan.dependencies.push(Dependency {
            target: "fsd/content/test".into(),
            symbol: RequiredSymbol::Class("test_c".into()),
        });
        Package {
            scan,
            row: Ok(("Test".into(), "Class".into())),
        }
    }

    fn write(cache: &ModCache, hash: &[u8; 32]) {
        fs::create_dir_all(&cache.dir).unwrap();
        assert!(
            cache
                .store(hash, &[("FSD/Content/Test.uasset", &package())])
                .unwrap()
        );
    }

    #[test]
    fn independent_entries_roundtrip_and_bind_build_and_archive() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ModCache::new(dir.path(), [1; 32]);
        write(&cache, &[2; 32]);
        write(&cache, &[3; 32]);
        let rows = cache.load(&[2; 32]).unwrap();
        assert_eq!(rows[0].0, "FSD/Content/Test.uasset");
        assert_eq!(rows[0].1.row, package().row);
        assert_eq!(rows[0].1.scan.dependencies, package().scan.dependencies);
        assert!(cache.load(&[3; 32]).is_some());
        assert!(cache.load(&[4; 32]).is_none());
        assert!(ModCache::new(dir.path(), [9; 32]).load(&[2; 32]).is_none());
        fs::copy(cache.path(&[2; 32]), cache.path(&[4; 32])).unwrap();
        assert!(cache.load(&[4; 32]).is_none());
    }

    #[test]
    fn corrupted_entry_does_not_poison_other_mods() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ModCache::new(dir.path(), [1; 32]);
        write(&cache, &[2; 32]);
        write(&cache, &[3; 32]);
        let path = cache.path(&[2; 32]);
        let mut bytes = fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(cache.load(&[2; 32]).is_none());
        assert!(cache.load(&[3; 32]).is_some());
        write(&cache, &[2; 32]);
        assert!(cache.load(&[2; 32]).is_some());
    }

    #[test]
    fn cache_hit_persists_recency_and_trim_evicts_older_entry() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ModCache::new(dir.path(), [1; 32]);
        write(&cache, &[2; 32]);
        write(&cache, &[3; 32]);
        for hash in [[2; 32], [3; 32]] {
            OpenOptions::new()
                .write(true)
                .open(cache.path(&hash))
                .unwrap()
                .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(100))
                .unwrap();
        }
        assert!(cache.load(&[2; 32]).is_some());
        let len = fs::metadata(cache.path(&[2; 32])).unwrap().len();
        let _lock = lock(&cache.dir, true).unwrap();
        trim(&cache.dir, None, 0, len).unwrap();
        assert!(cache.path(&[2; 32]).exists());
        assert!(!cache.path(&[3; 32]).exists());
    }

    #[test]
    fn separate_writers_preserve_unrelated_entries_and_clear_is_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ModCache::new(dir.path(), [1; 32]);
        fs::create_dir_all(&cache.dir).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| write(&cache, &[2; 32]));
            scope.spawn(|| write(&cache, &[3; 32]));
        });
        assert!(cache.load(&[2; 32]).is_some());
        assert!(cache.load(&[3; 32]).is_some());
        let unrelated = cache.dir.join("unrelated.txt");
        fs::write(&unrelated, b"keep").unwrap();
        assert!(!configured(dir.path()));
        set_enabled(dir.path(), true).unwrap();
        clear(dir.path()).unwrap();
        assert!(configured(dir.path()));
        assert!(unrelated.exists());
        assert!(cache.load(&[2; 32]).is_none());
        set_enabled(dir.path(), false).unwrap();
        assert!(!configured(dir.path()));
    }
}
