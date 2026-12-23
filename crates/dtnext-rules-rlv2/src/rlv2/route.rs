use dtnext_rules_core::prelude::*;

/// A displayed destination is not a terminal result, even if the next boss is already known.
pub(in crate::rlv2) fn project_destination(player: &mut Value, ending: &str) -> bool {
    if player["toEnding"].as_str() == Some(ending) { return false; }
    player["toEnding"] = json!(ending);
    player["chgEnding"] = json!(true);
    true
}

pub(in crate::rlv2) fn notify_destination(player: &mut Value, ending: &str) -> Option<Value> {
    project_destination(player, ending).then(crate::rlv2::push::change_ending)
}

#[derive(Clone, Copy)]
pub(in crate::rlv2) enum RunTermination<'a> {
    Victory(&'a str),
    Defeat,
    Interrupted,
    Retreated,
    Abandoned,
    ActivityExpired,
}

impl RunTermination<'_> {
    pub(in crate::rlv2) fn success(self) -> i64 { i64::from(matches!(self, Self::Victory(_))) }
    pub(in crate::rlv2) fn cause(self) -> &'static str {
        match self {
            Self::Victory(_) => "victory", Self::Defeat => "defeat", Self::Interrupted => "interrupt",
            Self::Retreated => "retreat", Self::Abandoned => "abandon",
            Self::ActivityExpired => "activity_expired",
        }
    }
}
