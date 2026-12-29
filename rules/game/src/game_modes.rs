pub mod boss_rush;
pub mod crisis;
mod progress;
pub mod recal_rune;
pub mod rune;
mod sandbox;
mod sandbox_push;
pub mod sandbox_v2;
pub mod sandbox_v3;
pub mod tower;
pub mod training_ground;

use dtnext_rules_core::prelude::{JsonValueExt, Value};

fn json_i64(value: &Value, key: &str) -> i64 {
    value[key].i64_or_zero()
}

fn json_str<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].str_or_empty()
}
