//! A mod file's `.pak` bytes, opened once and shared by every thread that reads entries from it.
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use super::*;

/// A plain `.pak` stays on disk and is read with positioned reads; a zip's first `.pak` is inflated into
/// memory once (mod.io serves zips). Cloning is cheap: each worker takes its own `reader()` and seek position.
#[derive(Clone)]
pub(crate) enum PakSource {
    Memory { bytes: Arc<[u8]>, member: Arc<str> },
    File(Arc<std::fs::File>, u64),
}

impl PakSource {
    pub(crate) fn open(file: fs::File) -> Result<Self, IntegrationError> {
        Self::open_std(file.into_parts().0)
    }

    pub(super) fn open_std(mut file: std::fs::File) -> Result<Self, IntegrationError> {
        // Check for a pak first: its footer and index are a few reads at the end of the file. The zip reader,
        // given a file that is not a zip, searches all of it for a zip directory, a full read of a large pak.
        // Anything that is not a pak goes to the zip reader as before, zips with leading data included.
        let is_pak = repak::PakBuilder::new()
            .reader(&mut std::io::BufReader::new(&mut file))
            .is_ok();
        file.seek(SeekFrom::Start(0))?;
        let archive = (!is_pak)
            .then(|| zip::ZipArchive::new(&mut file).ok())
            .flatten();
        let Some(mut archive) = archive else {
            let len = file.metadata()?.len();
            return Ok(Self::File(Arc::new(file), len));
        };
        let mut has_ue4ss_script = false;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|_| IntegrationError::GenericError {
                    msg: "failed to extract file in zip archive".to_string(),
                })?;
            let Some(path) = entry.enclosed_name() else {
                continue;
            };
            if !entry.is_file() {
                continue;
            }
            // Inspect the entry name only; never load or execute Lua from a PAK archive.
            has_ue4ss_script |= is_ue4ss_script_entry(entry.name());
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pak"))
            {
                let mut buf = Vec::with_capacity(entry.size() as usize);
                entry.read_to_end(&mut buf)?;
                return Ok(Self::Memory {
                    bytes: buf.into(),
                    member: Arc::from(entry.name()),
                });
            }
        }
        // A PAK takes precedence in mixed archives. Only classify the archive as
        // unsupported once all entries have been checked for a usable PAK.
        if has_ue4ss_script {
            return Err(IntegrationError::UnsupportedUe4ss);
        }
        Err(IntegrationError::ArchiveMissingPak)
    }

    // Remember the ZIP member actually chosen by integration. Arc keeps cloning cheap.
    pub(crate) fn selected_member(&self) -> Option<&str> {
        match self {
            Self::Memory { member, .. } => Some(member.as_ref()),
            Self::File(..) => None,
        }
    }

    pub(crate) fn reader(&self) -> SourceReader {
        SourceReader {
            source: self.clone(),
            pos: 0,
        }
    }

    fn len(&self) -> u64 {
        match self {
            Self::Memory { bytes, .. } => bytes.len() as u64,
            Self::File(_, len) => *len,
        }
    }
}

/// UE4SS Lua mods use a Scripts/main.lua entry point, optionally under a mod directory.
fn is_ue4ss_script_entry(name: &str) -> bool {
    let mut parts = name.rsplit(['/', '\\']);
    matches!((parts.next(), parts.next()), (Some(file), Some(dir))
        if file.eq_ignore_ascii_case("main.lua") && dir.eq_ignore_ascii_case("Scripts"))
}

pub(crate) struct SourceReader {
    source: PakSource,
    pos: u64,
}

impl Read for SourceReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = match &self.source {
            PakSource::Memory { bytes, .. } => {
                let rest = bytes.get(self.pos as usize..).unwrap_or_default();
                let n = rest.len().min(buf.len());
                buf[..n].copy_from_slice(&rest[..n]);
                n
            }
            #[cfg(windows)]
            PakSource::File(file, _) => {
                std::os::windows::fs::FileExt::seek_read(&**file, buf, self.pos)?
            }
            #[cfg(unix)]
            PakSource::File(file, _) => {
                std::os::unix::fs::FileExt::read_at(&**file, buf, self.pos)?
            }
        };
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SourceReader {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::End(d) => self.source.len().checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = pos.ok_or_else(|| std::io::Error::other("seek before the start of the pak"))?;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod selected_member_tests {
    use super::*;
    use std::io::Write;

    fn zip_fixture(entries: &[(&str, &[u8])]) -> tempfile::NamedTempFile {
        let temp = tempfile::NamedTempFile::new().unwrap();
        let mut writer = zip::ZipWriter::new(temp.reopen().unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for &(name, data) in entries {
            writer.start_file(name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
        temp
    }

    #[test]
    fn ue4ss_only_zip_reports_unsupported_mod_type() {
        let temp = zip_fixture(&[("ShieldTransferIndicators/Scripts/main.lua", b"-- Lua")]);
        let result = PakSource::open(fs_err::File::open(temp.path()).unwrap());
        assert!(matches!(result, Err(IntegrationError::UnsupportedUe4ss)));
    }

    #[test]
    fn ue4ss_entry_detection_handles_case_and_path_separators() {
        for name in [
            "Scripts/main.lua",
            "Mods/Example/SCRIPTS/MAIN.LUA",
            r"Example\Scripts\main.lua",
        ] {
            assert!(is_ue4ss_script_entry(name), "{name}");
        }
        for name in [
            "main.lua",
            "Scripts/other.lua",
            "NotScripts/main.lua",
            "Scripts/main.lua.txt",
        ] {
            assert!(!is_ue4ss_script_entry(name), "{name}");
        }
    }

    #[test]
    fn mixed_ue4ss_and_pak_zip_still_selects_pak() {
        let temp = zip_fixture(&[
            ("Example/Scripts/main.lua", b"-- Lua"),
            ("Example/mod.pak", b"pak payload"),
        ]);
        let source = PakSource::open(fs_err::File::open(temp.path()).unwrap()).unwrap();
        assert_eq!(source.selected_member(), Some("Example/mod.pak"));
        let mut payload = Vec::new();
        source.reader().read_to_end(&mut payload).unwrap();
        assert_eq!(payload, b"pak payload");
    }

    #[test]
    fn uppercase_pak_member_is_supported() {
        let temp = zip_fixture(&[("Example/MOD.PAK", b"pak payload")]);
        let source = PakSource::open(fs_err::File::open(temp.path()).unwrap()).unwrap();
        assert_eq!(source.selected_member(), Some("Example/MOD.PAK"));
    }

    #[test]
    fn unrelated_non_pak_zip_reports_missing_pak() {
        let temp = zip_fixture(&[("README.txt", b"text"), ("other.lua", b"-- Lua")]);
        let result = PakSource::open(fs_err::File::open(temp.path()).unwrap());
        assert!(matches!(result, Err(IntegrationError::ArchiveMissingPak)));
    }

    #[test]
    fn zip_source_remembers_only_the_first_installed_member() {
        let temp = tempfile::NamedTempFile::new().unwrap();
        let mut writer = zip::ZipWriter::new(temp.reopen().unwrap());
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("first.pak", options).unwrap();
        writer.write_all(b"first source").unwrap();
        writer.start_file("second.pak", options).unwrap();
        writer.write_all(b"second source").unwrap();
        writer.finish().unwrap();

        let source = PakSource::open(fs_err::File::open(temp.path()).unwrap()).unwrap();
        assert_eq!(source.selected_member(), Some("first.pak"));
        let mut payload = Vec::new();
        source.reader().read_to_end(&mut payload).unwrap();
        assert_eq!(payload, b"first source");
    }

    #[test]
    fn zip_with_leading_data_is_still_a_zip() {
        let mut zip_bytes = std::io::Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(&mut zip_bytes);
        writer
            .start_file("mod.pak", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"pak inside").unwrap();
        writer.finish().unwrap();
        // A self-extracting archive: an executable stub before the zip.
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"MZ self-extractor stub").unwrap();
        file.write_all(zip_bytes.get_ref()).unwrap();

        let source = PakSource::open(fs_err::File::open(file.path()).unwrap()).unwrap();
        assert_eq!(source.selected_member(), Some("mod.pak"));
        let mut payload = Vec::new();
        source.reader().read_to_end(&mut payload).unwrap();
        assert_eq!(payload, b"pak inside");
    }

    #[test]
    fn plain_pak_is_read_from_the_file() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let mut pak = repak::PakBuilder::new().writer(
            &mut file,
            repak::Version::V11,
            "../../../".into(),
            None,
        );
        pak.write_file("FSD/a.uasset", false, b"asset").unwrap();
        pak.write_index().unwrap();

        let source = PakSource::open(fs_err::File::open(file.path()).unwrap()).unwrap();
        assert!(matches!(source, PakSource::File(..)));
    }
}
