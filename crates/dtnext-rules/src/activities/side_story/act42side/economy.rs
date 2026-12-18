use dtnext_data::Package;
use dtnext_state::PlayerState;
use crate::activities::shared::currency::ShopCoin;

pub(crate) use super::content::RERUN;
use super::content::{ORIGINAL, TYPE, edition_at};
use crate::activities::shared::sidestory::battle as side_battle;
use crate::activities::shared::sidestory::{Archive, SideStoryStages};
use dtnext_rules_core::stage::StandardBattleStage;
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
    let wallet = ShopCoin::new(shop, ["activity", TYPE, edition, "coin"]);
    let balance = wallet.balance(state);
    if balance < 0 {
        return Err(RuleError::internal("甜梦会堂余额无效"));
    }
    let balance = balance
        .checked_add(count)
        .filter(|&balance| balance >= 0)
        .ok_or_else(|| RuleError::internal("甜梦会堂余额无效"))?;
    wallet.sync_existing_activity(state, balance, false)
}

const STAGES: SideStoryStages = SideStoryStages {
    prefix: STAGE_PREFIX,
    zone_prefixes: [RERUN, ORIGINAL],
    retro: Archive::ListedStage(RETRO),
};

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    STAGES.is_retro(package, stage, now, || edition_at(package, now, false))
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    STAGES.open(package, stage, now, || edition_at(package, now, false))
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
        let Some(currency) = side_battle::edition_currency(
            first,
            normal,
            [(ORIGINAL, ORIGINAL_COIN), (RERUN, RERUN_COIN)],
            || self.edition,
        ) else {
            return;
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
        side_battle::award_currency(
            first,
            normal,
            currency,
            first_clear,
            (suffix.len() == 2).then_some(stage.ap_cost),
            rank,
        );
    }
}
