use dtnext_data::Package;

pub const ORIGINAL: &str = "act38side";
pub const RERUN: &str = "act38sre";
pub const FIREWORK_BUCKET: &str = "randomMaterial_act38side";

pub fn edition_at(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
    crate::activity::window::edition_at(package, now, rewards, [ORIGINAL, RERUN])
}
