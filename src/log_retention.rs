//! Retain the last 30 days of application log events, including continuations.
use chrono::{DateTime, Utc};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Write},
    path::Path,
    time::{Duration, SystemTime},
};

const RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub(crate) fn prune(path: &Path) -> io::Result<()> {
    let Some(cutoff) = SystemTime::now().checked_sub(RETENTION) else {
        return Ok(());
    };
    prune_before(path, DateTime::<Utc>::from(cutoff))
}

// tracing-subscriber's full formatter starts each event with an RFC3339
// timestamp and a level. Indented/multiline messages belong to that event.
// Preserve unknown timestamps and the undated prefix rather than guessing.
fn event_timestamp(line: &[u8]) -> Option<Option<DateTime<Utc>>> {
    if !line.first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let mut fields = line
        .split(|byte| byte.is_ascii_whitespace())
        .filter(|field| !field.is_empty());
    let timestamp = fields.next()?;
    let level = fields.next()?;
    if !matches!(level, b"TRACE" | b"DEBUG" | b"INFO" | b"WARN" | b"ERROR") {
        return None;
    }
    if !timestamp.contains(&b'T') {
        return None;
    }
    Some(
        std::str::from_utf8(timestamp)
            .ok()
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.with_timezone(&Utc)),
    )
}

fn prune_before(path: &Path, cutoff: DateTime<Utc>) -> io::Result<()> {
    let input = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let original = input.metadata()?;
    let mut input = BufReader::new(input);
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(directory)?;
    let mut line = Vec::new();
    let mut keep = true;
    let mut removed = false;
    {
        let mut writer = io::BufWriter::new(output.as_file_mut());
        while input.read_until(b'\n', &mut line)? != 0 {
            if let Some(timestamp) = event_timestamp(&line) {
                keep = timestamp.is_none_or(|timestamp| timestamp >= cutoff);
            }
            if keep {
                writer.write_all(&line)?;
            } else {
                removed = true;
            }
            line.clear();
        }
        writer.flush()?;
    }
    drop(input);
    if !removed {
        return Ok(());
    }

    // Avoid replacing a log that another process changed during the scan.
    // Cleanup is best effort; the existing file is kept on failure.
    let current = std::fs::metadata(path)?;
    if original.len() != current.len() || original.modified()? != current.modified()? {
        return Ok(());
    }
    output.as_file().set_permissions(original.permissions())?;
    output.as_file().sync_all()?;
    output.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cutoff() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-01T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn keeps_recent_events_and_continuations_at_exact_cutoff() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mint.log");
        let prefix = b"undated header\n";
        let old = b"2026-12-01T11:59:59.999Z DEBUG mint: old\n  old detail\n";
        let recent = b"2026-12-01T12:00:00Z  INFO mint: retained\n  details\r\n";
        let newer = b"2026-12-02T00:00:00Z WARN mint: retained too\n";
        std::fs::write(&path, [prefix.as_slice(), old, recent, newer].concat()).unwrap();
        prune_before(&path, cutoff()).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            [prefix.as_slice(), recent, newer].concat()
        );
    }

    #[test]
    fn preserves_unparseable_events_and_non_utf8_message_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mint.log");
        let old = b"2026-11-01T00:00:00Z INFO mint: old\n";
        let retained = b"2026-99-99T00:00:00Z INFO mint: unknown timestamp\n\xff detail\n";
        std::fs::write(&path, [old.as_slice(), retained].concat()).unwrap();
        prune_before(&path, cutoff()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), retained);
    }

    #[test]
    fn missing_and_recent_only_logs_are_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mint.log");
        prune_before(&path, cutoff()).unwrap();
        assert!(!path.exists());
        let recent = b"2026-12-02T00:00:00Z INFO mint: recent\n";
        std::fs::write(&path, recent).unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        prune_before(&path, cutoff()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), recent);
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
