use super::*;

pub(super) fn matches_filter(change: &Change, query: &str, reversible_only: bool) -> bool {
    if reversible_only
        && !matches!(change, Change::Reversible(action) if action.reverted_at.is_none())
    {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    let (kind, detail) = change_display(change);
    format!("{kind}: {detail}").to_lowercase().contains(query)
        || group_affected_mods(change).is_some_and(|mods| affected_matches(mods, query))
}

pub(super) fn affected_matches(mods: &[String], query: &str) -> bool {
    mods.iter().any(|name| name.to_lowercase().contains(query))
}
