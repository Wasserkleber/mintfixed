//! Successful-install counts and skipped occurrences, captured before deduplication.
#[derive(Debug, Default)]
pub(crate) struct InstallReport {
    /// Total installed entries, including DLLs and Bitfix scripts; kept for existing consumers.
    pub installed: usize,
    /// Of the total, DLLs successfully included in the native execution allowlist.
    pub native_installed: usize,
    /// Of the total, Bitfix scripts successfully synchronized for this installation.
    pub bitfix_scripts_installed: usize,
    pub skipped: Vec<SkippedMod>,
    pub diagnostics_errors: Vec<String>,
    /// Nonfatal, mod-attributed asset inspection findings from this scan.
    pub mod_inspection_warnings: Vec<crate::integrate::IntegrationError>,
    pub bitfix_active: bool,
    pub crash_reporter_installed: bool,
    /// Number of distinct package/file conflicts per winner/loser pair; None on PAK reuse.
    pub asset_conflicts: Option<usize>,
    /// Structured groups from this integration only; empty on PAK reuse.
    pub asset_conflict_groups: Vec<AssetConflictGroup>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct AssetConflictGroup {
    pub winner: String,
    pub winner_order: usize,
    pub skipped: String,
    pub skipped_order: usize,
    /// The winner is a PAK fix and the skipped one the mod it patches: overriding that
    /// mod's assets is the fix's purpose, so it is listed apart from real conflicts.
    #[serde(default)]
    pub pak_fix: bool,
    pub items: Vec<AssetConflictItem>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct AssetConflictItem {
    pub label: String,
    pub paths: Vec<String>,
}

pub(crate) const REMOVAL_REASON: &str = "known broken mod (removal rule)";
pub(crate) const NATIVE_NONLOCAL_REASON: &str = "native DLL mods must be local files";
pub(crate) const NATIVE_UNREADABLE_REASON: &str = "native DLL could not be read";
pub(crate) const NATIVE_UNTRUSTED_REASON: &str =
    "native DLL not trusted (never reviewed, or the file changed since)";
pub(crate) const UE4SS_LIBRARY_OFF_REASON: &str =
    "UE4SS mod needs the UE4SS library, which is turned off";
pub(crate) const UE4SS_LIBRARY_MISSING_REASON: &str =
    "UE4SS mod needs the UE4SS library, which is not installed";
pub(crate) const UE4SS_LIBRARY_UNTRUSTED_REASON: &str =
    "UE4SS mod needs the UE4SS library, which is not trusted (never reviewed, or it changed since)";

#[derive(Debug)]
pub(crate) struct SkippedMod {
    pub name: String,
    pub location: String,
    pub reason: &'static str,
}

impl InstallReport {
    pub fn summary(&self) -> String {
        let ordinary = self
            .installed
            .saturating_sub(self.native_installed)
            .saturating_sub(self.bitfix_scripts_installed);
        let mods = if ordinary == 1 { "mod" } else { "mods" };
        let dlls = if self.native_installed == 1 {
            "DLL"
        } else {
            "DLLs"
        };
        let count = |reason: &str| {
            self.skipped
                .iter()
                .filter(|entry| entry.reason == reason)
                .count()
        };
        let removed = count(REMOVAL_REASON);
        let untrusted = count(NATIVE_UNTRUSTED_REASON);
        let unreadable = count(NATIVE_UNREADABLE_REASON);
        let nonlocal = count(NATIVE_NONLOCAL_REASON);
        let duplicate_count =
            count("same resolved mod file") + count("identical local/HTTP file contents");
        let other = self
            .skipped
            .len()
            .saturating_sub(removed + untrusted + unreadable + nonlocal + duplicate_count);
        let duplicates = if duplicate_count == 1 {
            "duplicate"
        } else {
            "duplicates"
        };
        let installed = match (ordinary, self.native_installed) {
            (0, n) if n > 0 => format!("Installed {n} {dlls}."),
            (n, d) if d > 0 => format!("Installed {n} {mods} and {d} {dlls}."),
            (n, _) => format!("Installed {n} {mods}."),
        };
        let mut summary = installed;
        if self.bitfix_scripts_installed > 0 {
            let scripts = if self.bitfix_scripts_installed == 1 {
                "script"
            } else {
                "scripts"
            };
            summary.push_str(&format!(
                " Installed {} Bitfix {scripts}.",
                self.bitfix_scripts_installed
            ));
        }
        summary.push_str(&format!(" Skipped {duplicate_count} {duplicates}."));
        for (n, reason) in [
            (untrusted, "untrusted"),
            (unreadable, "unreadable"),
            (nonlocal, "non-local"),
        ] {
            if n > 0 {
                let label = if n == 1 { "DLL" } else { "DLLs" };
                summary.push_str(&format!(" Skipped {n} {reason} {label}."));
            }
        }
        if other > 0 {
            let label = if other == 1 { "entry" } else { "entries" };
            summary.push_str(&format!(" Skipped {other} other {label}."));
        }
        if removed > 0 {
            let label = if removed == 1 { "mod" } else { "mods" };
            summary.push_str(&format!(" Skipped {removed} known broken {label}."));
        }
        match (
            self.bitfix_active && self.bitfix_scripts_installed == 0,
            self.crash_reporter_installed,
        ) {
            (true, true) => summary.push_str(" Installed Bitfix and BP-Crash-Reporter."),
            (true, false) => summary.push_str(" Installed Bitfix."),
            (false, true) => summary.push_str(" Installed BP-Crash-Reporter."),
            (false, false) => {}
        }
        summary
    }

    fn detail_lines(&self) -> Vec<String> {
        let mut lines = vec![self.summary()];
        lines.extend(
            self.diagnostics_errors
                .iter()
                .map(|e| format!("Installation component: {e}")),
        );
        lines.extend(self.mod_inspection_warnings.iter().map(ToString::to_string));
        for entry in &self.skipped {
            lines.push(format!(
                "Skipped {:?} at {}: {}.",
                entry.name, entry.location, entry.reason
            ));
        }
        lines
    }

    /// User-facing status details, without asset-conflict bookkeeping.
    pub fn status_details(&self) -> String {
        self.detail_lines().join("\n")
    }

    /// Full installation details for logging.
    pub fn details(&self) -> String {
        let mut lines = self.detail_lines();
        if let Some(count) = self.asset_conflicts.filter(|count| *count > 0) {
            let noun = if count == 1 { "conflict" } else { "conflicts" };
            lines.push(format!("{count} asset {noun} resolved."));
            lines.push(
                "Conflicts count each package (including its sidecars) or standalone file \
                 once per winning/losing mod pair. Contents are not compared. \
                 See mint.log for grouped conflict details."
                    .into(),
            );
        } else if self.asset_conflicts.is_none() {
            lines
                .push("Existing PAK reused; asset conflict diagnostics were not rescanned.".into());
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::InstallReport;

    #[test]
    fn summary_counts_dlls_and_skip_reasons_separately() {
        use super::{
            NATIVE_NONLOCAL_REASON, NATIVE_UNREADABLE_REASON, NATIVE_UNTRUSTED_REASON,
            REMOVAL_REASON, SkippedMod,
        };
        let skipped = [
            NATIVE_UNTRUSTED_REASON,
            NATIVE_UNTRUSTED_REASON,
            NATIVE_UNREADABLE_REASON,
            NATIVE_NONLOCAL_REASON,
            "same resolved mod file",
            "identical local/HTTP file contents",
            REMOVAL_REASON,
            "another reason",
        ]
        .into_iter()
        .map(|reason| SkippedMod {
            name: "example".into(),
            location: "profile".into(),
            reason,
        })
        .collect();
        let mut report = InstallReport {
            installed: 188,
            native_installed: 12,
            skipped,
            asset_conflicts: Some(0),
            ..Default::default()
        };
        assert_eq!(
            report.summary(),
            "Installed 176 mods and 12 DLLs. Skipped 2 duplicates. Skipped 2 untrusted DLLs. Skipped 1 unreadable DLL. Skipped 1 non-local DLL. Skipped 1 other entry. Skipped 1 known broken mod."
        );
        report.installed = 1;
        report.native_installed = 1;
        report.skipped.clear();
        assert_eq!(report.summary(), "Installed 1 DLL. Skipped 0 duplicates.");
        report.installed = 0;
        report.native_installed = 0;
        assert_eq!(report.summary(), "Installed 0 mods. Skipped 0 duplicates.");
    }

    #[test]
    fn summary_includes_only_successful_components() {
        let mut report = InstallReport {
            installed: 186,
            asset_conflicts: Some(228),
            ..Default::default()
        };
        let base = "Installed 186 mods. Skipped 0 duplicates.";
        for (bitfix, reporter, suffix) in [
            (false, false, ""),
            (true, false, " Installed Bitfix."),
            (false, true, " Installed BP-Crash-Reporter."),
            (true, true, " Installed Bitfix and BP-Crash-Reporter."),
        ] {
            report.bitfix_active = bitfix;
            report.crash_reporter_installed = reporter;
            let expected = format!("{base}{suffix}");
            assert_eq!(report.summary(), expected);
            assert_eq!(report.details().lines().next(), Some(expected.as_str()));
        }
    }

    #[test]
    fn summary_counts_bitfix_scripts_separately() {
        let mut report = InstallReport {
            installed: 6,
            bitfix_scripts_installed: 6,
            bitfix_active: true,
            asset_conflicts: Some(0),
            ..Default::default()
        };
        assert_eq!(
            report.summary(),
            "Installed 0 mods. Installed 6 Bitfix scripts. Skipped 0 duplicates."
        );
        report.installed = 9;
        report.native_installed = 2;
        report.crash_reporter_installed = true;
        assert_eq!(
            report.summary(),
            "Installed 1 mod and 2 DLLs. Installed 6 Bitfix scripts. Skipped 0 duplicates. Installed BP-Crash-Reporter."
        );
        report.installed = 2;
        report.native_installed = 0;
        report.bitfix_scripts_installed = 1;
        report.crash_reporter_installed = false;
        assert_eq!(
            report.summary(),
            "Installed 1 mod. Installed 1 Bitfix script. Skipped 0 duplicates."
        );
    }

    #[test]
    fn status_details_exclude_asset_conflicts_but_keep_other_install_details() {
        let mut report = InstallReport {
            installed: 197,
            native_installed: 4,
            bitfix_scripts_installed: 7,
            crash_reporter_installed: true,
            ..Default::default()
        };
        let expected = "Installed 186 mods and 4 DLLs. Installed 7 Bitfix scripts. Skipped 0 duplicates. Installed BP-Crash-Reporter.";
        for conflicts in [None, Some(0), Some(1), Some(214)] {
            report.asset_conflicts = conflicts;
            assert_eq!(report.status_details(), expected);
        }

        report
            .diagnostics_errors
            .push("Example component failure".into());
        report.skipped.push(super::SkippedMod {
            name: "Example".into(),
            location: "profile".into(),
            reason: "same resolved mod file",
        });
        let status = report.status_details();
        assert!(status.contains("Installation component: Example component failure"));
        assert!(status.contains("Skipped \"Example\" at profile: same resolved mod file."));
        assert!(!status.contains("asset conflict"));
        assert!(report.details().contains("214 asset conflicts resolved."));
        assert!(report.details().contains("See mint.log"));
    }

    #[test]
    fn asset_conflict_count_is_retained_only_in_details() {
        let mut report = InstallReport {
            installed: 2,
            asset_conflicts: Some(0),
            ..Default::default()
        };
        assert_eq!(report.summary(), "Installed 2 mods. Skipped 0 duplicates.");
        report.asset_conflicts = Some(1);
        assert_eq!(report.summary(), "Installed 2 mods. Skipped 0 duplicates.");
        assert!(report.details().contains("1 asset conflict resolved."));
        report.asset_conflicts = Some(3);
        assert_eq!(report.summary(), "Installed 2 mods. Skipped 0 duplicates.");
        assert!(report.details().contains("3 asset conflicts resolved."));
        assert!(report.details().contains("See mint.log"));

        report
            .diagnostics_errors
            .push("Example component failure".into());
        assert!(report.details().contains("Example component failure"));

        report.asset_conflicts = None;
        assert_eq!(report.summary(), "Installed 2 mods. Skipped 0 duplicates.");
        assert!(report.details().contains("Existing PAK reused"));
    }
}
