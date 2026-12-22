use super::*;

impl ModData_v0_1_0 {
    pub fn get_active_profile(&self) -> &ModProfile_v0_1_0 {
        &self.profiles[&self.active_profile]
    }

    pub fn get_active_profile_mut(&mut self) -> &mut ModProfile_v0_1_0 {
        self.profiles.get_mut(&self.active_profile).unwrap()
    }

    /// Non-panicking alternative when the active profile may be stale.
    pub fn try_get_active_profile(&self) -> Option<&ModProfile_v0_1_0> {
        self.profiles.get(&self.active_profile)
    }
    pub fn try_get_active_profile_mut(&mut self) -> Option<&mut ModProfile_v0_1_0> {
        self.profiles.get_mut(&self.active_profile)
    }
    pub fn remove_active_profile(&mut self) {
        // At least one profile is required by existing callers.
        if self.profiles.len() <= 1 {
            return;
        }
        self.profiles.remove(&self.active_profile);
        if let Some(name) = self.profiles.keys().next() {
            self.active_profile = name.clone();
        }
    }
}

#[cfg(test)]
impl ModData_v0_1_0 {
    /// The "default" folder of the active profile, with a row, creating what is missing.
    pub(crate) fn default_folder(&mut self) -> &mut ModGroup {
        let profile = self.get_active_profile_mut();
        let attached = profile.mods.iter().any(
            |row| matches!(row, ModOrGroup::Group { group_name, .. } if group_name == "default"),
        );
        if !attached {
            let group = profile.groups.remove("default").unwrap_or_default();
            attach_group(profile, "default", group);
        }
        profile.groups.get_mut("default").unwrap()
    }

    /// Give every profile its own copy of the listed folders it has rows for.
    pub(crate) fn with_folders(mut self, folders: BTreeMap<String, ModGroup>) -> Self {
        for profile in self.profiles.values_mut() {
            for row in &profile.mods {
                if let ModOrGroup::Group { group_name, .. } = row
                    && let Some(group) = folders.get(group_name)
                {
                    profile.groups.insert(group_name.clone(), group.clone());
                }
            }
        }
        self
    }
}

// obake's versioned structs can't take #[derive(Default)] (it conflicts across versions).
#[allow(clippy::derivable_impls)]
impl Default for ModProfile_v0_0_0 {
    fn default() -> Self {
        Self { mods: Vec::new() }
    }
}
impl Default for ModProfile_v0_1_0 {
    fn default() -> Self {
        Self {
            id: new_id(),
            mods: Vec::new(),
            groups: BTreeMap::new(),
        }
    }
}
impl ModOrGroup {
    pub fn id(&self) -> &str {
        match self {
            Self::Group { id, .. } => id,
            Self::Individual(member) => &member.id,
        }
    }
}
impl ModProfile_v0_1_0 {
    /// An independent copy: changing it never changes the original.
    pub fn duplicate(&self) -> Self {
        let mut copy = self.clone();
        copy.id = new_id();
        let mut new_ids = HashMap::new();
        for row in &mut copy.mods {
            match row {
                ModOrGroup::Group { id, .. } => {
                    let old = std::mem::replace(id, new_id());
                    new_ids.insert(old, id.clone());
                }
                ModOrGroup::Individual(member) => {
                    member.id = new_id();
                }
            }
        }
        for group in copy.groups.values_mut() {
            *group = group.duplicate();
        }
        folders::remap_parents(&mut copy.mods, &new_ids);
        copy
    }

    /// Remove a row. A folder goes with everything inside it.
    pub(crate) fn remove_row(&mut self, index: usize) -> ModOrGroup {
        let (removed, contents) = folders::remove_row(&mut self.mods, index);
        for row in contents.iter().chain([&removed]) {
            if let ModOrGroup::Group { group_name, .. } = row {
                self.groups.remove(group_name);
            }
        }
        removed
    }

    /// The row of a folder.
    pub(crate) fn folder_index(&self, name: &str) -> Option<usize> {
        self.mods.iter().position(
            |row| matches!(row, ModOrGroup::Group { group_name, .. } if group_name == name),
        )
    }

    /// The names of a folder and of every folder inside it.
    pub(crate) fn folder_and_inside(&self, name: &str) -> Vec<String> {
        let Some(index) = self.folder_index(name) else {
            return Vec::new();
        };
        let inside = folders::descendants(&self.mods, index);
        inside
            .into_iter()
            .chain([index])
            .filter_map(|index| match &self.mods[index] {
                ModOrGroup::Group { group_name, .. } => Some(group_name.clone()),
                ModOrGroup::Individual(_) => None,
            })
            .collect()
    }

    /// How many mods a folder row holds, including the folders inside it, and how many folders
    /// are inside it.
    pub(crate) fn folder_contents(&self, index: usize) -> (usize, usize) {
        let inside = folders::descendants(&self.mods, index);
        let mods = inside
            .iter()
            .chain([&index])
            .filter_map(|index| match self.mods.get(*index)? {
                ModOrGroup::Group { group_name, .. } => self.groups.get(group_name),
                ModOrGroup::Individual(_) => None,
            })
            .map(|group| group.mods.len())
            .sum();
        (mods, inside.len())
    }

    /// Repair nesting and drop folders without a row.
    pub(crate) fn tidy(&mut self) {
        folders::tidy(&mut self.mods);
        let used: std::collections::HashSet<_> = self
            .mods
            .iter()
            .filter_map(|row| match row {
                ModOrGroup::Group { group_name, .. } => Some(group_name.as_str()),
                ModOrGroup::Individual(_) => None,
            })
            .collect();
        self.groups.retain(|name, _| used.contains(name.as_str()));
    }

    /// `name`, or the first free "name (2)", "name (3)"… in this profile.
    pub(crate) fn free_folder_name(&self, name: &str) -> String {
        std::iter::once(name.to_owned())
            .chain((2..).map(|n| format!("{name} ({n})")))
            .find(|name| !self.groups.contains_key(name))
            .expect("unbounded names")
    }
}
impl ModGroup {
    /// The same folder contents with fresh identities.
    pub(crate) fn duplicate(&self) -> Self {
        Self {
            id: new_id(),
            mods: self.mods.iter().map(ModConfig::duplicate).collect(),
            ..self.clone()
        }
    }
}
