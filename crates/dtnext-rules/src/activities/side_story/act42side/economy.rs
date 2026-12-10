use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

pub(crate) use super::content::RERUN;
use super::content::{ORIGINAL, TYPE, edition_at};
use crate::battle::{COMPLETE_STATE, StandardBattleStage};
use crate::{RewardBundle, RuleError};

pub(crate) const ORIGINAL_SHOP: &str = "shop_act42side";
pub(crate) const RERUN_SHOP: &str = "shop_act42sre";
pub(crate) const RETRO: &str = "permanent_sidestory_32_The_Masses_Travels";
pub(crate) const ORIGINAL_COIN: &str = "act42side_token_pacifier";
pub(crate) const RERUN_COIN: &str = "act42side_token_pacifier_rep_1";
const STAGE_PREFIX: &str = "act42side_";
// PRTS「众生行记」r448226、复刻 r448229：两期均为这五位干员，通关信赖提升 50%。
pub(super) const FAVOR: [&str; 5] = [
    "char_1041_angel2",
    "char_4193_lemuen",
    "char_4194_rmixer",
    "char_4187_graceb",
    "char_4188_confes",
];

fn shop(edition: &str) -> Option<&'static str> {
    match edition {
        ORIGINAL => Some(ORIGINAL_SHOP),
        RERUN => Some(RERUN_SHOP),
        _ => None,
    }
}

pub(crate) fn sync_currency(state: &mut PlayerState, edition: &str) -> Result<(), RuleError> {
    if let Some(shop) = shop(edition) {
        credit_currency(state, edition, shop, 0)?;
    }
    Ok(())
}

fn currency_balance(state: &mut PlayerState, edition: &str) -> Result<i64, RuleError> {
    let shop = shop(edition).ok_or_else(|| RuleError::internal("甜梦会堂活动期无效"))?;
    let shop_balance = state.get_i64(&["tshop", shop, "coin"]);
    let activity_balance = state.get_i64(&["activity", TYPE, edition, "coin"]);
    // 甜梦会堂负责扣款，导入存档已有商店余额时据此修正活动镜像。
    let balance = shop_balance.or(activity_balance).unwrap_or(0);
    if balance < 0 {
        return Err(RuleError::internal("甜梦会堂余额无效"));
    }
    Ok(balance)
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let (edition, shop) = match reward.id.as_str() {
        ORIGINAL_COIN => (ORIGINAL, ORIGINAL_SHOP),
        RERUN_COIN => (RERUN, RERUN_SHOP),
        _ => return Ok(false),
    };
    credit_currency(state, edition, shop, reward.count)?;
    Ok(true)
}

fn credit_currency(
    state: &mut PlayerState,
    edition: &str,
    shop: &str,
    count: i64,
) -> Result<(), RuleError> {
    let shop_path = ["tshop", shop, "coin"];
    let activity_path = ["activity", TYPE, edition, "coin"];
    let balance = currency_balance(state, edition)?
        .checked_add(count)
        .filter(|&balance| balance >= 0)
        .ok_or_else(|| RuleError::internal("甜梦会堂余额无效"))?;
    if !state.contains(&["tshop", shop]) {
        state.set_value(&["tshop", shop], json!({"info": [], "progressInfo": {}}))?;
    }
    if state.get_i64(&shop_path) != Some(balance) {
        state.set_i64(&shop_path, balance)?;
    }
    // 开战后先发关卡奖励，再初始化完整的工坊状态。
    if state.get_i64(&activity_path) != Some(balance)
        && state.contains(&["activity", TYPE, edition])
    {
        state.set_i64(&activity_path, balance)?;
    }
    Ok(())
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage.starts_with(STAGE_PREFIX)
        && edition_at(package, now, false).is_none()
        && package
            .record("retro_table", "RetroActList", RETRO)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
        && package.record("retro_table", "StageList", stage).is_some()
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage.starts_with(STAGE_PREFIX) {
        return None;
    }
    let Some(edition) = edition_at(package, now, false) else {
        return Some(retro_stage(package, stage, now));
    };
    Some(
        package
            .record("stage_table", "Stages", stage)
            .and_then(|row| row.str("ZoneId"))
            .and_then(|zone| {
                zone.strip_prefix(RERUN)
                    .or_else(|| zone.strip_prefix(ORIGINAL))
            })
            .and_then(|suffix| {
                package.record("zone_table", "ZoneValidInfo", &format!("{edition}{suffix}"))
            })
            .is_some_and(|row| {
                matches!((row.i64("StartTs"), row.i64("EndTs")),
                    (Some(start), Some(end)) if (start..=end).contains(&now))
            }),
    )
}

pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
    if stage.stage_id.starts_with(STAGE_PREFIX) && edition_at(package, now, false) == Some(ORIGINAL)
    {
        if let Some(zone) = stage.zone_id.strip_prefix(RERUN) {
            stage.zone_id = format!("{ORIGINAL}{zone}");
        }
    }
}

impl super::Battle<'_> {
    pub(crate) fn favor_bonus(&self, char_id: &str) -> bool {
        self.edition.is_some() && FAVOR.contains(&char_id)
    }

    pub(crate) fn adjust_drops(
        &self,
        stage: &StandardBattleStage,
        rank: i64,
        first: &mut Vec<RewardBundle>,
        normal: &mut Vec<RewardBundle>,
    ) {
        let Some(suffix) = stage.stage_id.strip_prefix(STAGE_PREFIX) else {
            return;
        };
        first.retain(|reward| !matches!(reward.id.as_str(), ORIGINAL_COIN | RERUN_COIN));
        normal.retain(|reward| !matches!(reward.id.as_str(), ORIGINAL_COIN | RERUN_COIN));
        let currency = match self.edition {
            Some(ORIGINAL) => ORIGINAL_COIN,
            Some(RERUN) => RERUN_COIN,
            _ => return,
        };
        // 两期关卡表只记录掉落种类，PRTS r448226/r448229 记载的首通奶嘴数一致。
        let first_clear = match suffix {
            "01" | "02" | "03" => 30,
            "04" | "05" | "ex01" | "ex02" => 40,
            "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s01" | "s02" => 60,
            "08" | "09" | "10" | "ex07" | "ex08" | "s03" | "s04" => 80,
            "s05" => 100,
            _ => return,
        };
        first.push(RewardBundle::new(currency, first_clear, "ACTIVITY_ITEM"));
        if suffix.len() == 2 && rank >= 2 {
            let count = if rank >= COMPLETE_STATE {
                stage.ap_cost
            } else {
                stage.ap_cost / 2
            };
            normal.push(RewardBundle::new(currency, count, "ACTIVITY_ITEM"));
        }
    }
}
