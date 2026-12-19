//! Detect BP-Crash-Reporter crash reports on Mintfixed startup.
//! Keep this independent of the reporter installer and the in-game hook.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::state::State;
use mint_lib::DRGInstallation;

const MAX_REPORT_READ: u64 = 128 * 1024;
const MAX_ATTRIBUTION_READ: u64 = 32 * 1024 * 1024;
const MAX_STARTUP_SCAN: usize = 50;
const SEEN_FILE: &str = "bpcrash-last-acknowledged.txt";
const ATTRIBUTION_MARKER: &str = "--- mintfixed mod attribution (bpcrash.exe) ---";
const BITFIX_MARKER: &str = "--- bitfix patches (written by bpcrash.exe from bitfix.txt) ---";
const BLUEPRINT_MARKER: &str = "--- blueprint function compatibility (mintfixed) ---";
const PAK_COMPAT_MARKER: &str = "--- blueprint compatibility (bpcrash.exe, from the paks) ---";
const STATIC_MARKER: &str = "--- static Blueprint symbol evidence (bpcrash.exe) ---";

#[derive(Clone, Debug, PartialEq, Eq)]
enum ModAttribution {
    Pending,
    Unavailable,
    NoMatch,
    Candidates(Vec<String>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ReportInfo {
    version: Option<String>,
    detail: Option<String>,
    assertion: bool,
    compatibility: Vec<String>,
    stale_copies: Vec<VerifiedStaleCopy>,
    static_evidence: StaticEvidence,
}

#[derive(Clone)]
pub(in crate::gui) struct RecentCrash {
    path: PathBuf,
    seen_file: PathBuf,
    name: String,
    timestamp: String,
    attribution: ModAttribution,
    bitfix: Vec<String>,
    info: ReportInfo,
    open_error: Option<String>,
}

/// Only look inside the selected DRG installation; never scan arbitrary folders.
/// A report is acknowledged when the user closes the popup or clicks Dismiss.
pub(in crate::gui) fn find_recent_unseen(state: &State) -> Option<RecentCrash> {
    let pak = state.config.drg_pak_path.as_deref()?;
    let installation = DRGInstallation::from_pak_path(pak).ok()?;
    let reports_dir = installation.binaries_directory().join("mintfixed-bpcrash");
    let seen_file = state.dirs.data_dir.join(SEEN_FILE);
    find_latest_unseen_report(&reports_dir, &seen_file)
}

fn find_latest_unseen_report(reports_dir: &Path, seen_file: &Path) -> Option<RecentCrash> {
    // Names contain the reporter's local timestamp, so lexical ordering
    // ignores the later modification time caused by post-exit triage. Walk
    // newest first and stop at the first real crash: every game start writes
    // two self-test reports, so opening the whole folder grows without bound.
    let mut names = report_paths(reports_dir);
    names.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    // Only the newest names count as "recent"; a crash behind more
    // than this many later reports (about 25 clean game starts) is not shown.
    let latest = names
        .into_iter()
        .take(MAX_STARTUP_SCAN)
        .find_map(|(name, path)| {
            let file = std::fs::File::open(&path).ok()?;
            let mut bytes = Vec::new();
            file.take(MAX_REPORT_READ).read_to_end(&mut bytes).ok()?;
            let body = String::from_utf8_lossy(&bytes);
            if !is_crash_report(&body) {
                return None;
            }
            Some((name, path))
        });
    let (name, path) = latest?;
    // Full path disambiguates multiple DRG installations using the same appdata.
    let id = path.to_string_lossy();
    if std::fs::read_to_string(seen_file)
        .ok()
        .is_some_and(|seen| seen.trim() == id.as_ref() as &str)
    {
        return None;
    }
    let (attribution, bitfix, info) = read_attributions(&path);
    Some(RecentCrash {
        timestamp: format_report_timestamp(&name).unwrap_or_else(|| name.clone()),
        name,
        attribution,
        bitfix,
        info,
        path,
        seen_file: seen_file.to_path_buf(),
        open_error: None,
    })
}

fn read_attributions(path: &Path) -> (ModAttribution, Vec<String>, ReportInfo) {
    let Ok(file) = std::fs::File::open(path) else {
        return (ModAttribution::Pending, Vec::new(), ReportInfo::default());
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_ATTRIBUTION_READ + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return (ModAttribution::Pending, Vec::new(), ReportInfo::default());
    }
    if bytes.len() as u64 > MAX_ATTRIBUTION_READ {
        // Keep the basic error description even if attribution exceeds its size limit.
        let header = String::from_utf8_lossy(&bytes[..MAX_REPORT_READ as usize]);
        let complete = header
            .rsplit_once('\n')
            .map_or("", |(complete, _)| complete);
        return (
            ModAttribution::Unavailable,
            Vec::new(),
            ReportInfo {
                detail: parse_crash_detail(complete),
                assertion: history_has_assertion(complete),
                ..ReportInfo::default()
            },
        );
    }
    let body = String::from_utf8_lossy(&bytes);
    // Ignore a trailing partial line while the reporter appends its findings.
    let complete = body.rsplit_once('\n').map_or("", |(complete, _)| complete);
    (
        parse_mod_attribution(complete),
        parse_bitfix(complete),
        parse_report_info(complete),
    )
}

// Present the reporter's recorded error fields, without interpreting exception codes.
// Assertions take precedence; native exception details and the header reason are fallbacks.
fn parse_crash_detail(body: &str) -> Option<String> {
    if !body.starts_with("=== BPCrashHandler report ===") {
        return None;
    }
    let mut in_header = true;
    let mut in_native = false;
    let mut reason = None;
    let mut code = None;
    let mut access = None;
    for line in body.lines().skip(1).map(str::trim) {
        if line.starts_with("---") {
            in_header = false;
            in_native = line == "--- native context ---";
            continue;
        }
        if !in_header && !in_native {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            // Older reports and fixtures may put the assertion before any section.
            "assert" => return Some(value.to_owned()),
            "reason" if in_header && reason.is_none() => reason = Some(value),
            "code" if in_native && code.is_none() => code = Some(value),
            "access" if in_native && access.is_none() => access = Some(value),
            _ => {}
        }
    }
    match (code, access) {
        (Some(code), Some(access)) => Some(format!("{code}\nAccess: {access}")),
        (Some(code), None) => Some(code.to_owned()),
        (None, _) => reason.map(str::to_owned),
    }
}

// Translate only the reporter's explicit verdicts. Do not infer a diagnosis from
// package names, stack addresses or the current mod profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct StaticEvidence {
    ownership: Option<String>,
    analysis_seen: bool,
    analysis_verified: bool,
    coverage: Option<String>,
    exports: Vec<String>,
    imports: Vec<String>,
    writes: Vec<String>,
    owners: Vec<String>,
}

fn static_evidence_name(value: &str) -> Option<&str> {
    let (name, order) = value.rsplit_once(" (integration_order=")?;
    order.strip_suffix(')')?.parse::<u64>().ok()?;
    let name = name.trim();
    (!name.is_empty() && name.len() <= 4096).then_some(name)
}

fn parse_static_evidence(body: &str) -> StaticEvidence {
    use std::collections::BTreeMap;
    let mut result = StaticEvidence::default();
    let mut section = "";
    let mut analysis_status = None;
    let mut exports = BTreeMap::new();
    let mut imports = BTreeMap::new();
    // A mod field alone is not ownership evidence; require the paired effective status.
    let mut records: BTreeMap<(u8, usize), (bool, Option<&str>)> = BTreeMap::new();
    for line in body.lines().map(str::trim) {
        if line.starts_with("---") {
            section = line;
            if section == STATIC_MARKER {
                result.analysis_seen = true;
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if section == ATTRIBUTION_MARKER && key == "ownership.status" {
            if matches!(value, "verified_current_installation" | "stale" | "invalid") {
                result.ownership = Some(value.to_owned());
            }
            continue;
        }
        if section != STATIC_MARKER {
            continue;
        }
        match key {
            "analysis.ownership" => {
                analysis_status = Some(value);
                if matches!(
                    value,
                    "verified_current_installation" | "stale" | "invalid" | "unavailable"
                ) {
                    result.ownership = Some(value.to_owned());
                }
            }
            "static_mod_evidence.coverage" => {
                if value.len() <= 128 {
                    result.coverage = Some(value.to_owned());
                }
            }
            _ => {
                for (prefix, group) in [
                    ("static_mod_evidence.export_definition[", &mut exports),
                    ("static_mod_evidence.resolved_import[", &mut imports),
                ] {
                    // Keep every reported entry; only the per-name length is bounded.
                    if let Some(index) = indexed_key(key, prefix, "].mod")
                        && let Some(name) = static_evidence_name(value)
                    {
                        group.insert(index, name);
                    }
                }
                for (kind, prefix) in [
                    (0, "static_write["),
                    (1, "symbol_match["),
                    (2, "frame_map["),
                ] {
                    if let Some(index) = indexed_key(key, prefix, "].ownership") {
                        records.entry((kind, index)).or_default().0 = value == "effective";
                    }
                    if let Some(index) = indexed_key(key, prefix, "].mod")
                        && !value.is_empty()
                        && value.len() <= 4096
                    {
                        records.entry((kind, index)).or_default().1 = Some(value);
                    }
                }
            }
        }
    }
    result.analysis_verified = analysis_status == Some("verified_current_installation");
    if result.analysis_verified {
        fn add(group: &mut Vec<String>, name: &str) {
            if !group.iter().any(|existing| existing == name) {
                group.push(name.to_owned());
            }
        }
        for name in exports.into_values() {
            add(&mut result.exports, name);
        }
        for name in imports.into_values() {
            add(&mut result.imports, name);
        }
        for ((kind, _), (effective, name)) in records {
            if effective && let Some(name) = name {
                if kind == 0 {
                    add(&mut result.writes, name);
                }
                add(&mut result.owners, name);
            }
        }
    }
    result
}

fn parse_report_info(body: &str) -> ReportInfo {
    let mut info = ReportInfo {
        detail: parse_crash_detail(body),
        assertion: history_has_assertion(body),
        static_evidence: parse_static_evidence(body),
        stale_copies: parse_verified_stale_copies(body),
        ..ReportInfo::default()
    };
    if body.starts_with("=== BPCrashHandler report ===") {
        info.version = body
            .lines()
            .take(8)
            .take_while(|line| !line.trim_start().starts_with("---"))
            .filter_map(|line| line.split_once(':'))
            .find_map(|(key, value)| {
                let value = value.trim();
                (key.trim() == "version" && !value.is_empty() && value.len() <= 128)
                    .then(|| value.to_owned())
            });
    }
    let mut in_compat = false;
    for line in body.lines().map(str::trim) {
        if line.starts_with("---") {
            in_compat = line == PAK_COMPAT_MARKER;
        } else if in_compat
            && let Some((key, value)) = line.split_once(':')
            && key.trim() == "verdict"
        {
            let description = match value.trim() {
                "stale_copy" => "Outdated Blueprint replacement detected.",
                "probable_stale_copy" => "Potential outdated Blueprint replacement.",
                "no_stale_copy_found" => "No stale Blueprint replacement found by the reporter.",
                "parent_package_not_installed" => {
                    "Required parent package not found by the reporter."
                }
                "parent_package_present" => {
                    "Parent package present; possible dependency version mismatch."
                }
                _ => continue,
            };
            if !info.compatibility.iter().any(|item| item == description) {
                info.compatibility.push(description.to_owned());
            }
        }
    }
    info
}

#[cfg(test)]
fn read_mod_attribution(path: &Path) -> ModAttribution {
    read_attributions(path).0
}

#[cfg(test)]
fn read_bitfix(path: &Path) -> Vec<String> {
    read_attributions(path).1
}

/// Only read the reporter's own section, and retain the evidence category.
/// The reporter analyses the crashed session; Mintfixed only presents its findings.
fn parse_bitfix(body: &str) -> Vec<String> {
    body.lines()
        .skip_while(|line| line.trim() != BITFIX_MARKER)
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with("---"))
        .filter_map(|line| line.split_once(':'))
        .filter_map(|(key, value)| {
            let value = value.trim();
            if value.is_empty() {
                return None;
            }
            match key.trim() {
                "observed" => Some(format!("• Patched crash bytes: {value}")),
                "changed" => Some(format!("• Bytes changed since patch: {value}")),
                "near" => Some(format!("• Nearby patch (candidate): {value}")),
                "frame" => Some(format!("• Near raw stack address (candidate): {value}")),
                "verdict" => Some(value.to_owned()),
                _ => None,
            }
        })
        .collect()
}

fn indexed_key(key: &str, prefix: &str, suffix: &str) -> Option<usize> {
    key.strip_prefix(prefix)?
        .strip_suffix(suffix)?
        .parse::<usize>()
        .ok()
        .filter(|index| *index > 0)
}

// The 1.5+ PAK analysis emits names as "name (integration_order N)".
// Strip only a valid numeric suffix so names can be deduplicated against 1.3+ evidence.
fn compatibility_mod_name(value: &str) -> Option<&str> {
    let (name, order) = value.rsplit_once(" (integration_order ")?;
    order.strip_suffix(')')?.parse::<u64>().ok()?;
    let name = name.trim();
    (!name.is_empty()).then_some(name)
}

// Modern reporter records carry effective ownership explicitly, instead of
// appending an integration-order suffix to the mod name. Treat those names as
// candidates only when the crashed installation and package ownership agree.
#[derive(Clone, Debug, PartialEq, Eq)]
struct VerifiedStaleCopy {
    name: String,
    package: String,
    missing_function: String,
    target_related: bool,
    probable: bool,
}

fn parse_verified_stale_copies(body: &str) -> Vec<VerifiedStaleCopy> {
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Record<'a> {
        package: Option<&'a str>,
        ownership: Option<&'a str>,
        relation: Option<&'a str>,
        mods: BTreeMap<usize, &'a str>,
    }

    let mut records: BTreeMap<usize, Record<'_>> = BTreeMap::new();
    let mut section = "";
    let mut ownership = None;
    let mut status = None;
    let mut snapshot = false;
    let mut verdict = None;
    let mut function = None;
    for line in body.lines().map(str::trim) {
        if line.starts_with("---") {
            section = line;
            if section == PAK_COMPAT_MARKER {
                records.clear();
                verdict = None;
                function = None;
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if value.is_empty() || value.len() > 4096 {
            continue;
        }
        if section == ATTRIBUTION_MARKER {
            match key {
                "ownership.status" => ownership = Some(value),
                "status" => status = Some(value),
                "result.snapshot_crash_match" => {
                    snapshot = value == "installed_pak_size_and_mtime_match";
                }
                _ => {}
            }
        } else if section == PAK_COMPAT_MARKER {
            match key {
                "verdict" => verdict = Some(value),
                "failure.function" => function = Some(value),
                _ => {
                    let Some(rest) = key.strip_prefix("stale_copy[") else {
                        continue;
                    };
                    let Some((index, field)) = rest.split_once("].") else {
                        continue;
                    };
                    let Ok(index) = index.parse::<usize>() else {
                        continue;
                    };
                    if index == 0 {
                        continue;
                    }
                    let record = records.entry(index).or_default();
                    match field {
                        "package" => record.package = Some(value),
                        "ownership" => record.ownership = Some(value),
                        "relation" => record.relation = Some(value),
                        _ => {
                            if let Some(index) = indexed_key(field, "mod[", "]") {
                                record.mods.insert(index, value);
                            }
                        }
                    }
                }
            }
        }
    }
    if ownership != Some("verified_current_installation")
        || !snapshot
        || status.is_some_and(|s| s != "no_recognized_assets_or_missing_functions")
        || !matches!(verdict, Some("stale_copy" | "probable_stale_copy"))
    {
        return Vec::new();
    }
    let mut findings = Vec::new();
    for record in records.into_values() {
        if record.ownership != Some("effective") {
            continue;
        }
        let target_related = matches!(
            record.relation,
            Some("target_class" | "named_by_target_class")
        );
        for value in record.mods.into_values() {
            let name = compatibility_mod_name(value).unwrap_or(value);
            let finding = VerifiedStaleCopy {
                name: name.to_owned(),
                package: record.package.unwrap_or_default().to_owned(),
                missing_function: function.unwrap_or_default().to_owned(),
                target_related,
                probable: verdict == Some("probable_stale_copy"),
            };
            if !findings.contains(&finding) {
                findings.push(finding);
            }
        }
    }
    findings.sort_by_key(|finding| !finding.target_related);
    findings
}

// Parse all recognized report sections, not only the first attribution block.
// Never trust arbitrary stack text or an explicitly stale/invalid context.
fn parse_mod_attribution(body: &str) -> ModAttribution {
    use std::collections::BTreeMap;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Other,
        Attribution,
        Blueprint,
        PakCompatibility,
    }

    let mut section = Section::Other;
    let mut status = None;
    let mut snapshot_matches = false;
    let mut manifest_ownership = None;
    let mut ranked = BTreeMap::new();
    let mut blueprint = BTreeMap::new();
    let mut stale = BTreeMap::new();
    let mut relations = BTreeMap::new();
    let mut explicit_stale_ownership = BTreeMap::new();
    let mut children = BTreeMap::new();
    let mut parents = BTreeMap::new();
    let mut stale_verdict = false;
    let mut parent_verdict = None;
    let mut compatibility_started = false;
    let mut compatibility_verdict = false;
    for line in body.lines().map(str::trim) {
        if line == PAK_COMPAT_MARKER {
            compatibility_started = true;
        }
        if line.starts_with("---") {
            section = match line {
                ATTRIBUTION_MARKER => Section::Attribution,
                BLUEPRINT_MARKER => Section::Blueprint,
                PAK_COMPAT_MARKER => Section::PakCompatibility,
                _ => Section::Other,
            };
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if value.is_empty() {
            continue;
        }
        match section {
            Section::Attribution => match key {
                "status" => status = Some(value),
                "ownership.status" => manifest_ownership = Some(value),
                "result.snapshot_crash_match" => {
                    snapshot_matches = value == "installed_pak_size_and_mtime_match";
                }
                _ => {
                    if let Some(index) = indexed_key(key, "rank[", "].mod") {
                        ranked.insert(index, value);
                    }
                }
            },
            Section::Blueprint => {
                if let Some(index) = indexed_key(key, "mod_evidence[", "].name") {
                    blueprint.insert(index, value);
                }
            }
            Section::PakCompatibility => {
                if key == "verdict" {
                    compatibility_verdict = true;
                    match value {
                        "stale_copy" | "probable_stale_copy" => stale_verdict = true,
                        "parent_package_not_installed" => parent_verdict = Some(false),
                        "parent_package_present" => parent_verdict = Some(true),
                        _ => {}
                    }
                } else if let Some(index) = indexed_key(key, "stale_copy[", "].ownership") {
                    explicit_stale_ownership.insert(index, value);
                } else if let Some(index) = indexed_key(key, "stale_copy[", "].relation") {
                    relations.insert(index, value);
                } else if let Some((package, mod_index)) = key.split_once(".mod[")
                    && let Some(index) = indexed_key(mod_index, "", "]")
                    && let Some(name) = compatibility_mod_name(value)
                {
                    if let Some(package_index) = indexed_key(package, "stale_copy[", "]") {
                        stale.insert((package_index, index), name);
                    } else if let Some(package_index) = indexed_key(package, "child[", "]") {
                        children.insert((package_index, index), name);
                    } else if let Some(package_index) = indexed_key(package, "parent[", "]") {
                        parents.insert((package_index, index), name);
                    }
                }
            }
            Section::Other => {}
        }
    }

    // In the no-assets case, the reporter has already validated the context but
    // does not emit the snapshot match field. The independent PAK analysis can
    // still provide mod names. All other failure statuses remain unavailable.
    let no_assets = status == Some("no_recognized_assets_or_missing_functions");
    if status.is_some() && !no_assets {
        return ModAttribution::Unavailable;
    }
    if !snapshot_matches && !no_assets {
        return ModAttribution::Pending;
    }

    let mut names = Vec::new();
    let mut add = |name: &str| {
        if !names.iter().any(|existing| existing == name) {
            names.push(name.to_owned());
        }
    };
    // Prefer verified compatibility evidence tied to the failing class.
    let verified = parse_verified_stale_copies(body);
    for finding in verified.iter().filter(|finding| finding.target_related) {
        add(&finding.name);
    }
    // Legacy records have no explicit ownership field.
    stale.retain(|(package, _), _| {
        manifest_ownership.is_none() && !explicit_stale_ownership.contains_key(package)
    });
    // Prefer compatibility evidence tied to the failing class over broad overlap.
    if stale_verdict {
        for (&(package, _), &name) in &stale {
            if matches!(
                relations.get(&package).copied(),
                Some("target_class" | "named_by_target_class")
            ) {
                add(name);
            }
        }
    }
    if parent_verdict.is_some() {
        for &name in children.values() {
            add(name);
        }
    }
    if snapshot_matches {
        for name in ranked.into_values().chain(blueprint.into_values()) {
            add(name);
        }
    }
    for finding in verified.iter().filter(|finding| !finding.target_related) {
        add(&finding.name);
    }
    if stale_verdict {
        for name in stale.into_values() {
            add(name);
        }
    }
    // A present parent is a possible version mismatch, not proof it caused the crash.
    if parent_verdict == Some(true) {
        for name in parents.into_values() {
            add(name);
        }
    }
    if names.is_empty() {
        if compatibility_started && !compatibility_verdict {
            ModAttribution::Pending
        } else {
            // Legacy reporters do not provide a global completion marker.
            // The UI presents this as provisional, not a final diagnosis.
            ModAttribution::NoMatch
        }
    } else {
        ModAttribution::Candidates(names)
    }
}

fn is_crash_report(text: &str) -> bool {
    if !text.starts_with("=== BPCrashHandler report ===") {
        return false;
    }
    let Some(reason) = text
        .lines()
        .take(8)
        .find_map(|line| line.trim().strip_prefix("reason  :"))
    else {
        return false;
    };
    // Ignore the two load-time self-tests generated on every successful game start.
    let reason = reason.trim().to_ascii_lowercase();
    !reason.contains("self test")
        && !reason.contains("self-test")
        && (reason.contains("exception") || reason.contains("fatal") || reason.contains("crash"))
}

fn format_report_timestamp(name: &str) -> Option<String> {
    let date = name.get(8..16)?;
    let time = name.get(17..23)?;
    if !date.bytes().chain(time.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    if name.as_bytes().get(16) != Some(&b'_') {
        return None;
    }
    Some(format!(
        "{}-{}-{} {}:{}:{}",
        &date[..4],
        &date[4..6],
        &date[6..8],
        &time[..2],
        &time[2..4],
        &time[4..6]
    ))
}

// Crash report details use the Diagnostics tones and overview row shades, so
// the Crash Reporter reads like the rest of Mintfixed. Tones are deliberately
// muted and never encode proof of causation.
use crate::gui::widget_style;
use crate::gui::widget_style::RowTone;

#[derive(Clone, Copy)]
enum CrashRowIcon {
    Incompatible,
    Culprit,
    Compatibility,
    Static,
    Bitfix,
}

impl CrashRowIcon {
    // Same 1.2 pt stroke and ~12 pt footprint as the Diagnostics overview icons.
    fn paint(self, painter: &egui::Painter, center: egui::Pos2, color: egui::Color32) {
        let stroke = egui::Stroke::new(1.2_f32, color);
        let p = |x: f32, y: f32| center + egui::vec2(x, y);
        let line = |a: (f32, f32), b: (f32, f32)| {
            painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
        };
        let path = |points: &[(f32, f32)]| {
            painter.add(egui::Shape::line(
                points.iter().map(|&(x, y)| p(x, y)).collect(),
                stroke,
            ));
        };
        match self {
            Self::Incompatible => {
                painter.circle_stroke(center, 5.5, stroke);
                line((-2.5, -2.5), (2.5, 2.5));
                line((-2.5, 2.5), (2.5, -2.5));
            }
            Self::Culprit => {
                painter.circle_stroke(p(-1., -1.), 4.0, stroke);
                line((2., 2.), (5.5, 5.5));
            }
            Self::Compatibility => {
                path(&[
                    (-5.5, -5.5),
                    (1.5, -5.5),
                    (1.5, 1.5),
                    (-5.5, 1.5),
                    (-5.5, -5.5),
                ]);
                path(&[
                    (-1.5, 1.5),
                    (-1.5, 5.5),
                    (5.5, 5.5),
                    (5.5, -1.5),
                    (1.5, -1.5),
                ]);
            }
            Self::Static => {
                line((-4., -3.), (4., -3.));
                line((-4., -3.), (0., 4.));
                line((4., -3.), (0., 4.));
                for (x, y) in [(-4., -3.), (4., -3.), (0., 4.)] {
                    painter.circle_filled(p(x, y), 1.8, color);
                }
            }
            Self::Bitfix => path(&[
                (-5., 5.),
                (-6., 3.),
                (-1., -2.),
                (-1., -5.),
                (2., -6.),
                (1., -3.),
                (3., -1.),
                (6., -2.),
                (5., 1.),
                (2., 2.),
                (-3., 6.),
                (-5., 5.),
            ]),
        }
    }
}

/// What the tab and the popup show, derived the same way for both.
struct Findings<'a> {
    /// Verified incompatible mods tied to the crashed Blueprint.
    direct: Vec<&'a VerifiedStaleCopy>,
    /// Ranked culprit candidates not already listed as incompatible.
    candidates: Vec<&'a String>,
    /// Reporter compatibility verdicts, minus those repeated by `direct`.
    compatibility: Vec<&'a str>,
    bitfix: BitfixFinding<'a>,
}

enum BitfixFinding<'a> {
    NotReported,
    NoPatch,
    Patch(&'a [String]),
}

impl<'a> Findings<'a> {
    fn of(crash: &'a RecentCrash) -> Self {
        let direct: Vec<_> = crash
            .info
            .stale_copies
            .iter()
            .filter(|finding| finding.target_related)
            .collect();
        let candidates = match &crash.attribution {
            ModAttribution::Candidates(names) => names
                .iter()
                .filter(|name| !direct.iter().any(|finding| &finding.name == *name))
                .collect(),
            _ => Vec::new(),
        };
        let compatibility = crash
            .info
            .compatibility
            .iter()
            .map(String::as_str)
            .filter(|finding| {
                direct.is_empty()
                    || !matches!(
                        *finding,
                        "Outdated Blueprint replacement detected."
                            | "Potential outdated Blueprint replacement."
                    )
            })
            .collect();
        let bitfix = match crash.bitfix.as_slice() {
            [] => BitfixFinding::NotReported,
            [only]
                if only
                    .trim()
                    .trim_end_matches('.')
                    .eq_ignore_ascii_case("no bitfix patch is at or near this crash") =>
            {
                BitfixFinding::NoPatch
            }
            lines => BitfixFinding::Patch(lines),
        };
        Self {
            direct,
            candidates,
            compatibility,
            bitfix,
        }
    }
}

/// Alphabetical, ignoring case, for scanning; reports keep their own order.
fn sorted_names(mut names: Vec<&String>) -> Vec<&String> {
    names.sort_by_cached_key(|name| name.to_lowercase());
    names.dedup();
    names
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

// Fill for one finding row: the Diagnostics overview shades, alternating.
fn finding_fill(ui: &egui::Ui, stripe: usize, tone: RowTone) -> egui::Color32 {
    let base = widget_style::blend(
        ui.visuals().panel_fill,
        ui.visuals().text_color(),
        if stripe.is_multiple_of(2) { 10 } else { 13 },
    );
    if tone == RowTone::Neutral {
        base
    } else {
        widget_style::blend(base, finding_accent(ui.visuals(), tone), 5)
    }
}

/// Thin severity bar on a finding's left edge, as on the popup header. Neutral
/// findings get none, so colour only appears where there is something to see.
fn paint_tone_bar(ui: &egui::Ui, rect: egui::Rect, tone: RowTone) {
    if tone == RowTone::Neutral {
        return;
    }
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            rect.left_top(),
            egui::pos2(rect.left() + 3.0, rect.bottom()),
        ),
        egui::CornerRadius {
            nw: 4,
            sw: 4,
            ne: 0,
            se: 0,
        },
        finding_accent(ui.visuals(), tone),
    );
}

/// The row colour, softened toward the neutral text so the theme's saturated
/// error red does not glare. Used only for a row's bar, icon and fill tint.
fn finding_accent(visuals: &egui::Visuals, tone: RowTone) -> egui::Color32 {
    widget_style::blend(
        tone.color(visuals),
        widget_style::section_heading_color(visuals),
        25,
    )
}

fn finding_frame(ui: &egui::Ui, stripe: usize, tone: RowTone) -> egui::Frame {
    egui::Frame::new()
        .fill(finding_fill(ui, stripe, tone))
        .corner_radius(4_u8)
        .inner_margin(egui::Margin::symmetric(8, 2))
}

// Row height matching a Diagnostics section header inside the frame margin.
fn finding_line_height(ui: &egui::Ui) -> f32 {
    ui.spacing().interact_size.y.max(25.0) - 4.0
}

fn finding_icon(ui: &mut egui::Ui, icon: CrashRowIcon, tone: RowTone) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    icon.paint(
        ui.painter(),
        rect.center(),
        finding_accent(ui.visuals(), tone),
    );
}

/// Mod names in the normal UI font (same size as in the title lines), comma
/// separated, wrapping between names.
fn name_list(ui: &mut egui::Ui, names: &[&String]) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let name_color = widget_style::heading_color(ui.visuals());
    let separator = widget_style::secondary_text_color(ui.visuals());
    let mut job = egui::text::LayoutJob::default();
    for (index, name) in names.iter().enumerate() {
        for (part, color) in [
            (if index > 0 { ", " } else { "" }, separator),
            (name.as_str(), name_color),
        ] {
            job.append(
                part,
                0.0,
                egui::TextFormat {
                    font_id: font.clone(),
                    color,
                    ..Default::default()
                },
            );
        }
    }
    ui.add(egui::Label::new(job).wrap());
}

/// Detail value in the normal UI font, so every line of a finding uses one
/// font and size. Long package paths may break anywhere so they wrap inside
/// their column instead of pushing their label onto a line of its own.
fn detail_text(ui: &mut egui::Ui, text: &str) {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: egui::TextStyle::Body.resolve(ui.style()),
            color: widget_style::body_text_color(ui.visuals()),
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: ui.available_width(),
        break_anywhere: true,
        ..Default::default()
    };
    let galley = ui.fonts(|fonts| fonts.layout_job(job));
    ui.add(egui::Label::new(galley));
}

/// One-line explanation shown when hovering a finding's title.
fn finding_help(title: &str) -> Option<&'static str> {
    Some(match title {
        "Incompatible mod" | "Potential incompatible mod" => {
            "Outdated Blueprint copy that no longer matches the game"
        }
        "Possible culprit mod" | "Possible culprit mods" => {
            "Mods most involved near the crash, not a confirmed cause"
        }
        "Compatibility issue" | "Compatibility issues" => {
            "Mismatches between installed mods and game files"
        }
        "Static Blueprint evidence" => "Mods connected to the crashed code, not the cause",
        "Bitfix" | "Bitfix patch evidence" => "Whether a Bitfix patch was active near the crash",
        _ => return None,
    })
}

/// One-line explanation shown when hovering a detail label.
fn detail_help(label: &str) -> Option<&'static str> {
    Some(match label {
        "Package" => "Game package this mod replaces",
        "Missing function" => "Function the mod's copy is missing",
        "Definitions" => "Mods defining the crashed Blueprint",
        "Writes" => "Mods changing values on the crashed Blueprint",
        "Imports" => "Mods using the crashed Blueprint",
        "Other owners" => "Other mods owning related packages",
        _ => return None,
    })
}

const DETAIL_LABEL_WIDTH: f32 = 116.0;

/// One line of the label/value grid under a stacked finding.
fn detail_value(ui: &mut egui::Ui, label: &str, value: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(DETAIL_LABEL_WIDTH, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(DETAIL_LABEL_WIDTH);
                let response = ui.label(
                    egui::RichText::new(label)
                        .color(widget_style::secondary_text_color(ui.visuals())),
                );
                if let Some(help) = detail_help(label) {
                    response.on_hover_text(help);
                }
            },
        );
        ui.vertical(value);
    });
}

// Short finding: icon and title on the left, one piece of content on the right.
fn compact_finding(
    ui: &mut egui::Ui,
    stripe: &mut usize,
    icon: CrashRowIcon,
    tone: RowTone,
    title: &str,
    text: &str,
) {
    let response = finding_frame(ui, *stripe, tone).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let height = finding_line_height(ui);
        let title_width = (ui.available_width() * 0.34).clamp(150.0, 230.0);
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_height(height);
                ui.allocate_ui_with_layout(
                    egui::vec2(title_width, height),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(title_width);
                        finding_icon(ui, icon, tone);
                        let response = ui.add(
                            egui::Label::new(
                                egui::RichText::new(title)
                                    .color(widget_style::section_heading_color(ui.visuals())),
                            )
                            .truncate(),
                        );
                        if let Some(help) = finding_help(title) {
                            response.on_hover_text(help);
                        }
                    },
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(text)
                            .color(widget_style::secondary_text_color(ui.visuals())),
                    )
                    .truncate(),
                );
            },
        );
    });
    paint_tone_bar(ui, response.response.rect, tone);
    *stripe += 1;
}

// Finding with details: a full-width title line (title · subject, optional
// action button on the right), then any details indented under the title text.
#[allow(clippy::too_many_arguments)]
fn stacked_finding(
    ui: &mut egui::Ui,
    stripe: &mut usize,
    icon: CrashRowIcon,
    tone: RowTone,
    title: &str,
    subject: Option<&str>,
    action: Option<(&str, &str)>,
    body: Option<impl FnOnce(&mut egui::Ui)>,
) -> bool {
    let mut clicked = false;
    let response = finding_frame(ui, *stripe, tone)
        .inner_margin(egui::Margin {
            left: 8,
            right: 8,
            top: 2,
            // A title-only finding is as compact as a one-line finding.
            bottom: if body.is_some() { 7 } else { 2 },
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let height = finding_line_height(ui);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_height(height);
                    finding_icon(ui, icon, tone);
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        title,
                        0.0,
                        egui::TextFormat {
                            font_id: font.clone(),
                            color: widget_style::section_heading_color(ui.visuals()),
                            ..Default::default()
                        },
                    );
                    if let Some(subject) = subject {
                        for (part, color) in [
                            ("  ·  ", widget_style::secondary_text_color(ui.visuals())),
                            (subject, widget_style::heading_color(ui.visuals())),
                        ] {
                            job.append(
                                part,
                                0.0,
                                egui::TextFormat {
                                    font_id: font.clone(),
                                    color,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some((label, tooltip)) = action {
                            // Keep the button inside the header row height.
                            widget_style::diagnostic_row_spacing(ui);
                            clicked = ui
                                .add(crate::gui::mint_text_button(label))
                                .on_hover_text(tooltip)
                                .clicked();
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let response = ui.add(egui::Label::new(job).truncate());
                            if let Some(help) = finding_help(title) {
                                response.on_hover_text(help);
                            }
                        });
                    });
                },
            );
            // Indent under the title text: icon (16) plus item spacing.
            if let Some(body) = body {
                ui.horizontal_top(|ui| {
                    ui.add_space(16.0 + ui.spacing().item_spacing.x);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        body(ui);
                    });
                });
            }
        });
    paint_tone_bar(ui, response.response.rect, tone);
    *stripe += 1;
    clicked
}

const DISABLE_MOD: (&str, &str) = ("Disable mod", "Disables the mod, press Apply changes after");

/// One culprit candidate: the mod name, with its own Disable button on the right.
fn candidate_line(ui: &mut egui::Ui, name: &str) -> bool {
    let height = widget_style::diagnostic_row_height(ui);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widget_style::diagnostic_row_spacing(ui);
                let clicked = ui
                    .add(crate::gui::mint_text_button(DISABLE_MOD.0))
                    .on_hover_text(DISABLE_MOD.1)
                    .clicked();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(name)
                                .color(widget_style::heading_color(ui.visuals())),
                        )
                        .truncate(),
                    );
                });
                clicked
            })
            .inner
        },
    )
    .inner
}

impl RecentCrash {
    /// BP-Crash-Reporter version recorded in the report, if any.
    pub(in crate::gui) fn reporter_version(&self) -> Option<&str> {
        self.info.version.as_deref()
    }
}

// Crash Reporter tab: the full error, then every finding as its own row. Short
// findings stay one line; findings with details stack a label/value grid.
// Tones only colour the icons and never claim causation.
/// Returns the mod name when its "Disable mod" button was clicked.
pub(in crate::gui) fn history_details(ui: &mut egui::Ui, crash: &RecentCrash) -> Option<String> {
    let mut disable = None;
    let Findings {
        direct,
        candidates: other_candidates,
        compatibility,
        bitfix,
    } = Findings::of(crash);
    let evidence = &crash.info.static_evidence;
    ui.scope(|ui| {
        // The error block and every finding share the same 3 pt gap.
        ui.spacing_mut().item_spacing.y = 3.0;
        if let Some(detail) = &crash.info.detail {
            notice_error(ui, detail, crash.info.assertion, usize::MAX);
        }
        let mut stripe = 0;
        for finding in &direct {
            let (title, tone, verdict) = if finding.probable {
                (
                    "Potential incompatible mod",
                    RowTone::Warning,
                    "Potential outdated Blueprint replacement.",
                )
            } else {
                (
                    "Incompatible mod",
                    RowTone::Error,
                    "Outdated Blueprint replacement.",
                )
            };
            if stacked_finding(
                ui,
                &mut stripe,
                CrashRowIcon::Incompatible,
                tone,
                title,
                Some(&finding.name),
                Some(DISABLE_MOD),
                Some(|ui: &mut egui::Ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "{verdict} Update or remove it and reinstall."
                            ))
                            .color(widget_style::body_text_color(ui.visuals())),
                        )
                        .wrap(),
                    );
                    if !finding.package.is_empty() {
                        detail_value(ui, "Package", |ui| detail_text(ui, &finding.package));
                    }
                    if !finding.missing_function.is_empty() {
                        detail_value(ui, "Missing function", |ui| {
                            detail_text(ui, &finding.missing_function)
                        });
                    }
                }),
            ) {
                disable = Some(finding.name.clone());
            }
        }
        if let [only] = other_candidates.as_slice() {
            // One candidate: the same title-line button as an incompatible mod.
            if stacked_finding(
                ui,
                &mut stripe,
                CrashRowIcon::Culprit,
                RowTone::Warning,
                "Possible culprit mod",
                Some(only),
                Some(DISABLE_MOD),
                None::<fn(&mut egui::Ui)>,
            ) {
                disable = Some((*only).clone());
            }
        } else if !other_candidates.is_empty() {
            // Several candidates: one line and one button per mod, so a click
            // never disables the whole list.
            let mut clicked = None;
            stacked_finding(
                ui,
                &mut stripe,
                CrashRowIcon::Culprit,
                RowTone::Warning,
                "Possible culprit mods",
                None,
                None,
                Some(|ui: &mut egui::Ui| {
                    for name in &other_candidates {
                        if candidate_line(ui, name) {
                            clicked = Some((*name).clone());
                        }
                    }
                }),
            );
            if clicked.is_some() {
                disable = clicked;
            }
        } else if direct.is_empty() {
            let (text, tone) = match &crash.attribution {
                ModAttribution::Pending => {
                    ("Attribution runs after the game exits.", RowTone::Info)
                }
                ModAttribution::Unavailable => (
                    "Mod attribution unavailable for this report.",
                    RowTone::Info,
                ),
                ModAttribution::Candidates(_) | ModAttribution::NoMatch => {
                    // Blue "context", not green: no culprit is not an all-clear.
                    ("No matching mod reported so far.", RowTone::Info)
                }
            };
            compact_finding(
                ui,
                &mut stripe,
                CrashRowIcon::Culprit,
                tone,
                "Possible culprit mods",
                text,
            );
        }
        if let [only] = compatibility.as_slice() {
            compact_finding(
                ui,
                &mut stripe,
                CrashRowIcon::Compatibility,
                RowTone::Warning,
                "Compatibility issue",
                only,
            );
        } else if !compatibility.is_empty() {
            stacked_finding(
                ui,
                &mut stripe,
                CrashRowIcon::Compatibility,
                RowTone::Warning,
                "Compatibility issues",
                None,
                None,
                Some(|ui: &mut egui::Ui| {
                    for finding in &compatibility {
                        ui.add(egui::Label::new(*finding).wrap());
                    }
                }),
            );
        }
        if evidence.analysis_seen {
            let other: Vec<&String> = evidence
                .owners
                .iter()
                .filter(|name| {
                    !evidence.exports.contains(name)
                        && !evidence.writes.contains(name)
                        && !evidence.imports.contains(name)
                })
                .collect();
            let groups: [(&str, Vec<&String>); 4] = [
                (
                    "Definitions",
                    sorted_names(evidence.exports.iter().collect()),
                ),
                ("Writes", sorted_names(evidence.writes.iter().collect())),
                ("Imports", sorted_names(evidence.imports.iter().collect())),
                ("Other owners", sorted_names(other)),
            ];
            let any = groups.iter().any(|(_, names)| !names.is_empty());
            if !evidence.analysis_verified {
                compact_finding(
                    ui,
                    &mut stripe,
                    CrashRowIcon::Static,
                    RowTone::Neutral,
                    "Static Blueprint evidence",
                    "Ownership not verified for this installation.",
                );
            } else if !any {
                compact_finding(
                    ui,
                    &mut stripe,
                    CrashRowIcon::Static,
                    RowTone::Neutral,
                    "Static Blueprint evidence",
                    "No verified static mod relationships reported.",
                );
            } else {
                stacked_finding(
                    ui,
                    &mut stripe,
                    CrashRowIcon::Static,
                    RowTone::Info,
                    "Static Blueprint evidence",
                    None,
                    None,
                    Some(|ui: &mut egui::Ui| {
                        for (label, names) in &groups {
                            if !names.is_empty() {
                                detail_value(ui, label, |ui| name_list(ui, names));
                            }
                        }
                    }),
                );
            }
        }
        if matches!(bitfix, BitfixFinding::NoPatch) {
            compact_finding(
                ui,
                &mut stripe,
                CrashRowIcon::Bitfix,
                RowTone::Healthy,
                "Bitfix",
                "No patch near this crash.",
            );
        } else if let BitfixFinding::Patch(lines) = bitfix {
            stacked_finding(
                ui,
                &mut stripe,
                CrashRowIcon::Bitfix,
                RowTone::Warning,
                "Bitfix patch evidence",
                None,
                None,
                Some(|ui: &mut egui::Ui| {
                    for line in lines {
                        ui.add(egui::Label::new(line.as_str()).wrap());
                    }
                }),
            );
        }
    });
    disable
}

// Read only a report selected from the existing validated crash history.
// List summaries share the details parser; static relationships are never culprits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::gui) struct HistorySummary {
    label: String,
    mod_names: Vec<String>,
    tone: HistorySummaryTone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistorySummaryTone {
    Error,
    Suspected,
    Neutral,
}

impl HistorySummary {
    pub(in crate::gui) fn label(&self) -> &str {
        &self.label
    }

    pub(in crate::gui) fn matches(&self, query: &str) -> bool {
        self.label.to_lowercase().contains(query)
            || self
                .mod_names
                .iter()
                .any(|name| name.to_lowercase().contains(query))
    }

    pub(in crate::gui) fn color(&self, visuals: &egui::Visuals) -> egui::Color32 {
        match self.tone {
            HistorySummaryTone::Error => RowTone::Error.color(visuals),
            HistorySummaryTone::Suspected => RowTone::Warning.color(visuals),
            HistorySummaryTone::Neutral => crate::gui::widget_style::body_text_color(visuals),
        }
    }
}

// Only recognize assertions in the same sections as parse_crash_detail.
fn history_has_assertion(body: &str) -> bool {
    if !body.starts_with("=== BPCrashHandler report ===") {
        return false;
    }
    let mut relevant = true;
    for line in body.lines().skip(1).map(str::trim) {
        if line.starts_with("---") {
            relevant = line == "--- native context ---";
        } else if relevant
            && line
                .split_once(':')
                .is_some_and(|(key, value)| key.trim() == "assert" && !value.trim().is_empty())
        {
            return true;
        }
    }
    false
}

fn history_summary_from_info(
    info: &ReportInfo,
    attribution: &ModAttribution,
    reason: &str,
) -> HistorySummary {
    let mut mod_names = match attribution {
        ModAttribution::Candidates(names) => names.clone(),
        _ => Vec::new(),
    };
    mod_names.extend(info.stale_copies.iter().map(|finding| finding.name.clone()));
    mod_names.sort_unstable();
    mod_names.dedup();

    // Prioritize a verified target-related replacement over broad ranked candidates.
    let confirmed = info
        .stale_copies
        .iter()
        .find(|finding| finding.target_related && !finding.probable);
    let probable = info
        .stale_copies
        .iter()
        .find(|finding| finding.target_related && finding.probable);
    let (label, tone) = if let Some(finding) = confirmed {
        (
            format!("Incompatible: {}", finding.name),
            HistorySummaryTone::Error,
        )
    } else if let Some(finding) = probable {
        (
            format!("Potential incompatibility: {}", finding.name),
            HistorySummaryTone::Suspected,
        )
    } else if let ModAttribution::Candidates(names) = attribution
        && let Some(name) = names.first()
    {
        let suffix = if names.len() > 1 {
            format!(" (+{})", names.len() - 1)
        } else {
            String::new()
        };
        (
            format!("Suspected: {name}{suffix}"),
            HistorySummaryTone::Suspected,
        )
    } else {
        let detail = info
            .detail
            .as_deref()
            .unwrap_or(reason)
            .to_ascii_lowercase();
        let reason = reason.to_ascii_lowercase();
        // Negative/no-match compatibility verdicts must not become incompatibility claims.
        let incompatible = info.compatibility.iter().any(|finding| {
            matches!(
                finding.as_str(),
                "Outdated Blueprint replacement detected."
                    | "Required parent package not found by the reporter."
            )
        });
        let possible_incompatibility = info.compatibility.iter().any(|finding| {
            matches!(
                finding.as_str(),
                "Potential outdated Blueprint replacement."
                    | "Parent package present; possible dependency version mismatch."
            )
        });
        if incompatible
            || (info.assertion
                && (detail.contains("failed to find function")
                    || detail.contains("could not find function")))
        {
            (
                "Blueprint incompatibility".to_owned(),
                HistorySummaryTone::Error,
            )
        } else if possible_incompatibility {
            (
                "Possible Blueprint incompatibility".to_owned(),
                HistorySummaryTone::Suspected,
            )
        } else if info.assertion
            || detail.contains("assertion failed")
            || detail.contains("assertion failure")
        {
            ("Assertion failure".to_owned(), HistorySummaryTone::Error)
        } else if detail.contains("access_violation")
            || detail.contains("access violation")
            || detail.contains("0xc0000005")
        {
            ("Access violation".to_owned(), HistorySummaryTone::Error)
        } else if detail.contains("stack_overflow")
            || detail.contains("stack overflow")
            || detail.contains("0xc00000fd")
        {
            ("Stack overflow".to_owned(), HistorySummaryTone::Error)
        } else if detail.contains("illegal_instruction")
            || detail.contains("illegal instruction")
            || detail.contains("0xc000001d")
        {
            ("Illegal instruction".to_owned(), HistorySummaryTone::Error)
        } else if detail.contains("divide_by_zero")
            || detail.contains("divide by zero")
            || detail.contains("0xc0000094")
            || detail.contains("0xc000008e")
        {
            ("Division by zero".to_owned(), HistorySummaryTone::Error)
        } else if detail.contains("fatal") || reason.contains("fatal") {
            ("Fatal error".to_owned(), HistorySummaryTone::Error)
        } else {
            ("Unknown exception".to_owned(), HistorySummaryTone::Neutral)
        }
    };
    HistorySummary {
        label,
        mod_names,
        tone,
    }
}

// Invoked only by the existing history scan worker, not by a rendering frame.
pub(in crate::gui) fn read_history_summary(path: &Path, reason: &str) -> HistorySummary {
    let (attribution, _, info) = read_attributions(path);
    history_summary_from_info(&info, &attribution, reason)
}

pub(in crate::gui) fn read_history_report(path: PathBuf, timestamp: String) -> RecentCrash {
    let (attribution, bitfix, info) = read_attributions(&path);
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    RecentCrash {
        path,
        seen_file: PathBuf::new(),
        name,
        timestamp,
        attribution,
        bitfix,
        info,
        open_error: None,
    }
}

// One finding per line in the crash popup, coloured like the tab's rows. Details
// stay in a one-line hover and in the Crash Reporter tab.
fn notice_line(
    ui: &mut egui::Ui,
    stripe: &mut usize,
    icon: CrashRowIcon,
    tone: RowTone,
    text: &str,
    hover: Option<&str>,
) {
    // Same colouring as the Crash Reporter tab: softened tone on the bar, icon
    // and a faint row tint; neutral rows stay plain.
    let response = finding_frame(ui, *stripe, tone)
        .inner_margin(egui::Margin::symmetric(8, 0))
        .show(ui, |ui| {
            // Fixed row height: a centred layout would claim the whole
            // remaining height of the popup.
            let height = widget_style::diagnostic_row_height(ui) + 2.0;
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), height));
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                    icon.paint(
                        ui.painter(),
                        rect.center(),
                        finding_accent(ui.visuals(), tone),
                    );
                    let response = ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .color(widget_style::body_text_color(ui.visuals())),
                        )
                        .truncate(),
                    );
                    if let Some(hover) = hover {
                        response.on_hover_text(hover);
                    }
                },
            );
        });
    paint_tone_bar(ui, response.response.rect, tone);
    *stripe += 1;
}

fn joined_names(names: &[&String], max: usize) -> String {
    let mut text = names
        .iter()
        .take(max)
        .map(|name| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > max {
        text.push_str(&format!(" (+{})", names.len() - max));
    }
    text
}

fn notice_summary(ui: &mut egui::Ui, crash: &RecentCrash) {
    // Severity reads from a thin accent bar; the headline itself stays in the
    // calm heading colour used by the other pages.
    let summary = history_summary_from_info(&crash.info, &crash.attribution, "");
    let accent = widget_style::blend(
        summary.color(ui.visuals()),
        widget_style::section_heading_color(ui.visuals()),
        25,
    );
    let context = [
        Some(crash.timestamp.clone()),
        crash
            .info
            .version
            .as_ref()
            .map(|version| format!("BP-Crash-Reporter {version}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let header = ui.horizontal(|ui| {
        ui.add_space(9.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(
                egui::RichText::new(summary.label())
                    .size(15.0)
                    .color(widget_style::heading_color(ui.visuals())),
            );
            ui.label(
                egui::RichText::new(context)
                    .color(widget_style::secondary_text_color(ui.visuals())),
            );
        });
    });
    let rect = header.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())),
        1.5,
        accent,
    );
    // Header, error and findings are separated by one uniform 3 pt gap.
    ui.spacing_mut().item_spacing.y = 3.0;
    if let Some(detail) = &crash.info.detail {
        notice_error(ui, detail, crash.info.assertion, 2);
    }
    notice_findings(ui, crash);
}

/// Popup hover, always one line: what the line hides (names behind "(+N)",
/// issue texts), otherwise the same explanation as the tab's title hover.
fn notice_help(title: &str, details: Option<String>) -> String {
    match details {
        Some(details) if !details.is_empty() => details,
        _ => finding_help(title).unwrap_or_default().to_owned(),
    }
}

/// Names hidden behind "(+N)" in a shortened list.
fn hidden_names(names: &[&String], shown: usize) -> Option<String> {
    (names.len() > shown).then(|| {
        let hidden = names[shown..]
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        format!("Also: {hidden}")
    })
}

fn notice_findings(ui: &mut egui::Ui, crash: &RecentCrash) {
    // Separate rows with the tab's 3 pt gap, so each colour bar stands alone.
    ui.spacing_mut().item_spacing.y = 3.0;
    let mut stripe = 0;
    let Findings {
        direct,
        candidates: others,
        compatibility,
        bitfix,
    } = Findings::of(crash);
    for finding in &direct {
        let (prefix, tone) = if finding.probable {
            ("Potential incompatible mod", RowTone::Warning)
        } else {
            ("Incompatible mod", RowTone::Error)
        };
        notice_line(
            ui,
            &mut stripe,
            CrashRowIcon::Incompatible,
            tone,
            &format!("{prefix}: {}", finding.name),
            finding_help(prefix),
        );
    }
    if !others.is_empty() {
        notice_line(
            ui,
            &mut stripe,
            CrashRowIcon::Culprit,
            RowTone::Warning,
            &format!("Suspected: {}", joined_names(&others, 2)),
            Some(&notice_help(
                "Possible culprit mods",
                hidden_names(&others, 2),
            )),
        );
    } else if direct.is_empty() {
        let (text, tone) = match &crash.attribution {
            ModAttribution::Pending => ("Mod attribution runs after the game exits", RowTone::Info),
            ModAttribution::Unavailable => ("Mod attribution unavailable", RowTone::Info),
            ModAttribution::Candidates(_) | ModAttribution::NoMatch => {
                ("No culprit mod identified", RowTone::Info)
            }
        };
        notice_line(
            ui,
            &mut stripe,
            CrashRowIcon::Culprit,
            tone,
            text,
            finding_help("Possible culprit mods"),
        );
    }
    if !compatibility.is_empty() {
        notice_line(
            ui,
            &mut stripe,
            CrashRowIcon::Compatibility,
            RowTone::Warning,
            &plural(
                compatibility.len(),
                "compatibility issue",
                "compatibility issues",
            ),
            Some(&notice_help(
                "Compatibility issues",
                Some(compatibility.join(" ")),
            )),
        );
    }
    let evidence = &crash.info.static_evidence;
    if evidence.analysis_seen && evidence.analysis_verified {
        let packages: Vec<&String> = evidence
            .exports
            .iter()
            .chain(&evidence.writes)
            .chain(&evidence.imports)
            .chain(&evidence.owners)
            .collect();
        let packages = sorted_names(packages);
        if !packages.is_empty() {
            notice_line(
                ui,
                &mut stripe,
                CrashRowIcon::Static,
                RowTone::Info,
                &format!("Related: {}", joined_names(&packages, 2)),
                Some(&notice_help(
                    "Static Blueprint evidence",
                    hidden_names(&packages, 2),
                )),
            );
        }
    }
    if let BitfixFinding::Patch(lines) = bitfix {
        notice_line(
            ui,
            &mut stripe,
            CrashRowIcon::Bitfix,
            RowTone::Warning,
            "Bitfix patch near crash",
            Some(&notice_help("Bitfix", Some(lines.join(" ")))),
        );
    }
}

/// Split an engine error into its readable sentence and a short technical
/// line: `LowLevelFatalError [File:Unknown] [Line: 3159] Could not find …`
/// becomes ("Could not find …", "LowLevelFatalError · line 3159").
fn split_error(detail: &str, assertion: bool) -> (String, String) {
    let detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut rest = detail.as_str();
    let mut meta = Vec::new();
    let first = rest
        .split(' ')
        .next()
        .unwrap_or_default()
        .trim_end_matches(':');
    // An error type is `SomethingError`/`SomethingException` or an ALL_CAPS
    // code such as ACCESS_VIOLATION, never an ordinary first word.
    let identifier = (3..=48).contains(&first.len())
        && first.chars().any(|ch| ch.is_ascii_alphabetic())
        && first
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    let typed = first.ends_with("Error")
        || first.ends_with("Exception")
        || !first.chars().any(|ch| ch.is_ascii_lowercase());
    if identifier && typed && rest.len() > first.len() {
        meta.push(first.to_owned());
        rest = rest[first.len()..].trim_start_matches(':').trim_start();
    }
    // Leading [File:…] / [Line: …] tags; an unknown file is dropped.
    while let Some(tag) = rest.strip_prefix('[')
        && let Some((inside, after)) = tag.split_once(']')
    {
        if let Some(line) = inside.strip_prefix("Line:") {
            meta.push(format!("line {}", line.trim()));
        } else if let Some(file) = inside.strip_prefix("File:")
            && !file.trim().eq_ignore_ascii_case("unknown")
        {
            meta.push(file.trim().to_owned());
        }
        rest = after.trim_start();
    }
    if meta.is_empty() && assertion {
        meta.push("Assertion failed".to_owned());
    }
    let message = if rest.is_empty() {
        detail.clone()
    } else {
        rest.to_owned()
    };
    (message, meta.join(" · "))
}

// The error, shaped like the finding rows: softened red bar and tint, the
// readable sentence first and the technical bits in one grey line under it.
// The popup cuts the sentence to `max_rows`; the Crash Reporter tab shows all.
fn notice_error(ui: &mut egui::Ui, detail: &str, assertion: bool, max_rows: usize) {
    let (message, meta) = split_error(detail, assertion);
    let response = finding_frame(ui, 0, RowTone::Error)
        .inner_margin(egui::Margin::symmetric(8, 4))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let text_width = ui.available_width();
            ui.allocate_ui_with_layout(
                egui::vec2(text_width, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(text_width);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let mut job = egui::text::LayoutJob::single_section(
                        message.clone(),
                        egui::TextFormat {
                            font_id: egui::TextStyle::Body.resolve(ui.style()),
                            color: widget_style::heading_color(ui.visuals()),
                            ..Default::default()
                        },
                    );
                    job.wrap = egui::text::TextWrapping {
                        max_width: text_width,
                        max_rows,
                        break_anywhere: false,
                        overflow_character: Some('…'),
                    };
                    let response = ui.add(egui::Label::new(job));
                    if max_rows != usize::MAX {
                        response.on_hover_text(&message);
                    }
                    if !meta.is_empty() {
                        ui.label(
                            egui::RichText::new(&meta)
                                .color(widget_style::secondary_text_color(ui.visuals())),
                        );
                    }
                },
            );
        });
    paint_tone_bar(ui, response.response.rect, RowTone::Error);
}

pub(in crate::gui) fn show(
    ctx: &egui::Context,
    recent: &mut Option<RecentCrash>,
    can_navigate: bool,
) -> Option<PathBuf> {
    let crash = recent.as_mut()?;
    let mut open = true;
    let mut open_history = None;
    let mut dismissed = false;
    let viewport = ctx.screen_rect().size();
    let max_width = (viewport.x - 24.0).clamp(1.0, 780.0);
    let max_height = (viewport.y - 24.0).max(1.0);
    // Reserve room for the title, margins, filename and wrapped footer buttons.
    let compact = viewport.y < 400.0 || viewport.x < 480.0;
    let body_height = (max_height - 210.0).clamp(40.0, 680.0);
    egui::Window::new("Recent DRG crash")
        .id(egui::Id::new("mintfixed-recent-crash-compact-v2"))
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .collapsible(false)
        .constrain(true)
        .default_width(380.0_f32.min(max_width))
        .min_width(340.0_f32.min(max_width))
        .max_width(max_width)
        .max_height(max_height)
        .resizable([true, false])
        .vscroll(compact)
        .open(&mut open)
        .show(ctx, |ui| {
            {
                let spacing = ui.spacing_mut();
                spacing.item_spacing.x = 6.0;
                spacing.item_spacing.y = 4.0;
                spacing.interact_size.y = spacing.interact_size.y.max(20.0);
            }
            // A short notice: verdict, error and one line per finding. The full
            // analysis lives in the Crash Reporter tab.
            let body = |ui: &mut egui::Ui| notice_summary(ui, crash);
            if compact {
                body(ui);
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("mintfixed-crash-notice-details")
                    .max_height(body_height)
                    .auto_shrink([false, true])
                    .show(ui, body);
            }
            ui.add_space(6.0);
            // One footer row: report file actions left, decision right. Fixed
            // height so the right-to-left part never claims the window height.
            let row_height = ui.spacing().interact_size.y;
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), row_height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    if crate::gui::icon_buttons::compact_open_folder_button(ui)
                        .on_hover_text("Open report folder")
                        .clicked()
                        && let Some(dir) = crash.path.parent()
                        && let Err(e) = opener::open(dir)
                    {
                        crash.open_error = Some(format!("Could not open folder: {e}"));
                    }
                    if crate::gui::icon_buttons::compact_copy_url_button(ui)
                        .on_hover_text("Copy report path")
                        .clicked()
                    {
                        ui.ctx().copy_text(crash.path.display().to_string());
                        crate::gui::LastAction::queue_success(
                            ui.ctx(),
                            "Crash report path copied to clipboard".into(),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                can_navigate,
                                crate::gui::mint_text_button("Open in Crash Reporter"),
                            )
                            .on_hover_text("Show the full analysis in the Crash Reporter tab")
                            .clicked()
                        {
                            open_history = Some(crash.path.clone());
                            dismissed = true;
                        }
                        if ui.add(crate::gui::mint_text_button("Dismiss")).clicked() {
                            dismissed = true;
                        }
                    });
                },
            );
            if let Some(err) = &crash.open_error {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    "Could not open report or folder.",
                )
                .on_hover_text(err.as_str());
            }
        });
    if dismissed || !open {
        if let Err(e) = std::fs::write(&crash.seen_file, crash.path.to_string_lossy().as_bytes()) {
            tracing::warn!("Could not save acknowledged DRG crash report: {e}");
        }
        *recent = None;
    }
    open_history
}

#[cfg(test)]
mod tests;

// Check for new crash reports without causing periodic GUI repaints or blocking
// the UI thread on filesystem access. The worker is parked between checks.
const CRASH_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

// Refreshes only update an existing notice; they must never reopen one.
enum CrashEvent {
    New(RecentCrash),
    Attribution(PathBuf, ModAttribution),
    Bitfix(PathBuf, Vec<String>),
    Info(PathBuf, ReportInfo),
}

type ReportStamp = (u64, std::time::SystemTime);

fn report_stamp(path: &Path) -> Option<ReportStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

fn refresh_attributions(
    watched: &mut Vec<(RecentCrash, Option<ReportStamp>)>,
    mut send: impl FnMut(CrashEvent),
) {
    watched.retain_mut(|(crash, stamp)| {
        if std::fs::read_to_string(&crash.seen_file)
            .ok()
            .is_some_and(|seen| seen.trim() == crash.path.to_string_lossy().as_ref() as &str)
        {
            return false;
        }
        let Some(current) = report_stamp(&crash.path) else {
            return false;
        };
        if *stamp != Some(current) {
            let (attribution, bitfix, info) = read_attributions(&crash.path);
            // Do not publish a snapshot if the writer changed the file during the read.
            if report_stamp(&crash.path) != Some(current) {
                return true;
            }
            *stamp = Some(current);
            if crash.attribution != attribution {
                crash.attribution = attribution.clone();
                send(CrashEvent::Attribution(crash.path.clone(), attribution));
            }
            if crash.bitfix != bitfix {
                crash.bitfix = bitfix.clone();
                send(CrashEvent::Bitfix(crash.path.clone(), bitfix));
            }
            if crash.info != info {
                crash.info = info.clone();
                send(CrashEvent::Info(crash.path.clone(), info));
            }
        }
        true
    });
}

pub(in crate::gui) struct CrashMonitor {
    pak_path: Option<PathBuf>,
    received: std::sync::mpsc::Receiver<CrashEvent>,
    stop: Option<std::sync::mpsc::Sender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
    pending: Option<RecentCrash>,
}

impl CrashMonitor {
    pub(in crate::gui) fn start(state: &State, ctx: &egui::Context) -> Self {
        let pak_path = state.config.drg_pak_path.clone();
        let reports_dir = pak_path
            .as_deref()
            .and_then(|pak| DRGInstallation::from_pak_path(pak).ok())
            .map(|installation| installation.binaries_directory().join("mintfixed-bpcrash"));
        let seen_file = state.dirs.data_dir.join(SEEN_FILE);
        let (send_report, received) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();

        let worker = reports_dir.and_then(|reports_dir| {
            let repaint = ctx.clone();
            match std::thread::Builder::new()
                .name("mintfixed-crash-monitor".to_owned())
                .spawn(move || {
                    // Seed existing filenames. Startup detection is handled by
                    // find_recent_unseen; the worker only reports later files.
                    let mut known = std::collections::HashSet::new();
                    for (name, path) in report_paths(&reports_dir) {
                        // Reports written during startup can still have an
                        // incomplete header. Recheck these rather than losing
                        // a crash that races with the monitor's creation.
                        let just_written = std::fs::metadata(&path)
                            .and_then(|meta| meta.modified())
                            .ok()
                            .and_then(|time| time.elapsed().ok())
                            .is_some_and(|age| age < std::time::Duration::from_secs(10));
                        if !just_written {
                            known.insert(name);
                        }
                    }
                    let mut watched: Vec<(RecentCrash, Option<ReportStamp>)> = Vec::new();
                    if let Some(crash) = find_latest_unseen_report(&reports_dir, &seen_file) {
                        // The startup notice may have been read before attribution was appended.
                        // Send the worker's first observation even if the file is already complete.
                        let _ = send_report.send(CrashEvent::Attribution(
                            crash.path.clone(),
                            crash.attribution.clone(),
                        ));
                        let _ = send_report
                            .send(CrashEvent::Bitfix(crash.path.clone(), crash.bitfix.clone()));
                        let _ = send_report
                            .send(CrashEvent::Info(crash.path.clone(), crash.info.clone()));
                        repaint.request_repaint();
                        watched.push((crash, None));
                    }
                    while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                        stop_rx.recv_timeout(CRASH_POLL_INTERVAL)
                    {
                        if let Some(crash) = find_new_report(&reports_dir, &seen_file, &mut known) {
                            watched.retain(|(previous, _)| previous.path != crash.path);
                            // Bound retained reports even if several crashes arrive before dismissal.
                            if watched.len() >= 8 {
                                watched.remove(0);
                            }
                            watched.push((crash.clone(), None));
                            if send_report.send(CrashEvent::New(crash)).is_err() {
                                break;
                            }
                            repaint.request_repaint();
                        }
                        refresh_attributions(&mut watched, |event| {
                            if send_report.send(event).is_ok() {
                                repaint.request_repaint();
                            }
                        });
                    }
                }) {
                Ok(worker) => Some(worker),
                Err(error) => {
                    tracing::warn!("Could not start DRG crash monitor: {error}");
                    None
                }
            }
        });
        Self {
            pak_path,
            received,
            stop: worker.as_ref().map(|_| stop_tx),
            worker,
            pending: None,
        }
    }

    pub(in crate::gui) fn matches_installation(&self, state: &State) -> bool {
        self.pak_path.as_ref() == state.config.drg_pak_path.as_ref()
    }

    pub(in crate::gui) fn poll(&mut self, shown: &mut Option<RecentCrash>) {
        while let Ok(event) = self.received.try_recv() {
            let report = match event {
                CrashEvent::New(report) => report,
                CrashEvent::Attribution(path, attribution) => {
                    if let Some(current) = shown.as_mut().filter(|report| report.path == path) {
                        current.attribution = attribution.clone();
                    }
                    if let Some(pending) =
                        self.pending.as_mut().filter(|report| report.path == path)
                    {
                        pending.attribution = attribution;
                    }
                    continue;
                }
                CrashEvent::Bitfix(path, bitfix) => {
                    for report in [shown.as_mut(), self.pending.as_mut()]
                        .into_iter()
                        .flatten()
                    {
                        if report.path == path {
                            report.bitfix = bitfix.clone();
                        }
                    }
                    continue;
                }
                CrashEvent::Info(path, info) => {
                    for report in [shown.as_mut(), self.pending.as_mut()]
                        .into_iter()
                        .flatten()
                    {
                        if report.path == path {
                            report.info = info.clone();
                        }
                    }
                    continue;
                }
            };
            if let Some(current) = shown.as_mut().filter(|current| current.path == report.path) {
                current.attribution = report.attribution;
                current.bitfix = report.bitfix;
                current.info = report.info;
                continue;
            }
            // If multiple reports arrive together, prefer the newest. Keep
            // it pending while another popup is on screen.
            if self
                .pending
                .as_ref()
                .is_none_or(|previous| report.name > previous.name)
            {
                self.pending = Some(report);
            }
        }
        if shown.is_none()
            && let Some(report) = self.pending.take()
        {
            // The user may have dismissed this report since it was sent
            // by the worker; check only when there is a pending report.
            let id = report.path.to_string_lossy();
            let acknowledged = std::fs::read_to_string(&report.seen_file)
                .ok()
                .is_some_and(|seen| seen.trim() == &*id);
            if !acknowledged {
                *shown = Some(report);
            }
        }
    }
}

impl Drop for CrashMonitor {
    fn drop(&mut self) {
        // Wake the parked worker immediately so quitting Mintfixed does not
        // wait for the 5-second timeout.
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

// Listing filenames is cheap; no report contents are touched unless the name
// is new. Ignore unrelated files (status, pid, loader logs, etc.).
fn report_paths(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.starts_with("bpcrash_")
                || !name.ends_with(".txt")
                || format_report_timestamp(&name).is_none()
            {
                return None;
            }
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            Some((name, entry.path()))
        })
        .collect()
}

fn find_new_report(
    reports_dir: &Path,
    seen_file: &Path,
    known: &mut std::collections::HashSet<String>,
) -> Option<RecentCrash> {
    let mut new_files: Vec<_> = report_paths(reports_dir)
        .into_iter()
        .filter(|(name, _)| !known.contains(name))
        .collect();
    // Fixed-width timestamps make names sortable independently of last-write
    // timestamps (the reporter can append native triage later).
    new_files.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    let mut newest: Option<RecentCrash> = None;
    for (name, path) in new_files {
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        let mut bytes = Vec::new();
        if file.take(MAX_REPORT_READ).read_to_end(&mut bytes).is_err() {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        // A newly created report may still be written. Retry an incomplete
        // header next tick instead of permanently dropping the crash.
        if !text.starts_with("=== BPCrashHandler report ===")
            || !text
                .lines()
                .take(8)
                .any(|line| line.trim().starts_with("reason  :"))
        {
            continue;
        }
        known.insert(name.clone());
        if !is_crash_report(&text) {
            continue;
        }
        let id = path.to_string_lossy();
        if std::fs::read_to_string(seen_file)
            .ok()
            .is_some_and(|acknowledged| acknowledged.trim() == &*id)
        {
            continue;
        }
        let (attribution, bitfix, info) = read_attributions(&path);
        let report = RecentCrash {
            timestamp: format_report_timestamp(&name).unwrap_or_else(|| name.clone()),
            name,
            attribution,
            bitfix,
            info,
            path,
            seen_file: seen_file.to_path_buf(),
            open_error: None,
        };
        if newest
            .as_ref()
            .is_none_or(|previous| report.name > previous.name)
        {
            newest = Some(report);
        }
    }
    newest
}

#[cfg(test)]
#[path = "tests/live_crash_monitor_tests.rs"]
mod live_crash_monitor_tests;
