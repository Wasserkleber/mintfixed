//! Successful-install counts and skipped occurrences, captured before deduplication.
#[derive(Debug, Default)]
pub(crate) struct InstallReport {
    pub installed: usize,
    pub skipped: Vec<SkippedMod>,
    pub diagnostics_errors: Vec<String>,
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
    pub items: Vec<AssetConflictItem>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct AssetConflictItem {
    pub label: String,
    pub paths: Vec<String>,
}

pub(crate) const REMOVAL_REASON: &str = "known broken mod (removal rule)";

#[derive(Debug)]
pub(crate) struct SkippedMod {
    pub name: String,
    pub location: String,
    pub reason: &'static str,
}

impl InstallReport {
    pub fn summary(&self) -> String {
        let mods = if self.installed == 1 { "mod" } else { "mods" };
        let removed = self
            .skipped
            .iter()
            .filter(|entry| entry.reason == REMOVAL_REASON)
            .count();
        let duplicate_count = self.skipped.len() - removed;
        let duplicates = if duplicate_count == 1 {
            "duplicate"
        } else {
            "duplicates"
        };
        let mut summary = format!(
            "Installed {} {mods}. Skipped {duplicate_count} {duplicates}.",
            self.installed,
        );
        if removed > 0 {
            let label = if removed == 1 { "mod" } else { "mods" };
            summary.push_str(&format!(" Skipped {removed} known broken {label}."));
        }
        match self.asset_conflicts {
            Some(0) => {}
            Some(1) => summary.push_str(" 1 asset conflict resolved."),
            Some(count) => summary.push_str(&format!(" {count} asset conflicts resolved.")),
            None => summary.push_str(" Asset conflicts not rescanned."),
        }
        match (self.bitfix_active, self.crash_reporter_installed) {
            (true, true) => summary.push_str(" Installed Bitfix and BP-Crash-Reporter."),
            (true, false) => summary.push_str(" Installed Bitfix."),
            (false, true) => summary.push_str(" Installed BP-Crash-Reporter."),
            (false, false) => {}
        }
        summary
    }

    pub fn details(&self) -> String {
        let mut lines = vec![self.summary()];
        lines.extend(
            self.diagnostics_errors
                .iter()
                .map(|e| format!("Installation component: {e}")),
        );
        for entry in &self.skipped {
            lines.push(format!(
                "Skipped {:?} at {}: {}.",
                entry.name, entry.location, entry.reason
            ));
        }
        if self.asset_conflicts.is_some_and(|count| count > 0) {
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
    fn summary_includes_only_successful_components() {
        let mut report = InstallReport {
            installed: 186,
            asset_conflicts: Some(228),
            ..Default::default()
        };
        let base = "Installed 186 mods. Skipped 0 duplicates. 228 asset conflicts resolved.";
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
    fn asset_conflict_summary_distinguishes_zero_and_unscanned() {
        let mut report = InstallReport {
            installed: 2,
            asset_conflicts: Some(0),
            ..Default::default()
        };
        assert_eq!(report.summary(), "Installed 2 mods. Skipped 0 duplicates.");
        report.asset_conflicts = Some(1);
        assert!(report.summary().ends_with("1 asset conflict resolved."));
        report.asset_conflicts = Some(3);
        assert!(report.summary().ends_with("3 asset conflicts resolved."));
        assert!(report.details().contains("See mint.log"));

        report
            .diagnostics_errors
            .push("Example component failure".into());
        assert!(report.details().contains("Example component failure"));

        report.asset_conflicts = None;
        assert!(report.summary().ends_with("Asset conflicts not rescanned."));
        assert!(report.details().contains("Existing PAK reused"));
    }
}
