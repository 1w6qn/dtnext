use super::{
    COMPLETE_STATE, PENDING_BATTLE, STAGE_TABLE, STAGES_CONTAINER, StandardBattleFinishOutcome,
    StandardBattleStage, ext_set, grant_rewards, resolve_player_stage_at, resolve_stage_at,
    stage_conditions_satisfied, stage_progress,
};
use dtnext_rules_core::activity::stage_state;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::merge_items;
use dtnext_state::DungeonStageField;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const RECEIPT: &str = "mainlineCompatibility";
const DIFFICULTY_ENUM: &str = "enum__Torappu_StageDiffGroup";
const STAGE_TYPE_ENUM: &str = "enum__Torappu_StageType";

#[derive(Default)]
struct LinkIndex(BTreeMap<String, Option<Link>>);

struct Link {
    lower: String,
    selected_rank: &'static str,
    lower_rank: &'static str,
}

impl LinkIndex {
    fn load(package: &Package) -> Self {
        let mut links = BTreeMap::new();
        for (_, row) in package.indexed_records(STAGE_TABLE, "DiffGroupTable") {
            let (Some(easy), Some(normal)) =
                (row.nonempty_str("EasyId"), row.nonempty_str("NormalId"))
            else {
                continue;
            };
            if easy == normal {
                continue;
            }
            let tough = row.nonempty_str("ToughId").filter(|&id| id != normal && id != easy);
            for (selected, lower, selected_rank, lower_rank) in
                [(Some(normal), easy, "NORMAL", "EASY"), (tough, normal, "TOUGH", "NORMAL")]
            {
                let Some(selected) = selected else { continue };
                // Do not pick an arbitrary group when the package gives a stage multiple links.
                links.entry(selected.to_owned()).and_modify(|link| *link = None)
                    .or_insert_with(|| Some(Link { lower: lower.to_owned(), selected_rank, lower_rank }));
            }
        }
        Self(links)
    }
}

fn authored_lower(
    package: &Package, selected: &StandardBattleStage, now: i64,
) -> Option<StandardBattleStage> {
    let selected_row = package.record(STAGE_TABLE, STAGES_CONTAINER, &selected.stage_id)?;
    let selected_rank = package.enum_name(DIFFICULTY_ENUM, selected_row.native_enum_i32("DiffGroup")?)?;
    if !matches!(selected_rank, "NORMAL" | "TOUGH") {
        return None;
    }
    let rule = dtnext_rules_core::gamedata::root(package)?.nonempty_str("MainlineCompatibleDesc")?;
    if !["对应更低作战环境未获得三星评价", "将自动开启", "同时消耗", "会同步作战进度"]
        .into_iter().all(|clause| rule.contains(clause))
    {
        return None;
    }
    let index = package.cached_projection(|| LinkIndex::load(package));
    let link = index.0.get(&selected.stage_id)?.as_ref()?;
    if link.selected_rank != selected_rank {
        return None;
    }
    let row = package.record(STAGE_TABLE, STAGES_CONTAINER, &link.lower)?;
    let eligible_row = |row: Record<'_>| {
        row.native_enum_i32("StageType").and_then(|kind| package.enum_name(STAGE_TYPE_ENUM, kind))
            .is_some_and(|kind| matches!(kind, "MAIN" | "SUB"))
            && row.native_bool("IsStoryOnly") == Some(false)
            && row.nonempty_str("LevelId").is_some()
    };
    if !eligible_row(selected_row) || !eligible_row(row)
        || selected_row.str("StageId") != Some(selected.stage_id.as_str())
        || selected_row.str("ZoneId") != Some(selected.zone_id.as_str())
        || selected_row.native_enum_i32("ApCost") != Some(selected.ap_cost)
        || row.str("StageId") != Some(link.lower.as_str())
        || row.str("ZoneId") != Some(selected.zone_id.as_str())
        || package.enum_name(DIFFICULTY_ENUM, row.native_enum_i32("DiffGroup")?) != Some(link.lower_rank)
    {
        return None;
    }
    let lower = resolve_stage_at(package, &link.lower, now)?;
    (lower.stage_id == link.lower && lower.zone_id == selected.zone_id
        && row.native_enum_i32("ApCost") == Some(lower.ap_cost)
        && row.native_enum_i32("ApFailReturn") == Some(lower.ap_fail_return))
        .then_some(lower)
}

pub(super) struct Quote {
    pub(super) lower: StandardBattleStage,
}

impl Quote {
    pub(super) fn supports_sync(&self) -> bool {
        // The current standard request cannot identify a paid-compatible start.
        // Never charge or settle the paid lower environment without that evidence.
        self.lower.ap_cost == 0 && self.lower.ap_fail_return == 0
    }

    pub(super) fn freeze(self, state: &mut PlayerState) -> RuleResult {
        RuleError::internal_if(!self.supports_sync(), "未确认的主线兼容费用不能写入开战凭证")?;
        let receipt = Receipt { stage: self.lower.stage_id, ap: self.lower.ap_cost };
        ext_set(state, &["battle", PENDING_BATTLE, RECEIPT], serde_json::to_value(receipt)?)?;
        Ok(())
    }
}

pub(super) fn quote(
    state: &mut PlayerState, package: &Package, selected: &StandardBattleStage, now: i64,
) -> Option<Quote> {
    let lower = authored_lower(package, selected, now)?;
    if stage_state(state, &lower.stage_id) >= COMPLETE_STATE
        || !stage_conditions_satisfied(state, &lower.unlock_conditions)
        || !matches!(resolve_player_stage_at(state, package, &lower.stage_id, now), Some((_, None)))
    {
        return None;
    }
    Some(Quote { lower })
}

#[derive(Deserialize, Serialize)]
struct Receipt {
    stage: String,
    ap: i64,
}

/// Only a settled three-star manual battle may synchronize its frozen lower
/// environment. Do not simulate a second battle or copy its battle statistics.
pub(super) fn sync_completed(
    state: &mut PlayerState, package: &Package, selected: &StandardBattleStage,
    pending: &Value, started_at: i64, now: i64, outcome: &mut StandardBattleFinishOutcome,
) -> RuleResult {
    let Some(raw) = pending.get(RECEIPT) else { return Ok(()) };
    let receipt = Receipt::deserialize(raw)?;
    let lower = authored_lower(package, selected, started_at)
        .filter(|stage| stage.stage_id == receipt.stage && stage.ap_cost == receipt.ap
            && receipt.ap == 0 && stage.ap_fail_return == 0)
        .or_internal("主线兼容开战凭证与原包档位或费用不一致")?;
    let mut progress = state.dungeon_stage_entry_with_defaults(&lower.stage_id)?;
    let before = progress.get(DungeonStageField::State);
    if before >= COMPLETE_STATE {
        return Ok(());
    }
    progress.set(DungeonStageField::State, COMPLETE_STATE);
    let count = progress.get(DungeonStageField::CompleteTimes).saturating_add(1);
    progress.set(DungeonStageField::CompleteTimes, count);
    state.put_dungeon_stage_entry(progress)?;
    for unlocked in stage_progress::on_stage_clear(state, package, &lower.stage_id, COMPLETE_STATE, now)? {
        if !outcome.unlock_stages.contains(&unlocked) {
            outcome.unlock_stages.push(unlocked);
        }
    }

    let mut first = lower.first_rewards;
    if before < 2 {
        first.extend(lower.first_pass_rewards);
    }
    if first.iter().any(|reward| reward.count <= 0) || !lower.drop_entries.is_empty() {
        outcome.drop_coverage.get_or_insert_with(Default::default).unavailable += 1;
    }
    first.retain(|reward| reward.count > 0);
    if !first.is_empty() {
        merge_items(&mut outcome.first_rewards, grant_rewards(state, Some(package), now, &first)?);
    }
    Ok(())
}
