//! Edit the reporter's own configuration; do not mirror it into PAK metadata.
use std::{io::Write, path::Path};

use anyhow::{Context, Result};

const STATIC_ANALYSIS: &str = "static_analysis";
const SELFTEST_LOGS: &str = "selftest_logs";

// Match the 1.8 loader: first matching key, case-sensitive, no inline comments.
fn is_key(line: &str, key: &str) -> bool {
    let line = line.trim_matches([' ', '\t', '\r', '\n']);
    !line.starts_with('#')
        && !line.starts_with("//")
        && line
            .split_once('=')
            .is_some_and(|(name, _)| name.trim_matches([' ', '\t', '\r', '\n']) == key)
}

fn value<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let (_, value) = body
        .lines()
        .find(|line| is_key(line, key))?
        .split_once('=')?;
    Some(value.trim_matches([' ', '\t', '\r', '\n']))
}

fn updated(body: &str, key: &str, value: bool) -> String {
    let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let setting = format!("{key} = {}", u8::from(value));
    let mut result = String::new();
    let mut found = false;
    for line in body.split_inclusive('\n') {
        if is_key(line, key) {
            if !found {
                result.push_str(&setting);
                result.push_str(if line.ends_with("\r\n") {
                    "\r\n"
                } else if line.ends_with('\n') {
                    "\n"
                } else {
                    ""
                });
                found = true;
            }
            // Remove duplicate active keys: the upstream reader uses the first.
        } else {
            result.push_str(line);
        }
    }
    if !found {
        if !result.is_empty() && !result.ends_with('\n') {
            result.push_str(newline);
        }
        result.push_str(&setting);
        result.push_str(newline);
    }
    result
}

fn read_config(bin_dir: &Path) -> Result<String> {
    let path = bin_dir.join("mintfixed-bpcrash").join("bpcrash.cfg");
    std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))
}

pub(crate) fn static_analysis_enabled(bin_dir: &Path) -> Result<bool> {
    Ok(value(&read_config(bin_dir)?, STATIC_ANALYSIS) == Some("1"))
}

/// Whether the reporter writes its self-test reports at every game start. Unlike
/// static analysis this is on unless the key turns it off, as in the 1.10 loader.
pub(crate) fn selftest_logs_enabled(bin_dir: &Path) -> Result<bool> {
    Ok(value(&read_config(bin_dir)?, SELFTEST_LOGS) != Some("0"))
}

pub(crate) fn set_static_analysis(bin_dir: &Path, value: bool) -> Result<()> {
    set(bin_dir, STATIC_ANALYSIS, value)
}

pub(crate) fn set_selftest_logs(bin_dir: &Path, value: bool) -> Result<()> {
    set(bin_dir, SELFTEST_LOGS, value)
}

fn set(bin_dir: &Path, key: &str, value: bool) -> Result<()> {
    let _guard = super::CRASH_REPORTER_INSTALL_LOCK.try_lock().map_err(|_| {
        anyhow::anyhow!(
            "BP-Crash-Reporter is busy or its installation lock is unavailable; retry shortly"
        )
    })?;
    let path = bin_dir.join("mintfixed-bpcrash").join("bpcrash.cfg");
    let old = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let new = updated(&old, key, value);
    replace_config(&path, &old, &new)
}

/// Called by the installer while holding its lock. Preserve any explicit value,
/// including 0 or an unrecognized value (the upstream loader treats it as off).
pub(super) fn ensure_default(path: &Path) -> Result<bool> {
    add_if_missing(path, STATIC_ANALYSIS, true)
}

/// Mintfixed turns self-test logs off unless the config says otherwise. The
/// reporter itself writes them when the key is missing, so it has to be added.
pub(super) fn ensure_selftest_logs_default(path: &Path) -> Result<bool> {
    add_if_missing(path, SELFTEST_LOGS, false)
}

fn add_if_missing(path: &Path, key: &str, value: bool) -> Result<bool> {
    let old = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    if old.lines().any(|line| is_key(line, key)) {
        return Ok(false);
    }
    let new = updated(&old, key, value);
    replace_config(path, &old, &new)?;
    Ok(true)
}

fn replace_config(path: &Path, old: &str, new: &str) -> Result<()> {
    if old == new {
        return Ok(());
    }
    let dir = path.parent().context("missing bpcrash.cfg directory")?;
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    staged
        .as_file()
        .set_permissions(std::fs::metadata(path)?.permissions())?;
    staged.write_all(new.as_bytes())?;
    staged.as_file().sync_all()?;
    // Avoid overwriting a manual config edit observed while preparing the write.
    anyhow::ensure!(
        std::fs::read_to_string(path)? == old,
        "bpcrash.cfg changed; retry the setting"
    );
    staged
        .persist(path)
        .with_context(|| format!("replace {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(body: &str) -> bool {
        value(body, STATIC_ANALYSIS) == Some("1")
    }

    #[test]
    fn selftest_logs_are_on_unless_the_key_is_zero() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("mintfixed-bpcrash");
        std::fs::create_dir(&dir).unwrap();
        for (body, on) in [
            ("process = custom.exe\n", true),
            ("# selftest_logs = 0\n", true),
            ("selftest_logs = 1\n", true),
            ("static_analysis = 0\n", true),
            ("selftest_logs = 0\n", false),
        ] {
            std::fs::write(dir.join("bpcrash.cfg"), body).unwrap();
            assert_eq!(selftest_logs_enabled(temp.path()).unwrap(), on, "{body}");
        }
    }

    #[test]
    fn selftest_logs_and_static_analysis_do_not_touch_each_other() {
        let old = "process = custom.exe\r\nstatic_analysis = 1\r\n";
        let quiet = updated(old, SELFTEST_LOGS, false);
        assert_eq!(quiet, format!("{old}selftest_logs = 0\r\n"));
        assert_eq!(
            updated(&quiet, STATIC_ANALYSIS, false),
            "process = custom.exe\r\nstatic_analysis = 0\r\nselftest_logs = 0\r\n"
        );
    }

    #[test]
    fn static_analysis_default_migration_preserves_explicit_values() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("bpcrash.cfg");
        let old = "# keep me\r\nprocess = custom.exe\r\n# static_analysis = 0\r\n";
        std::fs::write(&path, old).unwrap();
        assert!(ensure_default(&path).unwrap());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{old}static_analysis = 1\r\n")
        );
        assert!(!ensure_default(&path).unwrap());
        for explicit in [
            "static_analysis = 0\n",
            "static_analysis = 1\n",
            "static_analysis = invalid\n",
            "static_analysis = 0\nstatic_analysis = 1\n",
        ] {
            std::fs::write(&path, explicit).unwrap();
            assert!(!ensure_default(&path).unwrap());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), explicit);
        }
    }

    #[test]
    fn selftest_logs_default_to_off_and_keep_explicit_values() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("bpcrash.cfg");
        std::fs::write(&path, "process = custom.exe\n").unwrap();
        assert!(ensure_selftest_logs_default(&path).unwrap());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "process = custom.exe\nselftest_logs = 0\n"
        );
        for explicit in ["selftest_logs = 0\n", "selftest_logs = 1\n"] {
            std::fs::write(&path, explicit).unwrap();
            assert!(!ensure_selftest_logs_default(&path).unwrap());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), explicit);
        }
    }

    #[test]
    fn static_analysis_respects_first_key_and_upstream_missing_key_is_off() {
        assert!(!enabled("process = FSD.exe\n# static_analysis = 1\n"));
        assert!(!enabled("static_analysis = 0\nstatic_analysis = 1\n"));
        assert!(!enabled("static_analysis = 1 # inline comment\n"));
        assert!(enabled(
            " // static_analysis = 0\r\n static_analysis = 1 \r\n"
        ));
    }

    #[test]
    fn static_analysis_preserves_unrelated_settings_and_line_endings() {
        let old = "# keep me\r\nprocess = custom.exe\r\npaks = D:\\mods\r\nstatic_analysis = 0\r\nstatic_analysis = 1\r\n";
        let new = updated(old, STATIC_ANALYSIS, true);
        assert_eq!(
            new,
            "# keep me\r\nprocess = custom.exe\r\npaks = D:\\mods\r\nstatic_analysis = 1\r\n"
        );
        assert!(enabled(&new));
        assert!(!enabled(&updated(&new, STATIC_ANALYSIS, false)));
        assert_eq!(
            updated("process = custom.exe", STATIC_ANALYSIS, true),
            "process = custom.exe\nstatic_analysis = 1\n"
        );
    }

    #[test]
    fn static_analysis_updates_existing_config_without_creating_missing_one() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("mintfixed-bpcrash");
        std::fs::create_dir(&dir).unwrap();
        assert!(set_static_analysis(temp.path(), true).is_err());
        assert!(!dir.join("bpcrash.cfg").exists());
        std::fs::write(dir.join("bpcrash.cfg"), "process = custom.exe\n").unwrap();
        set_static_analysis(temp.path(), true).unwrap();
        assert!(static_analysis_enabled(temp.path()).unwrap());
        set_static_analysis(temp.path(), false).unwrap();
        assert!(!static_analysis_enabled(temp.path()).unwrap());
        // Same test, not its own: the setters share one try_lock, and tests run in parallel.
        set_selftest_logs(temp.path(), false).unwrap();
        assert!(!selftest_logs_enabled(temp.path()).unwrap());
        set_selftest_logs(temp.path(), true).unwrap();
        assert!(selftest_logs_enabled(temp.path()).unwrap());
    }
}
