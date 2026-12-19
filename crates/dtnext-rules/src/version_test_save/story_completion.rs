use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{story_review::{self, REVIEWS_CONTAINER, STORY_REVIEW_TABLE}, RuleError};

/// Called only by the authored full-progress template. Closed chapters and
/// actual player-dependent or unproven paths are left for regular play.
pub(super) fn seed(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(), RuleError> {
    let mut groups = package.keys(STORY_REVIEW_TABLE, REVIEWS_CONTAINER).unwrap_or_default();
    groups.sort_unstable();
    let mut pending = Vec::new();
    for group_id in &groups {
        if let Some(entries) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id)
            .and_then(|record| record.list("InfoUnlockDatas"))
        {
            for i in 0..entries.len() {
                if let Some(id) = entries.table(i).and_then(|row| row.str("StoryId")) {
                    pending.push((group_id.as_str(), id));
                }
            }
        }
    }
    let mut seeded_groups = std::collections::BTreeSet::new();
    loop {
        let mut progress = false;
        let mut next = Vec::new();
        for (group, id) in pending {
            if story_review::seed_authored_template_plot(state, package, now, group, id)? {
                progress = true;
                seeded_groups.insert(group);
            } else {
                next.push((group, id));
            }
        }
        if !progress || next.is_empty() { break; }
        pending = next;
    }
    for group in seeded_groups {
        // The normal handler requires the complete native set and de-duplicates
        // the claim. Unread archive flags are not rewritten as viewing records.
        story_review::reward_group(state, Some(package), now, group)?;
    }
    Ok(())
}
