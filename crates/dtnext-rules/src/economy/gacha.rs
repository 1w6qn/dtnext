use crate::char_grant::{grant_char, CharGetOutcome};
use dtnext_rules_core::prelude::*;

pub use dtnext_rules_gacha::{
    char_exists, char_rarity, choose_pool_up, gacha_pity_scope, gacha_type,
    initialize_fresh_gacha_pity, pool_detail, up_for_rank, Draw, FreeEntry, GachaTables,
    PoolDetail, PoolDiagnostics, PoolInfo, GACHA_TABLE, RULE_TYPE_ENUM,
};
pub(crate) use dtnext_rules_gacha::{
    historical_regular_union, reset_return_pity, selected_up, TicketSource,
};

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
