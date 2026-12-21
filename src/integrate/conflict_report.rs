//! Persist the exact conflict decisions for the currently installed mods_P.pak.
//! This is diagnostic data only: never use this file to select integration assets.
use std::{
    fs,
    io::{BufReader, ErrorKind},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use super::unchanged;
use crate::installation::report::{AssetConflictGroup, InstallReport};

pub(crate) const FILE_NAME: &str = "asset_conflicts.json";
const SCHEMA: u32 = 1;
const MAX_REPORT_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct PakStamp {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    #[serde(default)]
    identity: (u64, u64, i64, i64),
}

impl PakStamp {
    fn read(path: &Path) -> Result<Option<Self>, String> {
        let meta = match fs::metadata(path) {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("Could not inspect installed PAK: {error}")),
        };
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Some(Self {
            path: fs::canonicalize(path).map_err(|error| error.to_string())?,
            size: meta.len(),
            modified: meta.modified().map_err(|error| error.to_string())?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        }))
    }
}

/// Cheap metadata-only key for background refreshes. The actual embedded key
/// is read whenever the PAK or report stamp changes, or on first load.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ConflictFileStamps {
    pak: Option<PakStamp>,
    report: Option<PakStamp>,
}

pub(crate) fn file_stamps(data_dir: &Path, pak: &Path) -> Result<ConflictFileStamps, String> {
    Ok(ConflictFileStamps {
        pak: PakStamp::read(pak)?,
        report: PakStamp::read(&data_dir.join(FILE_NAME))?,
    })
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct PakIdentity {
    stamp: PakStamp,
    mint_key: [u8; 32],
}

impl PakIdentity {
    fn read(path: &Path) -> Result<Option<Self>, String> {
        let Some(stamp) = PakStamp::read(path)? else {
            return Ok(None);
        };
        let Some(mint_key) = unchanged::installed_key(path).and_then(|key| key.try_into().ok())
        else {
            return Ok(None);
        };
        if PakStamp::read(path)?.as_ref() != Some(&stamp) {
            return Err("Installed PAK changed during conflict report verification".into());
        }
        Ok(Some(Self { stamp, mint_key }))
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SavedConflicts {
    schema: u32,
    identity: PakIdentity,
    pub(crate) scanned_unix_seconds: u64,
    pub(crate) count: usize,
    pub(crate) groups: Vec<AssetConflictGroup>,
}

impl SavedConflicts {
    fn validate(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err("Unsupported asset conflict report schema".into());
        }
        if self
            .groups
            .iter()
            .map(|group| group.items.len())
            .sum::<usize>()
            != self.count
        {
            return Err("Asset conflict report count does not match its groups".into());
        }
        Ok(())
    }

    fn matches(&self, identity: &PakIdentity) -> bool {
        self.identity == *identity
    }
}

/// The stamp is deliberately checked along with the integrator's embedded key.
/// A report from another output, installation path or PAK replacement is not current.
/// This follows the normal integration key, not a second full hash of a large output.
pub(crate) fn load(data_dir: &Path, pak: &Path) -> Result<Option<SavedConflicts>, String> {
    let Some(stamp) = PakStamp::read(pak)? else {
        return Ok(None);
    };
    let file = match fs::File::open(data_dir.join(FILE_NAME)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not open asset conflict report: {error}")),
    };
    if file.metadata().map_err(|error| error.to_string())?.len() > MAX_REPORT_BYTES {
        return Err("Asset conflict report exceeds the supported size".into());
    }
    let saved: SavedConflicts = serde_json::from_reader(BufReader::new(file))
        .map_err(|error| format!("Could not read asset conflict report: {error}"))?;
    saved.validate()?;
    // Avoid even opening the PAK index if the output stamp has already changed.
    if saved.identity.stamp != stamp {
        return Ok(None);
    }
    let Some(identity) = PakIdentity::read(pak)? else {
        return Ok(None);
    };
    Ok(saved.matches(&identity).then_some(saved))
}

/// Capture only after the output was committed, or after an exact reuse scan.
/// A failed diagnostic export must not make an otherwise valid installation fail.
fn save(
    data_dir: &Path,
    pak: &Path,
    expected_key: [u8; 32],
    report: &InstallReport,
) -> Result<(), String> {
    let Some(count) = report.asset_conflicts else {
        return Ok(());
    };
    let identity = PakIdentity::read(pak)?
        .filter(|identity| identity.mint_key == expected_key)
        .ok_or("Installed PAK fingerprint could not be verified")?;
    let saved = SavedConflicts {
        schema: SCHEMA,
        identity,
        scanned_unix_seconds: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        count,
        groups: report.asset_conflict_groups.clone(),
    };
    saved.validate()?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(data_dir).map_err(|error| error.to_string())?;
    serde_json::to_writer_pretty(temporary.as_file_mut(), &saved)
        .map_err(|error| error.to_string())?;
    if temporary
        .as_file()
        .metadata()
        .map_err(|error| error.to_string())?
        .len()
        > MAX_REPORT_BYTES
    {
        return Err("Asset conflict report exceeds the supported size".into());
    }
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    if PakStamp::read(pak)?.as_ref() != Some(&saved.identity.stamp) {
        return Err("Installed PAK changed before publishing conflict report".into());
    }
    temporary
        .persist(data_dir.join(FILE_NAME))
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(super) fn publish(
    request: Option<(&Path, bool)>,
    pak: &Path,
    key: Option<[u8; 32]>,
    report: &InstallReport,
) {
    let Some((dir, _)) = request else {
        return;
    };
    let Some(key) = key else {
        tracing::warn!("Asset conflict report not saved: missing integration fingerprint");
        return;
    };
    if let Err(error) = save(dir, pak, key, report) {
        tracing::warn!("Asset conflict report not saved: {error}");
    }
}

/// No scan on a normal cache hit when the exact output already has valid results.
pub(super) fn needs_scan(request: Option<(&Path, bool)>, pak: &Path) -> bool {
    let Some((dir, force)) = request else {
        return false;
    };
    if force {
        return true;
    }
    match load(dir, pak) {
        Ok(Some(_)) => false,
        Ok(None) => true,
        Err(error) => {
            tracing::warn!("Recovering unavailable asset conflict report: {error}");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installation::report::AssetConflictItem;

    fn fixture() -> SavedConflicts {
        SavedConflicts {
            schema: SCHEMA,
            identity: PakIdentity {
                stamp: PakStamp {
                    path: "mods_P.pak".into(),
                    size: 42,
                    modified: UNIX_EPOCH,
                    #[cfg(unix)]
                    identity: (0, 0, 0, 0),
                },
                mint_key: [7; 32],
            },
            scanned_unix_seconds: 123,
            count: 1,
            groups: vec![AssetConflictGroup {
                winner: "Winner".into(),
                winner_order: 1,
                skipped: "Loser".into(),
                skipped_order: 2,
                pak_fix: false,
                items: vec![AssetConflictItem {
                    label: "FSD/A".into(),
                    paths: vec!["FSD/A.uasset (FirstWins)".into()],
                }],
            }],
        }
    }

    #[test]
    fn asset_conflict_report_roundtrip_and_identity() {
        let saved = fixture();
        let restored: SavedConflicts =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(restored.validate().is_ok());
        assert!(restored.matches(&saved.identity));
        assert_eq!(restored.scanned_unix_seconds, 123);
        assert_eq!(
            restored.groups[0].items[0].paths,
            saved.groups[0].items[0].paths
        );
        let mut changed = saved.identity.clone();
        changed.mint_key[0] ^= 1;
        assert!(!restored.matches(&changed));
        changed = saved.identity.clone();
        changed.stamp.size += 1;
        assert!(!restored.matches(&changed));
    }

    #[test]
    fn asset_conflict_report_zero_is_not_missing_and_corrupt_counts_are_rejected() {
        let mut saved = fixture();
        saved.groups.clear();
        assert!(saved.validate().is_err());
        saved.count = 0;
        assert!(saved.validate().is_ok());
        saved.schema += 1;
        assert!(saved.validate().is_err());
    }

    fn write_pak(path: &Path, key: [u8; 32]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = super::super::bundle_writer::ModBundleWriter::new(file, &[]).unwrap();
        writer.write_file(&key, unchanged::KEY_PATH).unwrap();
        writer.finish().unwrap();
    }

    #[test]
    fn asset_conflict_report_reuse_preserves_pak_and_report() {
        let dir = tempfile::tempdir().unwrap();
        let pak = dir.path().join("mods_P.pak");
        let key = [7; 32];
        write_pak(&pak, key);
        let before = fs::read(&pak).unwrap();
        let report = InstallReport {
            asset_conflicts: Some(1),
            asset_conflict_groups: fixture().groups,
            ..Default::default()
        };
        save(dir.path(), &pak, key, &report).unwrap();
        let saved = fs::read(dir.path().join(FILE_NAME)).unwrap();
        let stamps = file_stamps(dir.path(), &pak).unwrap();
        let restored = load(dir.path(), &pak).unwrap().unwrap();
        assert_eq!(restored.count, 1);
        assert!(!needs_scan(Some((dir.path(), false)), &pak));
        assert!(needs_scan(Some((dir.path(), true)), &pak));
        // Wrong key or malformed report must never overwrite the existing valid file.
        assert!(save(dir.path(), &pak, [8; 32], &report).is_err());
        let inconsistent = InstallReport {
            asset_conflicts: Some(1),
            ..Default::default()
        };
        assert!(save(dir.path(), &pak, key, &inconsistent).is_err());
        assert_eq!(fs::read(dir.path().join(FILE_NAME)).unwrap(), saved);
        assert_eq!(fs::read(&pak).unwrap(), before);
        assert_eq!(file_stamps(dir.path(), &pak).unwrap(), stamps);
        // A replaced output must not inherit the previous report.
        write_pak(&pak, [9; 32]);
        assert!(load(dir.path(), &pak).unwrap().is_none());
        assert!(needs_scan(Some((dir.path(), false)), &pak));
        // A valid scan with zero conflicts survives restart just like a nonzero scan.
        let empty = InstallReport {
            asset_conflicts: Some(0),
            ..Default::default()
        };
        save(dir.path(), &pak, [9; 32], &empty).unwrap();
        assert_eq!(load(dir.path(), &pak).unwrap().unwrap().count, 0);
        assert!(!needs_scan(Some((dir.path(), false)), &pak));
        fs::remove_file(&pak).unwrap();
        assert!(load(dir.path(), &pak).unwrap().is_none());
    }

    #[test]
    fn asset_conflict_report_rejects_missing_pak_and_bad_json() {
        let dir = tempfile::tempdir().unwrap();
        let pak = dir.path().join("mods_P.pak");
        fs::write(dir.path().join(FILE_NAME), b"not json").unwrap();
        assert!(load(dir.path(), &pak).unwrap().is_none());
        fs::write(&pak, b"not a pak").unwrap();
        assert!(load(dir.path(), &pak).is_err());
        assert!(needs_scan(Some((dir.path(), false)), &pak));
        assert!(needs_scan(Some((dir.path(), true)), &pak));
        assert!(!needs_scan(None, &pak));
    }
}
