use std::collections::BTreeSet;

use crate::providers::ModSpecification;
use crate::state::{ModData_v0_1_0, ModOrGroup};

#[derive(Clone, Debug)]
pub(in crate::gui) struct Location {
    pub label: String,
    pub name: String,
    pub target: Option<Target>,
    pub spec: ModSpecification,
    cached_download: Option<bool>,
}

#[derive(Clone, Debug)]
pub(in crate::gui) struct Target {
    profile_id: String,
    group_entry_id: Option<String>,
    mod_id: String,
}

#[derive(Clone, Debug)]
pub(in crate::gui) struct ResolvedTarget {
    pub profile: String,
    pub group: Option<String>,
    pub group_entry_id: Option<String>,
    pub mod_id: String,
}

impl Target {
    // Resolve against current data: names and positions can change while details are open.
    pub fn resolve(&self, data: &ModData_v0_1_0) -> Option<ResolvedTarget> {
        let (name, profile) = data
            .profiles
            .iter()
            .find(|(_, p)| p.id == self.profile_id)?;
        for entry in &profile.mods {
            let group = match (entry, &self.group_entry_id) {
                (ModOrGroup::Individual(member), None) if member.id == self.mod_id => None,
                (ModOrGroup::Group { id, group_name, .. }, Some(wanted)) if id == wanted => {
                    let group = data.groups.get(group_name)?;
                    if !group.mods.iter().any(|m| m.id == self.mod_id) {
                        return None;
                    }
                    Some(group_name.clone())
                }
                _ => continue,
            };
            return Some(ResolvedTarget {
                profile: name.clone(),
                group,
                group_entry_id: self.group_entry_id.clone(),
                mod_id: self.mod_id.clone(),
            });
        }
        None
    }
}

/// Keep every saved occurrence, including disabled members and unused groups.
pub(in crate::gui) fn entries(
    data: &ModData_v0_1_0,
    mut unavailable: impl FnMut(&ModSpecification) -> bool,
    mut name: impl FnMut(&ModSpecification) -> String,
) -> Vec<Location> {
    let mut locations = Vec::new();
    let mut used_groups = BTreeSet::new();
    for (profile_name, profile) in &data.profiles {
        for entry in &profile.mods {
            match entry {
                ModOrGroup::Individual(member) if unavailable(&member.spec) => {
                    let mod_name = name(&member.spec);
                    locations.push(Location {
                        name: mod_name.clone(),
                        spec: member.spec.clone(),
                        cached_download: None,
                        label: format!(
                            "{} — profile {:?}\n  {}",
                            mod_name, profile_name, member.spec.url
                        ),
                        target: Some(Target {
                            profile_id: profile.id.clone(),
                            group_entry_id: None,
                            mod_id: member.id.clone(),
                        }),
                    });
                }
                ModOrGroup::Group { id, group_name, .. } => {
                    used_groups.insert(group_name.as_str());
                    if let Some(group) = data.groups.get(group_name) {
                        for member in &group.mods {
                            if unavailable(&member.spec) {
                                let mod_name = name(&member.spec);
                                locations.push(Location {
                                    name: mod_name.clone(),
                                    spec: member.spec.clone(),
                                    cached_download: None,
                                    label: format!(
                                        "{} — profile {:?}, group {:?}\n  {}",
                                        mod_name, profile_name, group_name, member.spec.url
                                    ),
                                    target: Some(Target {
                                        profile_id: profile.id.clone(),
                                        group_entry_id: Some(id.clone()),
                                        mod_id: member.id.clone(),
                                    }),
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    for (group_name, group) in &data.groups {
        if !used_groups.contains(group_name.as_str()) {
            for member in &group.mods {
                if unavailable(&member.spec) {
                    let mod_name = name(&member.spec);
                    locations.push(Location {
                        name: mod_name.clone(),
                        spec: member.spec.clone(),
                        cached_download: None,
                        label: format!(
                            "{} — group {:?} (not used by any profile)\n  {}",
                            mod_name, group_name, member.spec.url
                        ),
                        target: None,
                    });
                }
            }
        }
    }
    locations.sort_by(|a, b| a.label.cmp(&b.label));
    locations
}

/// Preserve the newer installation findings, adding only earlier cache
/// occurrences that are not already represented in that result.
pub(in crate::gui) fn merge_locations(current: &mut Vec<Location>, earlier: Vec<Location>) {
    let identity = |location: &Location| {
        (
            location.spec.clone(),
            location.target.as_ref().map(|target| {
                (
                    target.profile_id.clone(),
                    target.group_entry_id.clone(),
                    target.mod_id.clone(),
                )
            }),
            location.target.is_none().then(|| location.label.clone()),
        )
    };
    let mut seen: BTreeSet<_> = current.iter().map(identity).collect();
    current.extend(
        earlier
            .into_iter()
            .filter(|location| seen.insert(identity(location))),
    );
}

pub(in crate::gui) fn describe(locations: &[Location]) -> String {
    if locations.is_empty() {
        "Unavailable entries remain in the cache, but none are referenced by saved profiles or groups.".into()
    } else {
        format!(
            "Unavailable mods in saved profiles and groups:\n\n{}",
            locations
                .iter()
                .map(|entry| entry.label.as_str())
                .collect::<Vec<_>>()
                .join("\n\n")
        )
    }
}

#[cfg(test)]
pub(in crate::gui) fn locations(
    data: &ModData_v0_1_0,
    unavailable: impl FnMut(&ModSpecification) -> bool,
    name: impl FnMut(&ModSpecification) -> String,
) -> String {
    describe(&entries(data, unavailable, name))
}

/// Cache the overview by saved-data and provider metadata revisions. No list
/// scans or provider lookups are needed on unchanged idle frames.
#[derive(Default)]
pub(in crate::gui) struct Overview {
    revision: Option<(u64, (u64, u64))>,
    pub entries: Vec<Location>,
}

impl Overview {
    pub fn refresh(
        &mut self,
        revision: (u64, (u64, u64)),
        build: impl FnOnce() -> Vec<Location>,
    ) -> bool {
        if self.revision == Some(revision) {
            return false;
        }
        self.entries = build();
        self.revision = Some(revision);
        true
    }

    pub fn description(&self) -> String {
        if self.entries.is_empty() {
            "No unavailable mods are referenced by saved profiles or groups.".into()
        } else {
            describe(&self.entries)
        }
    }
}

/// Only enabled occurrences in the selected profile can block this install.
/// Check each group occurrence's overrides without mutating shared members.
pub(in crate::gui) fn install_blockers(
    data: &ModData_v0_1_0,
    profile_name: &str,
    mut blocked: impl FnMut(&ModSpecification) -> bool,
    mut name: impl FnMut(&ModSpecification) -> String,
) -> Vec<Location> {
    let Some(profile) = data.profiles.get(profile_name) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut add = |member: &crate::state::ModConfig, group: Option<(&str, &str)>| {
        if !blocked(&member.spec) {
            return;
        }
        let group_label = group
            .map(|(_, name)| format!(", group {name:?}"))
            .unwrap_or_default();
        let mod_name = name(&member.spec);
        result.push(Location {
            name: mod_name.clone(),
            spec: member.spec.clone(),
            cached_download: None,
            label: format!(
                "{} — profile {:?}{}\n  {}",
                mod_name, profile_name, group_label, member.spec.url
            ),
            target: Some(Target {
                profile_id: profile.id.clone(),
                group_entry_id: group.map(|(id, _)| id.to_owned()),
                mod_id: member.id.clone(),
            }),
        });
    };
    for entry in &profile.mods {
        match entry {
            ModOrGroup::Individual(member) if member.enabled => add(member, None),
            ModOrGroup::Group {
                id,
                group_name,
                enabled: true,
                member_overrides,
            } => {
                if let Some(group) = data.groups.get(group_name) {
                    for member in &group.mods {
                        if member_overrides.enabled(member) {
                            add(member, Some((id, group_name)));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gui) enum DiagnosticAvailability {
    Installed,
    InstalledCacheMissing,
    InstalledCacheUnchecked,
    Cached,
    Missing,
    Unchecked,
}

impl DiagnosticAvailability {
    fn from_evidence(cached: Option<bool>, installed: bool) -> Self {
        match (cached, installed) {
            (Some(true), true) => Self::Installed,
            (Some(false), true) => Self::InstalledCacheMissing,
            (None, true) => Self::InstalledCacheUnchecked,
            (Some(true), false) => Self::Cached,
            (Some(false), false) => Self::Missing,
            (None, false) => Self::Unchecked,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Installed => "Unavailable on mod.io — cached version installed",
            Self::InstalledCacheMissing => "Unavailable on mod.io — installed, cache missing",
            Self::InstalledCacheUnchecked => "Unavailable on mod.io — installed version verified",
            Self::Cached => "Unavailable on mod.io — cached version available",
            Self::Missing => "Unavailable on mod.io — no cached version",
            Self::Unchecked => "Unavailable on mod.io — cache not checked",
        }
    }

    pub fn is_healthy(self) -> bool {
        matches!(
            self,
            Self::Installed | Self::InstalledCacheUnchecked | Self::Cached
        )
    }

    pub fn is_missing(self) -> bool {
        matches!(self, Self::Missing | Self::InstalledCacheMissing)
    }
}

#[cfg(test)]
#[test]
fn unavailable_install_verification_status_never_confuses_cache_and_installation() {
    use DiagnosticAvailability::*;
    assert_eq!(
        DiagnosticAvailability::from_evidence(Some(true), false),
        Cached
    );
    assert_eq!(
        DiagnosticAvailability::from_evidence(Some(true), true),
        Installed
    );
    assert_eq!(
        DiagnosticAvailability::from_evidence(Some(false), true),
        InstalledCacheMissing
    );
    assert_eq!(
        DiagnosticAvailability::from_evidence(Some(false), false),
        Missing
    );
    assert_eq!(
        DiagnosticAvailability::from_evidence(None, false),
        Unchecked
    );
    assert_eq!(
        DiagnosticAvailability::from_evidence(None, true),
        InstalledCacheUnchecked
    );
    assert!(!InstalledCacheMissing.is_healthy());
    assert!(Missing.is_missing());
    assert!(InstalledCacheMissing.is_missing());
}

impl Location {
    pub(in crate::gui) fn belongs_to_occurrences(
        &self,
        occurrences: &BTreeSet<(Option<String>, String)>,
    ) -> bool {
        self.target.as_ref().is_some_and(|target| {
            occurrences.contains(&(target.group_entry_id.clone(), target.mod_id.clone()))
        })
    }

    pub fn diagnostic_availability(&self, installed: bool) -> DiagnosticAvailability {
        let cached = self.cached_download.map(|_| self.is_cached());
        DiagnosticAvailability::from_evidence(cached, installed)
    }

    pub fn belongs_to_profile(&self, profile_id: &str) -> bool {
        self.target
            .as_ref()
            .is_some_and(|target| target.profile_id == profile_id)
    }

    pub fn cache_status(&self) -> &'static str {
        match self.cached_download {
            Some(true) => "Cached — can install",
            Some(false) => "Not cached — disable or replace",
            None => "Cache status not checked",
        }
    }

    pub fn is_cached(&self) -> bool {
        self.cached_download == Some(true)
    }
}

/// Check on opening/explicit refresh, never repeatedly stat files on idle frames.
/// Keep the exact listed specification; historical reports must not silently
/// substitute a different version selected since the report was generated.
pub(in crate::gui) fn check_downloads<'a>(
    locations: impl IntoIterator<Item = &'a mut Location>,
    force: bool,
    mut has_download: impl FnMut(&ModSpecification) -> bool,
) {
    let mut checked = std::collections::HashMap::new();
    for location in locations {
        if force || location.cached_download.is_none() {
            let cached = *checked
                .entry(location.spec.clone())
                .or_insert_with(|| has_download(&location.spec));
            location.cached_download = Some(cached);
        }
    }
}

pub(in crate::gui) fn copy_details(details: &str, locations: &[Location]) -> String {
    if locations.is_empty() {
        return details.to_owned();
    }
    let cache_status = locations
        .iter()
        .map(|location| format!("{}\n  {}", location.label, location.cache_status()))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("{details}\n\nDownload cache status (listed versions):\n\n{cache_status}")
}

/// Resolve stable target IDs again when the button is clicked. Never pin a row
/// whose version changed after Diagnostics was drawn. A shared group is edited once.
pub(in crate::gui) fn pin_cached_target(
    data: &mut ModData_v0_1_0,
    location: &Location,
    pinned: ModSpecification,
) -> bool {
    let Some(target) = location
        .target
        .as_ref()
        .and_then(|target| target.resolve(data))
    else {
        return false;
    };
    let member = if let Some(group) = target.group {
        data.groups.get_mut(&group).and_then(|group| {
            group
                .mods
                .iter_mut()
                .find(|member| member.id == target.mod_id)
        })
    } else {
        data.profiles.get_mut(&target.profile).and_then(|profile| {
            profile.mods.iter_mut().find_map(|entry| match entry {
                ModOrGroup::Individual(member) if member.id == target.mod_id => Some(member),
                _ => None,
            })
        })
    };
    let Some(member) = member else {
        return false;
    };
    if member.spec != location.spec {
        return false;
    }
    member.spec = pinned;
    true
}

/// The acknowledgement is version-specific and never overrides a missing file.
pub(in crate::gui) fn keep_cached_version_hides_warning(acknowledged: bool, cached: bool) -> bool {
    acknowledged && cached
}

#[cfg(test)]
#[test]
fn keep_cached_version_missing_file_restores_warning() {
    assert!(keep_cached_version_hides_warning(true, true));
    assert!(!keep_cached_version_hides_warning(true, false));
    assert!(!keep_cached_version_hides_warning(false, true));
    assert!(!keep_cached_version_hides_warning(false, false));
}
