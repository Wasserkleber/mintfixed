use std::collections::{BTreeMap, HashMap, HashSet};

use crate::providers::{ModInfo, ModSpecification, ModStore};
use crate::state::{ModData_v0_1_0 as Data, ModOrGroup};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Artifact {
    Modio(u32, u32),
    Local([u8; 32]),
    Specification(ModSpecification),
}

impl Artifact {
    pub(crate) fn cached(store: &ModStore, spec: &ModSpecification) -> Self {
        match store.cached_modio_file(spec) {
            Some((id, file)) => Self::Modio(id, file),
            None => store
                .cached_local_file(spec)
                .map(Self::Local)
                .unwrap_or_else(|| Self::Specification(spec.clone())),
        }
    }
}

/// Stream local bytes on a worker, never from the UI rendering path.
/// Re-read on each add/install; a filename or timestamp is not content identity.
pub(crate) fn local_digest(path: &std::path::Path) -> std::io::Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let path = std::fs::canonicalize(path)?;
    let mut file = std::fs::File::open(&path)?;
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(std::io::Error::other("Expected a regular file"));
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest)?;
    let after = std::fs::metadata(&path)?;
    if before.len() != after.len() || before.modified()? != after.modified()? {
        return Err(std::io::Error::other(
            "File changed while checking its contents; try again",
        ));
    }
    Ok(digest.finalize().into())
}

pub(crate) fn all_specs(data: &Data) -> Vec<ModSpecification> {
    let mut specs = HashSet::new();
    for profile in data.profiles.values() {
        for item in &profile.mods {
            if let ModOrGroup::Individual(mc) = item {
                specs.insert(mc.spec.clone());
            }
        }
        for group in profile.groups.values() {
            specs.extend(group.mods.iter().map(|mc| mc.spec.clone()));
        }
    }
    specs.extend(data.bitfix_scripts.iter().map(|mc| mc.spec.clone()));
    specs.into_iter().collect()
}

/// Remove every explicit key from the resolver map, even aliases we skip.
/// Otherwise a skipped alias could be mistaken for an automatic dependency.
pub(crate) fn take_explicit(
    specs: Vec<ModSpecification>,
    resolved: &mut HashMap<ModSpecification, ModInfo>,
    store: &ModStore,
) -> Vec<(ModSpecification, ModInfo)> {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for spec in specs {
        if let Some(info) = resolved.remove(&spec)
            && seen.insert(Artifact::cached(store, &spec))
        {
            entries.push((spec, info));
        }
    }
    entries
}

/// Re-adding an artifact replaces its old standalone rows at the top.
/// Keep the first row's priority/settings, but honour the newly requested URL/pin.
/// Group membership and genuinely different file versions remain independent.
pub(crate) fn promote_standalone(
    profile: &mut crate::state::ModProfile_v0_1_0,
    spec: &ModSpecification,
    store: &ModStore,
) -> bool {
    let identity = Artifact::cached(store, spec);
    let mut first = None;
    profile.mods.retain(|item| {
        if let ModOrGroup::Individual(mc) = item
            && (mc.spec == *spec || Artifact::cached(store, &mc.spec) == identity)
        {
            if first.is_none() {
                first = Some(mc.clone());
            }
            return false;
        }
        true
    });
    let Some(mut mc) = first else { return false };
    mc.spec = spec.clone();
    mc.enabled = true;
    profile.mods.insert(0, ModOrGroup::Individual(mc));
    true
}

/// Indexed equivalent of `ModSpecification::satisfies_dependency`.
/// Exact URLs also cover non-mod.io/local files and malformed mod.io URLs.
///
/// When both mod.io URLs have numeric IDs, their IDs must match. If either
/// side lacks an ID, their slugs must match. Keep these three sets distinct:
/// collapsing them into one normalized URL would change dependency semantics.
#[derive(Default)]
struct DependencyIndex {
    exact_urls: HashSet<String>,
    modio_slugs: HashSet<String>,
    unpinned_modio_slugs: HashSet<String>,
    modio_ids: HashSet<u32>,
}

impl DependencyIndex {
    fn from_specs<'a>(specs: impl IntoIterator<Item = &'a ModSpecification>) -> Self {
        let mut result = Self::default();
        for spec in specs {
            result.exact_urls.insert(spec.url.clone());
            if let Some((slug, id)) = spec.dependency_identity() {
                result.modio_slugs.insert(slug.to_owned());
                match id {
                    Some(id) => {
                        result.modio_ids.insert(id);
                    }
                    None => {
                        result.unpinned_modio_slugs.insert(slug.to_owned());
                    }
                }
            }
        }
        result
    }

    /// Identity-only lookup, used both for direct requirements and for
    /// configured replacement/alternative candidates.
    fn contains_identity(&self, required: &ModSpecification) -> bool {
        if self.exact_urls.contains(&required.url) {
            return true;
        }
        match required.dependency_identity() {
            Some((slug, Some(id))) => {
                self.modio_ids.contains(&id) || self.unpinned_modio_slugs.contains(slug)
            }
            Some((slug, None)) => self.modio_slugs.contains(slug),
            None => false,
        }
    }

    /// Preserve `ModSpecification::satisfies_dependency`: its matching includes
    /// ModHub replacement and alternative rules in the forward direction.
    fn contains(&self, required: &ModSpecification) -> bool {
        if self.contains_identity(required) {
            return true;
        }
        required.replacement_rule().is_some_and(|rule| {
            self.contains_identity(&ModSpecification::new(rule.replacement.clone()))
                || rule.alternatives.iter().any(|alternative| {
                    self.contains_identity(&ModSpecification::new(alternative.clone()))
                })
        })
    }
}

/// A group can be referenced multiple times in one profile with different
/// enable/disable overrides. Its *entry* ID, not its name, is the warning scope.
struct EnabledMember {
    group_entry_id: String, // Empty string = standalone (group IDs are nonempty).
    mod_id: String,
    spec: ModSpecification,
    ignored_dependencies: Vec<ModSpecification>,
}

fn enabled_members(data: &Data, profile: &str) -> Vec<EnabledMember> {
    let mut result = Vec::new();
    let Some(profile) = data.profiles.get(profile) else {
        return result;
    };
    let active = crate::state::folders::active_rows(&profile.mods);
    for (item, active) in profile.mods.iter().zip(active) {
        match item {
            ModOrGroup::Individual(mc) if mc.enabled => result.push(EnabledMember {
                group_entry_id: String::new(),
                mod_id: mc.id.clone(),
                spec: mc.spec.clone(),
                ignored_dependencies: mc.ignored_dependencies.clone(),
            }),
            ModOrGroup::Group { id, group_name, .. } if active => {
                if let Some(group) = profile.groups.get(group_name) {
                    for mc in &group.mods {
                        if mc.enabled {
                            result.push(EnabledMember {
                                group_entry_id: id.clone(),
                                mod_id: mc.id.clone(),
                                spec: mc.spec.clone(),
                                ignored_dependencies: mc.ignored_dependencies.clone(),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    result
}

#[derive(Debug)]
pub(crate) struct VersionConflict {
    pub(crate) mod_id: u32,
    pub(crate) name: String,
    pub(crate) files: BTreeMap<u32, Vec<String>>,
}

impl VersionConflict {
    pub(crate) fn blocks_installation(&self) -> bool {
        self.files.len() > 1
    }
}

/// Resolve only the exact current conflict. Never turn off a whole folder,
/// mutate another profile's enablement, or change the selected versions/URLs.
pub(crate) fn disable_older_version_entries(
    data: &mut Data,
    profile: &str,
    conflict: &VersionConflict,
    newest: u32,
    file_of: impl Fn(&ModSpecification) -> Option<(u32, u32)>,
) -> usize {
    let mut current = BTreeMap::<u32, Vec<(String, String)>>::new();
    for member in enabled_members(data, profile) {
        if mint_lib::mod_replacements::removal_for(&member.spec).is_some() {
            continue;
        }
        if let Some((id, file)) = file_of(&member.spec)
            && id == conflict.mod_id
        {
            current
                .entry(file)
                .or_default()
                .push((member.group_entry_id, member.mod_id));
        }
    }
    // Refuse stale selections, including a Latest pin that changed in cache.
    if current.len() < 2
        || !current.contains_key(&newest)
        || !current.keys().eq(conflict.files.keys())
    {
        return 0;
    }
    let targets: HashSet<_> = current
        .into_iter()
        .filter(|(file, _)| *file != newest)
        .flat_map(|(_, entries)| entries)
        .collect();
    let Some(profile) = data.profiles.get_mut(profile) else {
        return 0;
    };
    let mut changed = 0;
    let active = crate::state::folders::active_rows(&profile.mods);
    for (entry, active) in profile.mods.iter_mut().zip(active) {
        match entry {
            ModOrGroup::Individual(member)
                if member.enabled && targets.contains(&(String::new(), member.id.clone())) =>
            {
                member.enabled = false;
                changed += 1;
            }
            ModOrGroup::Group { id, group_name, .. } if active => {
                if let Some(group) = profile.groups.get_mut(group_name) {
                    for member in &mut group.mods {
                        if member.enabled && targets.contains(&(id.clone(), member.id.clone())) {
                            member.enabled = false;
                            changed += 1;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    changed
}

/// An enabled PAK fix that loses to the mod it patches, so it does nothing.
/// Installation sorts by priority, highest first, and the first PAK wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OverriddenPakFix {
    pub(crate) fix_id: String,
    pub(crate) fix_name: String,
    pub(crate) mod_name: String,
    pub(crate) fix_priority: i32,
    pub(crate) mod_priority: i32,
}

impl OverriddenPakFix {
    /// The priority that puts the fix back ahead of its mod, if there is one.
    pub(crate) fn repaired_priority(&self) -> Option<i32> {
        self.mod_priority.checked_add(1)
    }
}

/// Uses the installation's own order: a stable sort by descending priority, so
/// an equal priority keeps the profile order.
pub(crate) fn overridden_pak_fixes(
    data: &Data,
    profile: &str,
    store: &ModStore,
) -> Vec<OverriddenPakFix> {
    let rules = mint_lib::mod_replacements::pak_fix_rules();
    let mut entries = Vec::new();
    data.for_each_enabled_mod(profile, |mc| {
        entries.push((mc.id.clone(), mc.spec.clone(), mc.priority));
    });
    if !entries
        .iter()
        .any(|(_, spec, _)| rules.iter().any(|rule| rule.is_fix(spec)))
    {
        return Vec::new();
    }
    entries.sort_by_key(|(_, _, priority)| std::cmp::Reverse(*priority));
    let names: Vec<String> = entries
        .iter()
        .map(|(_, spec, _)| {
            store
                .get_mod_info(spec)
                .map_or_else(|| spec.url.clone(), |info| info.name)
        })
        .collect();
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for (position, (fix_id, fix_spec, fix_priority)) in entries.iter().enumerate() {
        let Some(rule) = rules.iter().find(|rule| rule.is_fix(fix_spec)) else {
            continue;
        };
        // Everything installed before the fix wins over it.
        let winner = entries[..position]
            .iter()
            .zip(&names)
            .filter(|((_, spec, _), name)| rule.targets_mod(spec, Some(name)))
            .max_by_key(|((_, _, priority), _)| *priority);
        if let Some(((_, _, mod_priority), mod_name)) = winner
            && seen.insert(fix_id.clone())
        {
            result.push(OverriddenPakFix {
                fix_id: fix_id.clone(),
                fix_name: names[position].clone(),
                mod_name: mod_name.clone(),
                fix_priority: *fix_priority,
                mod_priority: *mod_priority,
            });
        }
    }
    result
}

/// Put an overridden fix one priority above its mod.
pub(crate) fn repair_pak_fix_priority(
    data: &mut Data,
    profile: &str,
    fix: &OverriddenPakFix,
) -> bool {
    let Some(priority) = fix.repaired_priority() else {
        return false;
    };
    let Some(selected) = data.profiles.get_mut(profile) else {
        return false;
    };
    selected
        .mods
        .iter_mut()
        .filter_map(|item| match item {
            ModOrGroup::Individual(mc) => Some(mc),
            ModOrGroup::Group { .. } => None,
        })
        .chain(
            selected
                .groups
                .values_mut()
                .flat_map(|group| &mut group.mods),
        )
        .find(|mc| mc.id == fix.fix_id)
        .map(|mc| mc.priority = priority)
        .is_some()
}

#[derive(Default)]
pub(crate) struct ProfileIssues {
    pub(crate) version_conflicts: Vec<VersionConflict>,
    pub(crate) pending: Vec<String>,
    pub(crate) overridden_pak_fixes: Vec<OverriddenPakFix>,
    duplicates: HashSet<(Option<String>, usize)>,
    missing_dependencies: DependencyMap,
    /// Missing as well, but the user chose not to be warned about them.
    ignored_dependencies: DependencyMap,
}

/// Folder row ID (empty at the top level), then mod ID.
type DependencyMap = HashMap<String, HashMap<String, Vec<ModSpecification>>>;

fn dependencies_of<'a>(
    map: &'a DependencyMap,
    group_entry_id: Option<&str>,
    mod_id: &str,
) -> &'a [ModSpecification] {
    map.get(group_entry_id.unwrap_or(""))
        .and_then(|members| members.get(mod_id))
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// A dependency's name for display, from its URL if it was never looked up.
pub(crate) fn dependency_title(store: &ModStore, source: &ModSpecification) -> String {
    if let Some(rule) = source.replacement_rule() {
        return format!(
            "{} (recommended: {})",
            rule.original_name, rule.replacement_name
        );
    }
    if let Some(info) = store.get_mod_info(source) {
        return info.name;
    }
    source
        .url
        .strip_prefix("https://mod.io/g/drg/m/")
        .and_then(|path| path.split(['#', '/']).next())
        .filter(|slug| !slug.is_empty())
        .map_or_else(|| source.url.clone(), |slug| slug.replace('-', " "))
}

impl ProfileIssues {
    pub(crate) fn overridden_pak_fix(&self, mod_id: &str) -> Option<&OverriddenPakFix> {
        self.overridden_pak_fixes
            .iter()
            .find(|fix| fix.fix_id == mod_id)
    }

    pub(crate) fn duplicate(&self, group: Option<&str>, index: usize) -> bool {
        self.duplicates.contains(&(group.map(str::to_owned), index))
    }

    /// Cached lookup with no allocations in the GUI repaint path.
    pub(crate) fn missing_dependencies(
        &self,
        group_entry_id: Option<&str>,
        mod_id: &str,
    ) -> &[ModSpecification] {
        dependencies_of(&self.missing_dependencies, group_entry_id, mod_id)
    }

    pub(crate) fn ignored_dependencies(
        &self,
        group_entry_id: Option<&str>,
        mod_id: &str,
    ) -> &[ModSpecification] {
        dependencies_of(&self.ignored_dependencies, group_entry_id, mod_id)
    }

    pub(crate) fn collect(data: &Data, profile: &str, store: &ModStore) -> Self {
        let mut result = Self::default();
        let mut versions = BTreeMap::<u32, BTreeMap<u32, Vec<String>>>::new();
        let mut names = HashMap::<u32, String>::new();
        let mut seen = HashMap::new();
        let mut visit =
            |spec: &ModSpecification, group: Option<&str>, index: usize, enabled: bool| {
                let artifact = Artifact::cached(store, spec);
                let location = format!(
                    "{} #{}{}",
                    group.unwrap_or("Standalone"),
                    index + 1,
                    if enabled { "" } else { " (disabled)" }
                );
                if let Artifact::Modio(id, file) = &artifact
                    && enabled
                    && mint_lib::mod_replacements::removal_for(spec).is_none()
                {
                    names.entry(*id).or_insert_with(|| {
                        store
                            .cached_modio_name(*id)
                            .or_else(|| {
                                spec.url
                                    .strip_prefix("https://mod.io/g/drg/m/")
                                    .and_then(|path| path.split(['#', '/']).next())
                                    .filter(|slug| !slug.is_empty())
                                    .map(|slug| slug.replace('-', " "))
                            })
                            .unwrap_or_else(|| "Unknown mod".to_owned())
                    });
                    versions
                        .entry(*id)
                        .or_default()
                        .entry(*file)
                        .or_default()
                        .push(location);
                }
                if enabled
                    && mint_lib::mod_replacements::removal_for(spec).is_none()
                    && store.awaiting_modio_metadata(spec)
                {
                    result.pending.push(spec.url.clone());
                }
                // Preserve the separate standalone check for enabled entries. Within a
                // group, a disabled duplicate is still a duplicate membership.
                if group.is_some() || enabled {
                    let scope = group.map(str::to_owned);
                    if let Some(first) = seen.insert((scope.clone(), artifact), index)
                        && first != index
                    {
                        result.duplicates.insert((scope.clone(), first));
                        result.duplicates.insert((scope, index));
                    }
                }
            };
        let rows = &data.profiles[profile].mods;
        let active = crate::state::folders::active_rows(rows);
        for (index, item) in rows.iter().enumerate() {
            match item {
                ModOrGroup::Individual(mc) => visit(&mc.spec, None, index, mc.enabled),
                ModOrGroup::Group { group_name, .. } => {
                    if let Some(group) = data.profiles[profile].groups.get(group_name) {
                        for (i, mc) in group.mods.iter().enumerate() {
                            visit(&mc.spec, Some(group_name), i, active[index] && mc.enabled);
                        }
                    }
                }
            }
        }
        for (id, files) in versions {
            if files.len() > 1 {
                result.version_conflicts.push(VersionConflict {
                    mod_id: id,
                    name: names
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| "Unknown mod".to_owned()),
                    files,
                });
            }
        }
        result.pending.sort_unstable();
        result.pending.dedup();
        // One O(n + d) pass *only when the mod-data or provider-metadata
        // revision changes*. The GUI just reads cached warnings every frame.
        result.overridden_pak_fixes = overridden_pak_fixes(data, profile, store);
        let members = enabled_members(data, profile);
        let enabled = DependencyIndex::from_specs(members.iter().map(|member| &member.spec));
        for member in members {
            let Some(info) = store.get_mod_info(&member.spec) else {
                continue;
            };
            let (ignored, missing): (Vec<_>, Vec<_>) = info
                .suggested_dependencies
                .into_iter()
                .filter(|dep| !enabled.contains(dep))
                // The same mod in any version, but not an alternative to it.
                .partition(|dep| {
                    member
                        .ignored_dependencies
                        .iter()
                        .any(|ignored| ignored.matches_identity(dep))
                });
            for (map, dependencies) in [
                (&mut result.missing_dependencies, missing),
                (&mut result.ignored_dependencies, ignored),
            ] {
                if !dependencies.is_empty() {
                    map.entry(member.group_entry_id.clone())
                        .or_default()
                        .insert(member.mod_id.clone(), dependencies);
                }
            }
        }
        result
    }
}

#[cfg(test)]
#[path = "tests/dependency_cache_tests.rs"]
mod dependency_cache_tests;

#[cfg(test)]
#[path = "tests/large_profile_tests.rs"]
mod large_profile_tests;
#[cfg(test)]
mod tests;
