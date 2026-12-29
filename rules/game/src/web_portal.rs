pub mod rhodes_channel;

use dtnext_data::Package;
use dtnext_rules_core::{
    ext::{ext_read, ext_write},
    RuleResult,
};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bulletin {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}
impl Bulletin {
    pub fn active(&self, now: i64) -> bool {
        (self.start..=self.end.max(self.reward_end)).contains(&now)
    }
}
pub fn bulletins(package: &Package) -> Option<Vec<Bulletin>> {
    let mut rows = Vec::new();
    for key in package.keys("activity_table", "BasicInfo")? {
        let Some(row) = package.activity_info(&key) else {
            continue;
        };
        if row.bool("DisplayOnHome") != Some(true) {
            continue;
        }
        let (Some(title), Some(start), Some(end)) =
            (row.str("Name"), row.i64("StartTime"), row.i64("EndTime"))
        else {
            continue;
        };
        if title.is_empty() || start <= 0 || end <= start {
            continue;
        }
        let Some(reward_end) = row.i64("RewardEndTime") else { continue };
        rows.push(Bulletin {
            id: format!("{key}:{start}"),
            title: title.to_owned(),
            start,
            end,
            reward_end: reward_end.max(end),
        });
    }
    rows.sort_unstable_by(|a, b| b.start.cmp(&a.start).then_with(|| a.id.cmp(&b.id)));
    Some(rows)
}

pub fn announcement_versions(package: Option<&Package>, popup: &[u8], now: i64) -> (String, String) {
    use dtnext_rules_core::random::{fnv1a, fnv1a_from, FNV_OFFSET};
    struct Announcements(Vec<Bulletin>);
    let mut version = FNV_OFFSET;
    if let Some(pkg) = package {
        let rows = pkg.cached_projection(|| Announcements(bulletins(pkg).unwrap_or_default()));
        for row in rows.0.iter().filter(|row| row.active(now)) {
            version = fnv1a_from(version, &[
                row.id.as_bytes(), row.title.as_bytes(), &row.end.to_le_bytes(),
                &row.reward_end.to_le_bytes(), &[u8::from(now > row.end)],
            ]);
        }
    }
    (version.to_string(), fnv1a(&[popup]).to_string())
}
const SEEN: &[&str] = &["webPortal", "bulletinSeen"];
pub fn bulletin_seen(state: &mut PlayerState, read: Vec<String>) -> RuleResult<BTreeSet<String>> {
    let mut seen: BTreeSet<String> = ext_read(state, SEEN)?.unwrap_or_default();
    let before = seen.len();
    seen.extend(read);
    if before != seen.len() {
        ext_write(state, SEEN, &seen)?;
    }
    Ok(seen)
}
