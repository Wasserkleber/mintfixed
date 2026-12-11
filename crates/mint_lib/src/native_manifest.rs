//! The native (DLL) mod manifest shared by the integrator and the hook, so both read and
//! validate it with one rule. See `docs/native_mods.md`.
//!
//! `mint_native/mint_installed.txt` is the hook's execution allowlist: a header line, then one
//! `sha256<TAB>installed name<TAB>source path` line per DLL in load order. The hook loads nothing
//! unless the whole file parses; the integrator always replaces it atomically.

pub const DIR: &str = "mint_native";
/// The execution allowlist the hook reads.
pub const MANIFEST: &str = "mint_installed.txt";
/// Written by the hook at each game start: one `name<TAB>sha256<TAB>outcome` line per DLL.
pub const STATUS: &str = "mint_load_status.txt";
/// Installed names carry this prefix, so a copy never takes a system or engine DLL's name.
pub const PREFIX: &str = "mintmod_";
pub const HEADER: &str = "mint-native-manifest 1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub sha256: String,
    /// The installed file name inside `mint_native/`.
    pub name: String,
    /// The profile path the user trusted (the trust key). Never empty.
    pub source: String,
}

/// A file name that stays inside `mint_native/` and means the same file on every OS: one plain
/// `mintmod_*.dll` name, no separators, drive or stream (`:`), no character Windows refuses or
/// rewrites, no trailing dot or space, and no reserved device name (CON, NUL, COM1, ...).
/// Pure string checks, so Linux and Windows agree.
pub fn is_safe_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(middle) = name
        .strip_prefix(PREFIX)
        .filter(|_| lower.ends_with(".dll"))
        .map(|rest| &rest[..rest.len() - 4])
    else {
        return false;
    };
    !middle.is_empty()
        && name.len() <= 200
        && !is_reserved_device(name)
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
}

/// Windows maps these names, with any extension, to devices. The `mintmod_` prefix already keeps
/// them out; the check stays so the rule does not silently depend on the prefix.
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

fn is_sha256(s: &str) -> bool {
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
        if out.iter().any(|e| e.name.eq_ignore_ascii_case(name)) {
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
        for good in ["mintmod_a.dll", "mintmod_My Mod.v2.DLL", "mintmod_con.dll"] {
            assert!(is_safe_name(good), "{good}");
        }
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
            format!("{text}\n"),
        ] {
            assert!(parse(&bad).is_err(), "{bad:?}");
        }
    }
}
