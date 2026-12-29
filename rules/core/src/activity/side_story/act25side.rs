use dtnext_data::Package;

pub const ORIGINAL: &str = "act25side";
pub const RERUN: &str = "act25sre";
pub const ORIGINAL_COIN: &str = "act25side_token_fdrchips";
pub const RERUN_COIN: &str = "act25side_token_fdrchips_rep_1";
pub const ORIGINAL_SHOP: &str = "shop_act25side";
pub const RERUN_SHOP: &str = "shop_act25sre";

pub fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    crate::activity::window::edition_at(package, now, reward_period, [RERUN, ORIGINAL])
}
