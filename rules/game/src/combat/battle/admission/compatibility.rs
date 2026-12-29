use super::super::{
    COMPLETE_STATE, PENDING_BATTLE, STAGE_TABLE, StandardBattleStage, ext_set, resolve_stage_at,
};
use dtnext_rules_core::activity::stage_state;
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

const RECEIPT: &str = "mainlineCompatibility";

#[derive(Default)]
pub(in super::super) struct Links<T = StandardBattleStage> {
    pub stages: Vec<T>,
    pub first_only: bool,
}

impl Links {
    pub fn paid(&self) -> &[StandardBattleStage] {
        if self.first_only { &[] } else { &self.stages }
    }
}

struct LinkIndex(BTreeMap<String, Links<String>>);

impl LinkIndex {
    fn load(package: &Package) -> Self {
        let mut links = BTreeMap::new();
        for (_, row) in package.indexed_records(STAGE_TABLE, "DiffGroupTable") {
            let mut lower = Vec::<String>::new();
            for field in ["EasyId", "NormalId", "ToughId"] {
                let Some(id) = row.nonempty_str(field) else { continue };
                if lower.iter().any(|stage| stage == id) { continue; }
                if !lower.is_empty() {
                    links.insert(id.to_owned(), Links {
                        stages: lower.iter().rev().cloned().collect(),
                        first_only: false,
                    });
                }
                lower.push(id.to_owned());
            }
        }
        let rows = package.root(STAGE_TABLE).and_then(|root| root.list("SixStarCompatibleInfo"));
        for (id, info) in dtnext_data::record::key_values(rows) {
            if info.str("StageId") != Some(id)
                || info.enum_name("DropType", "enum__Torappu_SixStarStageCompatibleDropType") != Some("COMPLETE_ONLY")
                || info.i64("ApCost") != Some(0) || info.i64("ApFailReturn") != Some(0)
            {
                continue;
            }
            let Some(hard) = package.stage(id).and_then(|row| row.nonempty_str("SixStarStageId")) else {
                continue;
            };
            links.insert(hard.to_owned(), Links { stages: vec![id.to_owned()], first_only: true });
        }
        Self(links)
    }
}

// 险地没有独立样本时，只复用同一关卡、同消耗、同掉落清单的常规样本。
pub(in super::super) fn sample_source(
    package: &Package, selected: &StandardBattleStage, now: i64,
) -> Option<String> {
    let index = package.cached_projection(|| LinkIndex::load(package));
    let link = index.0.get(&selected.stage_id).filter(|link| link.first_only)?;
    let regular = resolve_stage_at(package, link.stages.first()?, now)?;
    (selected.zone_id == regular.zone_id
        && selected.ap_cost == regular.ap_cost
        && selected.drop_entries == regular.drop_entries).then_some(regular.stage_id)
}

pub(in super::super) fn quote(
    state: &mut PlayerState, package: &Package, selected: &StandardBattleStage, now: i64,
) -> RuleResult<Links> {
    let index = package.cached_projection(|| LinkIndex::load(package));
    let Some(lower) = index.0.get(&selected.stage_id) else { return Ok(Links::default()) };
    let stages = lower.stages.iter()
        .filter(|id| stage_state(state, id) < COMPLETE_STATE)
        .map(|id| {
            resolve_stage_at(package, id, now)
                .filter(|stage| stage.zone_id == selected.zone_id)
                .or_internal("主线兼容环境缺少同区域关卡")
        })
        .collect::<RuleResult<_>>()?;
    Ok(Links { stages, first_only: lower.first_only })
}

// 兼容由关卡组和开战时的评级决定，结算不能用更新后的进度重新选档。
pub(in super::super) fn freeze(state: &mut PlayerState, linked: &Links) -> RuleResult {
    let Some((first, rest)) = linked.stages.split_first() else { return Ok(()) };
    let receipt = json!({
        "stage": first.stage_id, "ap": first.ap_cost, "firstOnly": linked.first_only,
        "additional": rest.iter().map(|stage| (&stage.stage_id, stage.ap_cost)).collect::<Vec<_>>(),
    });
    ext_set(state, &["battle", PENDING_BATTLE, RECEIPT], receipt)?;
    Ok(())
}

#[derive(serde::Deserialize)]
struct Receipt {
    stage: String,
    ap: i64,
    #[serde(rename = "firstOnly", default)]
    first_only: bool,
    #[serde(default)]
    additional: Vec<(String, i64)>,
}

pub(in super::super) fn restore(
    package: &Package, pending: &Value, started_at: i64,
) -> RuleResult<Links> {
    let Some(raw) = pending.get(RECEIPT) else { return Ok(Links::default()) };
    let Receipt { stage, ap, first_only, additional } = serde::Deserialize::deserialize(raw)?;
    let stages = std::iter::once((stage, ap)).chain(additional)
        .map(|(id, cost)| {
            resolve_stage_at(package, &id, started_at)
                .filter(|stage| stage.ap_cost == cost)
                .or_internal("主线兼容开战凭证与原包档位或费用不一致")
        })
        .collect::<RuleResult<_>>()?;
    Ok(Links { stages, first_only })
}
