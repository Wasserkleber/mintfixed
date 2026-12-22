//! Read-only, detailed comparison of a simulated snapshot restoration.
use super::*;
use crate::state::{ModConfig, ModGroup};
use std::collections::BTreeSet;

type Preview = super::super::model::RestorePreview;

fn push(out: &mut Preview, group: Option<&str>, kind: &'static str, detail: String) {
    out.changes.push(super::super::model::RestorePreviewChange {
        group: group.map(str::to_owned),
        kind,
        detail,
    });
}

fn version(spec: &str) -> String {
    crate::providers::modio::pinned_file(spec).map_or_else(
        || "Latest".into(),
        |(_, file)| format!("Pinned (file {file})"),
    )
}

fn mod_changes(out: &mut Preview, group: Option<&str>, old: &ModConfig, new: &ModConfig) {
    let label = mod_label(&new.spec.url);
    if old.spec.url != new.spec.url {
        let detail = if config_key(&old.spec.url) == config_key(&new.spec.url)
            && crate::providers::modio::is_valid_modio_url(&new.spec.url)
            && version(&old.spec.url) != version(&new.spec.url)
        {
            format!(
                "{label} (version: {} to {})",
                version(&old.spec.url),
                version(&new.spec.url)
            )
        } else {
            format!("{} to {label} (source)", mod_label(&old.spec.url))
        };
        push(out, group, "Updated", detail);
    }
    if old.enabled != new.enabled {
        push(
            out,
            group,
            if new.enabled { "Enabled" } else { "Disabled" },
            label.clone(),
        );
    }
    if old.priority != new.priority {
        push(
            out,
            group,
            "Priority",
            format!("{label} (priority: {} to {})", old.priority, new.priority),
        );
    }
    if old.required != new.required {
        push(
            out,
            group,
            "Updated",
            format!("{label} (required: {} to {})", old.required, new.required),
        );
    }
    if old.description != new.description {
        push(
            out,
            group,
            "Updated",
            format!("{label} (description changed)"),
        );
    }
    if old.ignored_dependencies != new.ignored_dependencies {
        push(
            out,
            group,
            "Updated",
            format!("{label} (ignored dependencies changed)"),
        );
    }
}

fn row_identity(row: &ModOrGroup) -> &str {
    match row {
        ModOrGroup::Individual(mc) => &mc.id,
        ModOrGroup::Group { id, .. } => id,
    }
}

/// Where a folder sits, by the name of the folder around it.
fn location(rows: &[ModOrGroup], row: &ModOrGroup) -> String {
    rows.iter()
        .position(|other| std::ptr::eq(other, row))
        .and_then(|index| crate::state::folders::parent_index(rows, index))
        .and_then(|index| match &rows[index] {
            ModOrGroup::Group { group_name, .. } => Some(format!("\"{group_name}\"")),
            ModOrGroup::Individual(_) => None,
        })
        .unwrap_or_else(|| "the top level".to_owned())
}

fn row_label(row: &ModOrGroup) -> String {
    match row {
        ModOrGroup::Individual(mc) => mod_label(&mc.spec.url),
        ModOrGroup::Group { group_name, .. } => format!("Folder: {group_name}"),
    }
}

// Compare relative ranks, so adding/removing a row does not report a move
// for every subsequent mod.
fn order_changes(
    out: &mut Preview,
    group: Option<&str>,
    old: &[(&str, String)],
    new: &[(&str, String)],
) {
    let old_ranks: std::collections::BTreeMap<_, _> = old
        .iter()
        .filter(|(id, _)| new.iter().any(|(other, _)| other == id))
        .enumerate()
        .map(|(i, (id, _))| (*id, i))
        .collect();
    for (i, (id, label)) in new
        .iter()
        .filter(|(id, _)| old_ranks.contains_key(id))
        .enumerate()
    {
        let before = old_ranks[id];
        if before != i {
            push(
                out,
                group,
                "Reordered",
                format!("{label} ({} to {}, relative order)", before + 1, i + 1),
            );
        }
    }
}

fn group_changes(out: &mut Preview, name: &str, old: Option<&ModGroup>, new: &ModGroup) {
    let Some(old) = old else {
        push(out, Some(name), "Added", "Folder contents".into());
        for mc in &new.mods {
            push(out, Some(name), "Added", mod_label(&mc.spec.url));
        }
        return;
    };
    for mc in &old.mods {
        if !new.mods.iter().any(|other| other.id == mc.id) {
            push(out, Some(name), "Removed", mod_label(&mc.spec.url));
        }
    }
    for mc in &new.mods {
        if let Some(previous) = old.mods.iter().find(|other| other.id == mc.id) {
            mod_changes(out, Some(name), previous, mc);
        } else {
            push(out, Some(name), "Added", mod_label(&mc.spec.url));
        }
    }
    let a = old
        .mods
        .iter()
        .map(|mc| (mc.id.as_str(), mod_label(&mc.spec.url)))
        .collect::<Vec<_>>();
    let b = new
        .mods
        .iter()
        .map(|mc| (mc.id.as_str(), mod_label(&mc.spec.url)))
        .collect::<Vec<_>>();
    order_changes(out, Some(name), &a, &b);
}

pub(super) fn compare(before: &ModData_v0_1_0, after: &ModData_v0_1_0) -> Preview {
    let mut result = Preview::default();
    let old = &before.get_active_profile().mods;
    let new = &after.get_active_profile().mods;
    for row in old {
        if !new
            .iter()
            .any(|other| row_identity(other) == row_identity(row))
        {
            push(&mut result, None, "Removed", row_label(row));
        }
    }
    let mut compared = BTreeSet::new();
    for row in new {
        let previous = old
            .iter()
            .find(|other| row_identity(other) == row_identity(row));
        if let Some(previous) = previous {
            match (previous, row) {
                (ModOrGroup::Individual(a), ModOrGroup::Individual(b)) => {
                    mod_changes(&mut result, None, a, b);
                }
                (
                    ModOrGroup::Group {
                        group_name: a,
                        enabled: old_enabled,
                        ..
                    },
                    ModOrGroup::Group {
                        group_name: b,
                        enabled: new_enabled,
                        ..
                    },
                ) => {
                    let old_group = &before.get_active_profile().groups[a];
                    let new_group = &after.get_active_profile().groups[b];
                    if old_group.id != new_group.id {
                        push(
                            &mut result,
                            None,
                            "Updated",
                            format!("Folder: {a} to {b} (attachment)"),
                        );
                    } else {
                        let (from, to) = (location(old, previous), location(new, row));
                        if from != to {
                            push(
                                &mut result,
                                Some(b),
                                "Moved",
                                format!("Folder: from {from} to {to}"),
                            );
                        }
                        if old_enabled != new_enabled {
                            push(
                                &mut result,
                                Some(b),
                                if *new_enabled { "Enabled" } else { "Disabled" },
                                "Whole folder".into(),
                            );
                        }
                    }
                }
                _ => {
                    push(&mut result, None, "Removed", row_label(previous));
                    push(&mut result, None, "Added", row_label(row));
                }
            }
        } else {
            push(&mut result, None, "Added", row_label(row));
        }
        if let ModOrGroup::Group { group_name, .. } = row {
            let group = &after.get_active_profile().groups[group_name];
            if compared.insert(&group.id) {
                if let Some(tint) = &group.tint_color {
                    result.group_tints.insert(group_name.clone(), tint.clone());
                }
                let previous = before
                    .get_active_profile()
                    .groups
                    .values()
                    .find(|old| old.id == group.id);
                group_changes(&mut result, group_name, previous, group);
            }
        }
    }
    let a = old
        .iter()
        .map(|row| (row_identity(row), row_label(row)))
        .collect::<Vec<_>>();
    let b = new
        .iter()
        .map(|row| (row_identity(row), row_label(row)))
        .collect::<Vec<_>>();
    order_changes(&mut result, None, &a, &b);
    result
}
