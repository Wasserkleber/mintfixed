//! The native (DLL) mod manifest shared by the integrator and the hook, so both read and
//! validate it with one rule. See `docs/native_mods.md`.
//!
//! `mint_installed.txt`, in the installation's storage folder (see `DIR`), is the hook's execution allowlist: a header line, then one
//! `sha256<TAB>installed name<TAB>source path` line per DLL in load order. The hook loads nothing
//! unless the whole file parses; the integrator always replaces it atomically.

/// Native mod storage lives in Mintfixed's application data, never in the game folder:
/// `<data_dir>/native_mods/<installation id>/` holds one DRG installation's copies, allowlist,
/// ownership list, load status and `INSTALL_ID`; `<data_dir>/native_mods/data/<mod>/` is each
/// mod's own folder, shared by every installation.
pub const DIR: &str = "native_mods";
pub const DATA_DIR: &str = "data";
/// In a storage folder: the installation id, so the hook can tell it is the right one.
pub const INSTALL_ID: &str = "install.txt";
/// In a storage folder: the game's `Binaries/Win64` it serves, as Mintfixed saw it. The hook loads
/// only if that is the folder it runs from; `withdraw_all` uses it to find the pointer.
pub const GAME: &str = "game.txt";
/// The game folder's pointer to its storage, in `Binaries/Win64/`. It is what authorizes native
/// loading at all: install and uninstall remove it first, install writes it last.
pub const BOOTSTRAP: &str = "mint_native.txt";
pub const BOOTSTRAP_HEADER: &str = "mint-native-bootstrap 1";
/// Where the storage of earlier development builds lived (`Binaries/Win64/mint_native/`). Never
/// read by the hook; installs remove what Mintfixed left there.
pub const LEGACY_DIR: &str = "mint_native";
/// The execution allowlist the hook reads.
pub const MANIFEST: &str = "mint_installed.txt";
/// Written by the hook at each game start, rewritten whole (atomically) at every step of every
/// DLL's load, so a crash or hang leaves the step it stopped at. Format in `render_status`.
pub const STATUS: &str = "mint_load_status.txt";
pub const STATUS_HEADER: &str = "mint-native-status 1";
/// Installed names carry this prefix, so a copy never takes a system or engine DLL's name.
pub const PREFIX: &str = "mintmod_";
pub const HEADER: &str = "mint-native-manifest 1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub sha256: String,
    /// The installed file name inside the storage folder.
    pub name: String,
    /// The profile path the user trusted (the trust key). Never empty.
    pub source: String,
}

/// A file name that stays inside the storage folder and means the same file on every OS: one plain
/// `mintmod_<name>.dll` name, no separators, drive or stream (`:`), no character Windows refuses or
/// rewrites, no trailing dot or space, and no reserved device name (CON, NUL, COM1, ...). `<name>`
/// is also the mod's own data folder, so it must pass those rules on its own (no `..`, no `CON`).
/// Pure string checks, so Linux and Windows agree.
pub fn is_safe_name(name: &str) -> bool {
    name.len() <= 200 && mod_name(name).is_some_and(is_safe_component)
}

/// The mod's name in an installed name `mintmod_<name>.dll`, which is also its data folder's
/// name. Only meaningful for a name `is_safe_name` accepted.
pub fn mod_name(installed: &str) -> Option<&str> {
    let rest = installed.strip_prefix(PREFIX)?;
    let cut = rest.len().checked_sub(4)?;
    (rest.is_char_boundary(cut) && rest[cut..].eq_ignore_ascii_case(".dll")).then(|| &rest[..cut])
}

/// One path component that Windows and Linux both take as written: not empty, `.` or `..` (those
/// end in a dot), no trailing dot or space (Windows drops them), no reserved device name, no
/// separator, stream or other character Windows refuses.
pub fn is_safe_component(s: &str) -> bool {
    !s.is_empty()
        && !s.ends_with(['.', ' '])
        && !is_reserved_device(s)
        && !s
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
}

/// Windows maps these names, with any extension, to devices. The `mintmod_` prefix keeps them out
/// of installed names, but not out of the mod's name, which is its data folder.
fn is_reserved_device(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name);
    let base = base.trim_end_matches(' ').to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|dev| {
            base.strip_prefix(dev).is_some_and(|n| {
                matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
                    || matches!(n, "\u{b9}" | "\u{b2}" | "\u{b3}")
            })
        })
}

/// The identity of an installed name: two names with the same key are one file in the storage folder.
/// The game folder is Windows' (NTFS, or Wine's case-insensitive lookup under Proton), so names
/// compare case-insensitively on every OS, the way NTFS does: each character's simple uppercase,
/// not full case folding (so `ß` stays `ß`, as NTFS keeps it). Every place that compares installed
/// names goes through this.
pub fn name_key(name: &str) -> String {
    name.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

pub(crate) fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Parse the whole manifest or nothing: any bad line rejects the file.
pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err("missing or unknown manifest header".into());
    }
    let mut out: Vec<Entry> = Vec::new();
    for (i, line) in lines.enumerate() {
        let n = i + 2;
        let mut f = line.splitn(3, '\t');
        let (Some(sha), Some(name), Some(source)) = (f.next(), f.next(), f.next()) else {
            return Err(format!("line {n}: expected 3 fields"));
        };
        if !is_sha256(sha) {
            return Err(format!("line {n}: bad sha256"));
        }
        if !is_safe_name(name) {
            return Err(format!("line {n}: unsafe file name {name:?}"));
        }
        if source.is_empty() {
            return Err(format!("line {n}: no trust source"));
        }
        if out.iter().any(|e| name_key(&e.name) == name_key(name)) {
            return Err(format!("line {n}: {name} listed twice"));
        }
        out.push(Entry {
            sha256: sha.into(),
            name: name.into(),
            source: source.into(),
        });
    }
    Ok(out)
}

/// One step of one DLL's load. The tokens are the file format; `describe` is what people read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadState {
    /// Listed, not reached yet.
    Pending,
    /// The file could not be opened or read.
    Unreadable,
    /// Its bytes are not the ones the user trusted.
    HashMismatch,
    /// Not a valid x64 DLL, or it lacks the required exports. Never mapped.
    InvalidImage,
    /// `LoadLibraryExW` was called: from here its `DllMain` may run.
    Mapping,
    /// Windows refused to map it. Its `DllMain` may still have run (and failed).
    MapFailed,
    /// Mapped (its `DllMain` ran) but built for another API version; `mint_mod_load` not called.
    VersionMismatch,
    /// `mint_mod_load` was called.
    Initializing,
    /// `mint_mod_load` returned non-zero. Its code ran.
    InitFailed,
    /// `mint_mod_load` returned 0.
    Loaded,
    /// The allowlist itself was refused (row `*`): nothing loaded.
    Refused,
}

impl LoadState {
    const ALL: [LoadState; 11] = [
        Self::Pending,
        Self::Unreadable,
        Self::HashMismatch,
        Self::InvalidImage,
        Self::Mapping,
        Self::MapFailed,
        Self::VersionMismatch,
        Self::Initializing,
        Self::InitFailed,
        Self::Loaded,
        Self::Refused,
    ];

    pub fn token(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Unreadable => "unreadable",
            Self::HashMismatch => "hash_mismatch",
            Self::InvalidImage => "invalid_image",
            Self::Mapping => "mapping",
            Self::MapFailed => "map_failed",
            Self::VersionMismatch => "version_mismatch",
            Self::Initializing => "initializing",
            Self::InitFailed => "init_failed",
            Self::Loaded => "loaded",
            Self::Refused => "refused",
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.token() == token)
    }

    /// A step the loader moves on from. Seen in a finished session, it means the game crashed,
    /// hung or was killed right there.
    pub fn in_progress(self) -> bool {
        matches!(self, Self::Pending | Self::Mapping | Self::Initializing)
    }

    /// Whether any of the DLL's own code can have run (its `DllMain` or `mint_mod_load`).
    pub fn code_may_have_run(self) -> bool {
        matches!(
            self,
            Self::Mapping
                | Self::MapFailed
                | Self::VersionMismatch
                | Self::Initializing
                | Self::InitFailed
                | Self::Loaded
        )
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::Pending => "not reached (the game stopped before this DLL)",
            Self::Unreadable => "not loaded: the file could not be read",
            Self::HashMismatch => "not loaded: the file changed since it was trusted",
            Self::InvalidImage => "not loaded: not a valid x64 DLL with the native mod exports",
            Self::Mapping => "interrupted while Windows mapped it (its DllMain ran or was running)",
            Self::MapFailed => "Windows could not load it (its DllMain may have run)",
            Self::VersionMismatch => {
                "mapped, its DllMain ran, but it was built for another API version: not initialized"
            }
            Self::Initializing => "interrupted in mint_mod_load (the game crashed or hung there)",
            Self::InitFailed => "its code ran, but mint_mod_load reported failure",
            Self::Loaded => "initialized",
            Self::Refused => "nothing loaded: the allowlist was refused",
        }
    }
}

/// One status line: the installed name, the hash the loader was told to expect, where it got
/// and a detail (an error text; never a path).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusRow {
    pub name: String,
    pub sha256: String,
    pub state: LoadState,
    pub detail: String,
}

/// The game session a status file belongs to: the hook's process id and its start time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub pid: u32,
    pub started_unix_ms: u128,
}

/// `STATUS_HEADER`, then `session<TAB>pid<TAB>unix ms`, then one
/// `name<TAB>sha256<TAB>state<TAB>detail` line per DLL in load order.
pub fn render_status(session: Session, rows: &[StatusRow]) -> String {
    let mut out = format!(
        "{STATUS_HEADER}\nsession\t{}\t{}\n",
        session.pid, session.started_unix_ms
    );
    for r in rows {
        let detail = r.detail.replace(['\t', '\r', '\n'], " ");
        out.push_str(&format!(
            "{}\t{}\t{}\t{detail}\n",
            r.name,
            r.sha256,
            r.state.token()
        ));
    }
    out
}

/// A status file from this format, or `None` (an older or foreign file is not shown at all).
pub fn parse_status(text: &str) -> Option<(Session, Vec<StatusRow>)> {
    let mut lines = text.lines();
    if lines.next()? != STATUS_HEADER {
        return None;
    }
    let mut f = lines.next()?.split('\t');
    if f.next()? != "session" {
        return None;
    }
    let session = Session {
        pid: f.next()?.parse().ok()?,
        started_unix_ms: f.next()?.parse().ok()?,
    };
    let rows = lines
        .map(|l| {
            let mut f = l.splitn(4, '\t');
            Some(StatusRow {
                name: f.next()?.into(),
                sha256: f.next()?.into(),
                state: LoadState::from_token(f.next()?)?,
                detail: f.next().unwrap_or_default().into(),
            })
        })
        .collect::<Option<_>>()?;
    Some((session, rows))
}

/// The game folder's pointer: which installation, and its storage folder as an absolute path.
/// On Linux the integrator writes the Unix path, which the hook under Wine/Proton converts itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bootstrap {
    pub install_id: String,
    pub storage: String,
}

/// A 16-hex-digit id, as `installation_id` makes.
pub fn is_install_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn render_bootstrap(b: &Bootstrap) -> String {
    format!(
        "{BOOTSTRAP_HEADER}\nid\t{}\nstorage\t{}\n",
        b.install_id, b.storage
    )
}

/// The whole pointer or an error: the hook loads nothing from a pointer it cannot read whole.
/// An absolute path as Mintfixed writes one, judged the same on every OS: a Unix path (`/...`,
/// Mintfixed on Linux), a drive path (`C:\...`) or a UNC path (`\\server\share\...`), with no
/// `.` or `..` component. A relative or drive-relative path would depend on the current directory.
pub fn is_absolute_path(path: &str) -> bool {
    let b = path.as_bytes();
    let rooted = path.starts_with('/')
        || path.starts_with(r"\\")
        || (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && matches!(b[2], b'\\' | b'/'));
    rooted && !path.split(['/', '\\']).any(|c| c == "." || c == "..")
}

pub fn parse_bootstrap(text: &str) -> Result<Bootstrap, String> {
    let mut lines = text.lines();
    if lines.next() != Some(BOOTSTRAP_HEADER) {
        return Err("missing or unknown header".into());
    }
    let mut field = |key: &str| {
        lines
            .next()
            .and_then(|l| l.strip_prefix(key)?.strip_prefix('\t'))
            .map(str::to_owned)
            .ok_or_else(|| format!("missing {key}"))
    };
    let install_id = field("id")?;
    let storage = field("storage")?;
    if !is_install_id(&install_id) {
        return Err("bad installation id".into());
    }
    if !is_absolute_path(&storage) || storage.contains(['\0', '\t']) {
        return Err("the storage path is not an absolute path".into());
    }
    if lines.any(|l| !l.is_empty()) {
        return Err("unexpected trailing lines".into());
    }
    Ok(Bootstrap {
        install_id,
        storage,
    })
}

pub fn render(entries: &[Entry]) -> String {
    let mut out = String::from(HEADER);
    for e in entries {
        out.push('\n');
        out.push_str(&format!("{}\t{}\t{}", e.sha256, e.name, e.source));
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_judged_the_same_on_every_os() {
        for good in [
            "mintmod_a.dll",
            "mintmod_My Mod.v2.DLL",
            "mintmod_console.dll",
        ] {
            assert!(is_safe_name(good), "{good}");
        }
        assert_eq!(mod_name("mintmod_My Mod.v2.DLL"), Some("My Mod.v2"));
        for bad in [
            "",
            "a.dll",
            "mintmod_.dll",
            "mintmod_a.exe",
            r"mintmod_..\x.dll",
            "mintmod_a/b.dll",
            r"mintmod_a\b.dll",
            "mintmod_x.dll:ads",
            "C:mintmod_x.dll",
            "mintmod_a.dll.",
            "mintmod_a.dll ",
            "mintmod_a?.dll",
            "mintmod_a\u{1}.dll",
            // The mod's name is its data folder: it must be a safe folder name by itself.
            "mintmod_..dll",
            "mintmod_...dll",
            "mintmod_a..dll",
            "mintmod_a .dll",
            "mintmod_CON.dll",
            "mintmod_nul.txt.dll",
            "mintmod_com1.dll",
        ] {
            assert!(!is_safe_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn reserved_device_names_are_refused() {
        for name in [
            "CON.dll",
            "nul.x.dll",
            "COM1.dll",
            "lpt9 .dll",
            "AUX",
            "com\u{b9}.dll",
        ] {
            assert!(is_reserved_device(name), "{name}");
            assert!(!is_safe_name(name), "{name}");
        }
        assert!(!is_reserved_device("mintmod_con.dll"));
        assert!(!is_reserved_device("console.dll"));
    }

    #[test]
    fn bootstrap_parses_whole_or_not_at_all() {
        let b = Bootstrap {
            install_id: "0123456789abcdef".into(),
            storage: r"C:\Users\me\AppData\Roaming\mint\data\native_mods\0123456789abcdef".into(),
        };
        assert_eq!(parse_bootstrap(&render_bootstrap(&b)).unwrap(), b);
        let unix = Bootstrap {
            storage: "/home/me/.local/share/mint/native_mods/0123456789abcdef".into(),
            ..b.clone()
        };
        assert_eq!(parse_bootstrap(&render_bootstrap(&unix)).unwrap(), unix);
        for good in [r"\\server\share\mint", r"\\?\C:\mint", "D:/mint"] {
            assert!(is_absolute_path(good), "{good}");
        }
        for bad in [
            String::new(),
            "id\t0123456789abcdef\nstorage\tC:\\x\n".to_string(),
            format!("{BOOTSTRAP_HEADER}\nid\tXYZ\nstorage\tC:\\x\n"),
            format!("{BOOTSTRAP_HEADER}\nid\t0123456789abcdef\n"),
            format!("{BOOTSTRAP_HEADER}\nid\t0123456789abcdef\nstorage\t\n"),
            // The storage path must be absolute, with no `.` or `..`.
            format!("{BOOTSTRAP_HEADER}\nid\t0123456789abcdef\nstorage\tnative_mods\\x\n"),
            format!("{BOOTSTRAP_HEADER}\nid\t0123456789abcdef\nstorage\tC:native_mods\n"),
            format!("{BOOTSTRAP_HEADER}\nid\t0123456789abcdef\nstorage\t\\native_mods\n"),
            format!("{BOOTSTRAP_HEADER}\nid\t0123456789abcdef\nstorage\tC:\\a\\..\\b\n"),
            format!("{BOOTSTRAP_HEADER}\nid\t0123456789abcdef\nstorage\t/a/./b\n"),
            format!("{}extra\n", render_bootstrap(&b)),
        ] {
            assert!(parse_bootstrap(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn status_round_trips_and_rejects_other_formats() {
        let session = Session {
            pid: 42,
            started_unix_ms: 1_700_000_000_000,
        };
        let rows = vec![
            StatusRow {
                name: "mintmod_a.dll".into(),
                sha256: "a".repeat(64),
                state: LoadState::Initializing,
                detail: String::new(),
            },
            StatusRow {
                name: "mintmod_b.dll".into(),
                sha256: "b".repeat(64),
                state: LoadState::InitFailed,
                detail: "mint_mod_load returned 7\twith\na tab".into(),
            },
        ];
        let (s, back) = parse_status(&render_status(session, &rows)).unwrap();
        assert_eq!(s, session);
        assert_eq!(back[0], rows[0]);
        assert_eq!(back[1].detail, "mint_mod_load returned 7 with a tab");
        for state in LoadState::ALL {
            assert_eq!(LoadState::from_token(state.token()), Some(state));
        }
        assert!(
            parse_status("mintmod_a.dll\tab\tloaded\n").is_none(),
            "the old format"
        );
        assert!(parse_status(&format!("{STATUS_HEADER}\nsession\t1\t2\nx\ty\tbogus\n")).is_none());
    }

    #[test]
    fn name_identity_is_ntfs_case_insensitive() {
        assert_eq!(name_key("mintmod_a.dll"), name_key("MINTMOD_A.DLL"));
        assert_eq!(
            name_key("mintmod_\u{e9}.dll"),
            name_key("mintmod_\u{c9}.dll")
        );
        assert_eq!(
            name_key("mintmod_\u{3c3}.dll"),
            name_key("mintmod_\u{3a3}.dll")
        );
        // Simple case mapping only, as NTFS: no ß -> SS.
        assert_ne!(name_key("mintmod_\u{df}.dll"), name_key("mintmod_ss.dll"));
        assert_ne!(name_key("mintmod_a.dll"), name_key("mintmod_b.dll"));
    }

    #[test]
    fn manifest_parses_whole_or_not_at_all() {
        let e = Entry {
            sha256: "a".repeat(64),
            name: "mintmod_a.dll".into(),
            source: r"C:\mods\a.dll".into(),
        };
        let text = render(std::slice::from_ref(&e));
        assert_eq!(parse(&text).unwrap(), vec![e.clone()]);
        assert_eq!(parse(&render(&[])).unwrap(), vec![]);
        let line = |sha: &str, name: &str, src: &str| format!("{HEADER}\n{sha}\t{name}\t{src}\n");
        for bad in [
            String::new(),
            format!("{}\tmintmod_a.dll\tx\n", e.sha256), // no header
            line("abc", "mintmod_a.dll", "x"),
            line(&"A".repeat(64), "mintmod_a.dll", "x"),
            line(&e.sha256, "../a.dll", "x"),
            line(&e.sha256, "mintmod_a.dll", ""),
            format!("{HEADER}\n{}\tmintmod_a.dll\n", e.sha256),
            format!("{text}{}\tMINTMOD_A.dll\tx\n", e.sha256),
            // Unicode case: one file on NTFS, so one name.
            format!(
                "{HEADER}\n{0}\tmintmod_\u{e9}.dll\tx\n{0}\tmintmod_\u{c9}.dll\ty\n",
                e.sha256
            ),
            format!("{text}\n"),
        ] {
            assert!(parse(&bad).is_err(), "{bad:?}");
        }
    }
}
