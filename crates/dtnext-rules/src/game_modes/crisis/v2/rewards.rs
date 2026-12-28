mod definition;
mod missions;
mod settlement;

use dtnext_rules_core::prelude::*;

use super::{v2_check_entry, CrisisTables};
use missions::MissionMap;

const COIN_TYPE: &str = "CRS_SHOP_COIN_V2";
const COIN_ID: &str = "CRISIS_SHOP_COIN_V2";

fn invalid_reward() -> RuleError {
    RuleError::internal("危机合约 V2 奖励定义缺失、无效或暂不支持")
}

#[derive(Debug, Clone, Default)]
pub struct CrisisEmptyOutcome {
    pub items: Vec<GrantedItem>,
    pub changed: bool,
}

pub fn v2_confirm_missions(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    map_id: Option<&str>,
    missions: &Value,
) -> RuleResult<CrisisEmptyOutcome> {
    v2_check_entry(state)?;
    let Some(missions) = missions.as_array().filter(|list| !list.is_empty()) else {
        return Ok(CrisisEmptyOutcome::default());
    };
    let Some(map) = MissionMap::open(tables, now, map_id.unwrap_or_default().trim()) else {
        return Ok(CrisisEmptyOutcome::default());
    };

    let mut draft = state.fork();
    let Some(rewards) = map.claim(&mut draft, package, missions)? else {
        return Ok(CrisisEmptyOutcome::default());
    };
    let items = settlement::grant(&mut draft, package, now, rewards)?;
    draft.record_rule("领取危机合约作战节点奖励并排除已过期的物品");
    *state = draft;
    Ok(CrisisEmptyOutcome {
        items,
        changed: true,
    })
}
