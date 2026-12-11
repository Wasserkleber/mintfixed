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
        || format!("{kind}: {}", compact_history_detail(&detail))
            .to_lowercase()
            .contains(query)
        || group_affected_mods(change).is_some_and(|mods| affected_matches(mods, query))
}

pub(super) fn affected_matches(mods: &[String], query: &str) -> bool {
    mods.iter().any(|name| {
        name.to_lowercase().contains(query)
            || compact_history_detail(name).to_lowercase().contains(query)
    })
}

#[cfg(test)]
mod compact_search_tests {
    use super::*;

    #[test]
    fn history_search_matches_original_source_and_compact_name() {
        let source = "https://mod.io/g/drg/m/unified-ui#3813360/5688789";
        let change = Change::AddedToList(source.into());
        assert!(matches_filter(&change, "unified ui", false));
        assert!(matches_filter(&change, "added: unified ui", false));
        assert!(matches_filter(&change, "5688789", false));
        assert!(affected_matches(&[source.to_owned()], "unified ui"));
        assert!(!matches_filter(&change, "unified ui", true));
    }
}
