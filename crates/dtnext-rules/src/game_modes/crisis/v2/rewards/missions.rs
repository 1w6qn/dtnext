use std::collections::BTreeSet;

use dtnext_rules_core::prelude::*;

use super::super::{
    child, json_i64, json_str, progress, CrisisTables, MapKind, CRISIS_V2_STATE_CLAIMED,
    CRISIS_V2_STATE_READY, ROOT,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MissionKind {
    RunePack,
    Challenge,
    Treasure,
}

impl MissionKind {
    fn parse(mission: &Value) -> Option<Self> {
        let kind = mission.get("type")?;
        match (kind.as_i64(), kind.as_str()) {
            (Some(0), _) | (_, Some("RUNEPACK")) => Some(Self::RunePack),
            (Some(1), _) | (_, Some("CHALLENGE")) => Some(Self::Challenge),
            (Some(2), _) | (_, Some("TREASURE")) => Some(Self::Treasure),
            _ => None,
        }
    }

    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::RunePack => ("bagDataMap", "runePack"),
            Self::Challenge => ("challengeNodeDataMap", "challenge"),
            Self::Treasure => ("rewardNodeDataMap", "reward"),
        }
    }
}

pub(super) struct MissionMap<'a> {
    season_id: &'a str,
    map_id: &'a str,
    kind: MapKind,
    detail: &'a Value,
    limited_open: bool,
}

impl<'a> MissionMap<'a> {
    pub(super) fn open(tables: &'a CrisisTables, now: i64, map_id: &'a str) -> Option<Self> {
        let info = tables.v2_info()?;
        let season_id = json_str(info, "seasonId");
        let schedule = &tables.v2_schedule;
        if season_id.is_empty() || map_id.is_empty() || !schedule.shop_open(now) {
            return None;
        }
        let stage = &info["mapStageDataMap"][map_id];
        if schedule.shift_time(json_i64(stage, "startTime")) > now {
            return None;
        }
        Some(Self {
            season_id,
            map_id,
            limited_open: schedule.limited_rewards_open(stage, now),
            kind: MapKind::lookup(info, map_id)?,
            detail: child(child(info, "mapDetailDataMap")?, map_id)?,
        })
    }

    pub(super) fn claim(
        &self,
        draft: &mut PlayerState,
        package: Option<&Package>,
        missions: &[Value],
    ) -> RuleResult<Option<Vec<RewardBundle>>> {
        let record: &[&str] = match self.kind {
            MapKind::Permanent => &[ROOT, "seasons", self.season_id, "permanent"],
            MapKind::Temporary => &[ROOT, "seasons", self.season_id, "temporary", self.map_id],
        };
        let mut path = Vec::with_capacity(record.len() + 3);
        path.extend_from_slice(record);
        let mut seen = BTreeSet::new();
        let mut claimed = None;
        for mission in missions {
            let id = json_str(mission, "id");
            let Some(kind) = MissionKind::parse(mission) else {
                continue;
            };
            if id.is_empty()
                || (self.kind == MapKind::Temporary && kind != MissionKind::Challenge)
                || !seen.insert((kind, id))
            {
                continue;
            }
            let (definition_key, state_key) = kind.keys();
            let Some(node) = child(self.detail, definition_key).and_then(|nodes| nodes.get(id))
            else {
                continue;
            };
            path.truncate(record.len());
            path.extend([state_key, id]);
            if kind == MissionKind::Treasure {
                path.push("state");
            }
            if draft.get_i64(&path) != Some(CRISIS_V2_STATE_READY) {
                continue;
            }

            // 限时奖励全部过期的节点仍要标记已领取。
            let rewards = kind.rewards(node, package, self.limited_open)?;
            claimed.get_or_insert_with(Vec::new).extend(rewards);
            progress::write(draft, &path, json!(CRISIS_V2_STATE_CLAIMED))?;
        }
        Ok(claimed)
    }
}
