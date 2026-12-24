use dtnext_rules_core::{
    ext::{ext_read, ext_write},
    RuleResult,
};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChannelProgress {
    pub seen: BTreeSet<String>,
    pub favorites: BTreeSet<String>,
}

pub enum Change {
    Favorite { id: String, enabled: bool },
    Read { published: Vec<String> },
}

pub fn read(state: &mut PlayerState) -> RuleResult<ChannelProgress> {
    Ok(ext_read(state, &["rhodesChannel"])?.unwrap_or_default())
}

pub fn apply(state: &mut PlayerState, change: Change) -> RuleResult<ChannelProgress> {
    let mut data = read(state)?;
    let changed = match change {
        Change::Favorite { id, enabled: true } => data.favorites.insert(id),
        Change::Favorite { id, enabled: false } => data.favorites.remove(&id),
        Change::Read { published } => {
            let old = data.seen.len();
            data.seen.extend(published);
            data.seen.len() != old
        }
    };
    if changed {
        ext_write(state, &["rhodesChannel"], &data)?;
    }
    Ok(data)
}
