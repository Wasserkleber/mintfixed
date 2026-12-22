pub(crate) mod palette;

use super::*;

impl Default for ModGroup {
    fn default() -> Self {
        Self {
            tint_color: None,
            id: new_id(),
            description: None,
            mods: Vec::new(),
        }
    }
}

/// Put a folder at the top of a profile under a name that is still free there.
pub(crate) fn attach_group(profile: &mut ModProfile_v0_1_0, name: &str, group: ModGroup) {
    profile.groups.insert(name.to_owned(), group);
    profile.mods.insert(
        0,
        ModOrGroup::Group {
            id: crate::state::new_id(),
            group_name: name.into(),
            enabled: true,
            parent: None,
        },
    );
}

#[cfg(test)]
mod group_tint_serialization_tests {
    use super::ModGroup;

    #[test]
    fn chosen_tint_survives_serialization_and_legacy_groups_default_to_none() {
        let group = ModGroup {
            tint_color: Some("red".to_owned()),
            ..Default::default()
        };
        let value = serde_json::to_value(&group).unwrap();
        assert_eq!(
            value.get("tint_color").and_then(|v| v.as_str()),
            Some("red")
        );
        let decoded: ModGroup = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(decoded.tint_color.as_deref(), Some("red"));

        let mut legacy = value;
        legacy.as_object_mut().unwrap().remove("tint_color");
        let decoded: ModGroup = serde_json::from_value(legacy).unwrap();
        assert!(decoded.tint_color.is_none());
    }
}
