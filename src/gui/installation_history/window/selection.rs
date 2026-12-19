use super::*;

pub(super) fn same_record(a: &Entry, b: &Entry) -> bool {
    a.id == b.id
        && a.same_snapshot(b)
        && a.profile_id == b.profile_id
        && a.global == b.global
        && a.unix_seconds == b.unix_seconds
        && a.mintfixed_version == b.mintfixed_version
        && a.changes.len() == b.changes.len()
        && a.changes.iter().zip(&b.changes).all(|(a, b)| match (a, b) {
            (Change::Reversible(a), Change::Reversible(b)) => {
                if a == b {
                    true
                } else {
                    let mut a = (**a).clone();
                    let mut b = (**b).clone();
                    a.reverted_at = None;
                    b.reverted_at = None;
                    a == b
                }
            }
            _ => a == b,
        })
}

pub(super) fn toggle_selection(selected: Option<usize>, clicked: usize) -> Option<usize> {
    (selected != Some(clicked)).then_some(clicked)
}

pub(super) fn restore_selection(
    old: &[Entry],
    selected: Option<usize>,
    new: &[Entry],
) -> Option<usize> {
    let previous = selected.and_then(|index| old.get(index))?;
    let mut matching = new
        .iter()
        .enumerate()
        .filter(|(_, entry)| same_record(previous, entry));
    let (index, _) = matching.next()?;
    // Never claim we preserved a specific occurrence if two records are identical.
    matching.next().is_none().then_some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(timestamp: u64, name: &str) -> Entry {
        serde_json::from_value(serde_json::json!({
            "unix_seconds": timestamp,
            "mintfixed_version": "test",
            "changes": [{"Added": name}]
        }))
        .unwrap()
    }

    #[test]
    fn clicking_selected_snapshot_deselects_it() {
        assert_eq!(toggle_selection(None, 2), Some(2));
        assert_eq!(toggle_selection(Some(2), 2), None);
        assert_eq!(toggle_selection(Some(2), 3), Some(3));
    }

    #[test]
    fn history_selection_survives_append_and_retention() {
        let old = vec![entry(1, "a"), entry(2, "b"), entry(2, "c")];
        let new = vec![entry(2, "b"), entry(2, "c"), entry(3, "d")];
        assert_eq!(restore_selection(&old, Some(1), &new), Some(0));
        assert_eq!(restore_selection(&old, Some(2), &new), Some(1));
        assert_eq!(restore_selection(&old, Some(0), &new), None);
        assert_eq!(restore_selection(&old, None, &new), None);
    }

    #[test]
    fn history_selection_does_not_guess_identical_records() {
        let old = vec![entry(2, "a")];
        let new = vec![entry(2, "a"), entry(2, "a")];
        assert_eq!(restore_selection(&old, Some(0), &new), None);
    }
    #[test]
    fn selection_is_not_transferred_to_another_profile() {
        let mut a = entry(1, "same");
        a.profile_id = Some("one".into());
        let mut b = a.clone();
        b.profile_id = Some("two".into());
        assert_eq!(restore_selection(&[a], Some(0), &[b]), None);
    }
}
