//! Lets an integration keep the installed mods_P.pak when nothing that goes into it changed.
use std::io;

use rayon::prelude::*;
use sha2::{Digest, Sha256};

use super::*;

/// The pak entry holding the key the pak was built from (beside `meta`, outside any mounted content).
pub(super) const KEY_PATH: &str = "mint-key";

#[derive(PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl Stamp {
    fn from_metadata(meta: &std::fs::Metadata) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }
}

/// The same open archive is hashed and used by the metadata prepass. On Windows,
/// deny write/delete sharing while installing; on Unix, detect ordinary in-place
/// edits and path replacement via the open file's metadata and inode/ctime.
pub(super) struct FingerprintedMod {
    pub(super) hash: [u8; 32],
    pub(super) file: std::fs::File,
    stamp: Stamp,
}

impl FingerprintedMod {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1); // FILE_SHARE_READ
        }
        let mut file = options.open(path)?;
        let stamp = Stamp::from_metadata(&file.metadata()?)?;
        let hash = hash_reader(&mut file)?;
        file.rewind()?;
        let source = Self { hash, file, stamp };
        source.verify(path)?;
        Ok(source)
    }

    pub(super) fn verify(&self, path: &Path) -> io::Result<()> {
        if self.stamp != Stamp::from_metadata(&self.file.metadata()?)?
            || self.stamp != Stamp::from_metadata(&std::fs::metadata(path)?)?
        {
            return Err(io::Error::other(format!(
                "Mod archive changed during installation: {}",
                path.display()
            )));
        }
        Ok(())
    }
}

fn hash_reader(reader: impl Read) -> io::Result<[u8; 32]> {
    let mut hash = Sha256::new();
    io::copy(&mut BufReader::with_capacity(1 << 20, reader), &mut hash)?;
    Ok(hash.finalize().into())
}

pub(super) struct Fingerprints {
    pub(super) key: [u8; 32],
    pub(super) build: [u8; 32],
    pub(super) sources: Option<Vec<FingerprintedMod>>,
}

/// Preserve the original mint-key inputs and ordering. The optional open sources
/// reuse the already calculated archive digests; no second full hash on cache hits.
pub(super) fn key(
    meta: &[u8],
    game_pak: &Path,
    mods: &[(ModInfo, PathBuf)],
    cache_enabled: bool,
) -> io::Result<Fingerprints> {
    let build = hash_reader(fs::File::open(std::env::current_exe()?)?)?;
    let (mod_hashes, sources) = if cache_enabled {
        let sources = mods
            .par_iter()
            .map(|(_, path)| FingerprintedMod::open(path))
            .collect::<io::Result<Vec<_>>>()?;
        (
            sources.iter().map(|source| source.hash).collect::<Vec<_>>(),
            Some(sources),
        )
    } else {
        let hashes = mods
            .par_iter()
            .map(|(_, path)| hash_reader(fs::File::open(path)?))
            .collect::<io::Result<Vec<_>>>()?;
        (hashes, None)
    };
    let game = fs::metadata(game_pak)?;

    let mut key = Sha256::new();
    key.update(build);
    key.update((meta.len() as u64).to_le_bytes());
    key.update(meta);
    key.update(game.len().to_le_bytes());
    key.update(format!("{:?}", game.modified()?));
    for hash in mod_hashes {
        key.update(hash);
    }
    Ok(Fingerprints {
        key: key.finalize().into(),
        build,
        sources,
    })
}

/// The key stored in an installed mods_P.pak, if it has one.
pub(super) fn installed_key(mod_pak: &Path) -> Option<Vec<u8>> {
    let mut reader = BufReader::new(fs::File::open(mod_pak).ok()?);
    let pak = repak::PakBuilder::new().reader(&mut reader).ok()?;
    pak.get(KEY_PATH, &mut reader).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_content_based_and_preserves_open_reader() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mod.pak");
        fs::write(&path, b"original").unwrap();
        let mut source = FingerprintedMod::open(&path).unwrap();
        assert_eq!(source.hash, <[u8; 32]>::from(Sha256::digest(b"original")));
        let mut read = Vec::new();
        source.file.read_to_end(&mut read).unwrap();
        assert_eq!(read, b"original");
        assert!(source.verify(&path).is_ok());
    }

    #[test]
    fn cached_and_uncached_keys_are_identical() {
        use crate::providers::{ModResolution, ModSpecification};
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game.pak");
        let path = dir.path().join("mod.pak");
        fs::write(&game, b"game").unwrap();
        fs::write(&path, b"mod").unwrap();
        let info = ModInfo {
            provider: "file",
            name: "Fixture".into(),
            spec: ModSpecification::new("mod.pak".into()),
            resolution: ModResolution::resolvable("mod.pak".to_owned().into()),
            versions: vec![],
            suggested_require: false,
            suggested_dependencies: vec![],
            modio_tags: None,
            modio_id: None,
        };
        let mods = [(info, path)];
        let plain = key(b"meta", &game, &mods, false).unwrap();
        let cached = key(b"meta", &game, &mods, true).unwrap();
        assert_eq!(plain.key, cached.key);
        assert!(plain.sources.is_none());
        assert_eq!(cached.sources.unwrap().len(), mods.len());
    }

    #[cfg(unix)]
    #[test]
    fn detects_in_place_changes_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mod.pak");
        fs::write(&path, b"original").unwrap();
        let source = FingerprintedMod::open(&path).unwrap();
        fs::write(&path, b"changed length").unwrap();
        assert!(source.verify(&path).is_err());
        let source = FingerprintedMod::open(&path).unwrap();
        let replacement = dir.path().join("replacement");
        fs::write(&replacement, b"changed length").unwrap();
        fs::rename(replacement, &path).unwrap();
        assert!(source.verify(&path).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn prevents_write_sharing_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mod.pak");
        fs::write(&path, b"original").unwrap();
        let source = FingerprintedMod::open(&path).unwrap();
        assert!(std::fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(source.verify(&path).is_ok());
    }
}
