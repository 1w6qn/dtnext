use crate::activity::window;
use dtnext_data::Package;

pub const ORIGINAL: &str = "act13d5";
pub const RERUN: &str = "act7sre";
pub const TOKEN: &str = "act13d5_token_securities";
pub const RERUN_TOKEN: &str = "act13d5_token_securities_rep_1";
pub const ORIGINAL_SHOP: &str = "shop_act13d5";
pub const RERUN_SHOP: &str = "shop_act7sre";

pub fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    window::edition_at(package, now, reward_period, [ORIGINAL, RERUN])
}
