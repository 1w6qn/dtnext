use crate::char_grant::{grant_char, CharGetOutcome};
use dtnext_rules_core::prelude::*;

pub use dtnext_rules_gacha::{
    char_exists, char_rarity, choose_pool_up, gacha_pity_scope, gacha_type,
    initialize_fresh_gacha_pity, pool_detail, up_for_rank, Draw, FreeEntry, GachaTables,
    PoolDetail, PoolInfo, GACHA_TABLE, RULE_TYPE_ENUM,
};
pub(crate) use dtnext_rules_gacha::{historical_regular_union, reset_return_pity, selected_up};

pub(crate) struct TicketSource {
    container: &'static str,
    ten: Option<bool>,
}

impl TicketSource {
    pub(crate) fn for_kind(kind: &str) -> Option<Self> {
        let (container, ten) = match kind {
            "LIMITED_TKT_GACHA_10" => ("LimitTenGachaItem", None),
            "LINKAGE_TKT_GACHA" => ("LinkageGachaItem", Some(false)),
            "LINKAGE_TKT_GACHA_10" => ("LinkageGachaItem", Some(true)),
            "EXCLUSIVE_TKT_GACHA" => ("NormalGachaItem", Some(false)),
            "EXCLUSIVE_TKT_GACHA_10" => ("NormalGachaItem", Some(true)),
            _ => return None,
        };
        Some(Self { container, ten })
    }

    pub(crate) fn expiry(&self, package: &Package, id: &str) -> Option<i64> {
        let row = package.record(GACHA_TABLE, self.container, id)?;
        if row.str("ItemId") != Some(id) {
            return None;
        }
        if let Some(ten) = self.ten {
            if row.bool("IsTen")? != ten {
                return None;
            }
            let pool = row.nonempty_str("GachaPoolId")?;
            package.record(GACHA_TABLE, "GachaPoolClient", pool)?;
        }
        row.i64("EndTime").filter(|expiry| *expiry > 0)
    }
}

pub fn draw(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    now: i64,
    pool_id: &str,
    use_tkt: i64,
    draw: Draw<'_>,
    seed: u64,
) -> RuleResult<Vec<CharGetOutcome>> {
    dtnext_rules_gacha::draw(state, package, tables, now, pool_id, use_tkt, draw, seed, grant_char)
}

pub fn claim_free_char_v4(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    now: i64,
    pool_id: &str,
) -> RuleResult<Option<CharGetOutcome>> {
    dtnext_rules_gacha::claim_free_char_v4(state, package, tables, now, pool_id, grant_char)
}
