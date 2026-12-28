use dtnext_rules_core::prelude::*;
pub use dtnext_rules_arkhub as arkhub;
pub mod autochess;
pub mod autochess_verify1;
pub mod enemy_duel;
pub mod football;
pub(crate) mod interlock;
pub mod invite;
pub mod multiplay;
mod multiplay_battle;
mod multiplay_squad;
pub mod multiplay_v3;
pub mod multiplay_verify2;
pub mod team_quest;
pub mod vec_break;

// 历史活动在不同版本的表名不同，按活动 ID 和必需字段定位唯一记录。
fn native_activity<'a>(package: &'a Package, id: &str, required: &str) -> Option<Record<'a>> {
    let details = package.activity_data()?;
    let mut matches = details.class().fields.iter().filter_map(|field| {
        let row = details.dict_record(&field.name, id)?;
        row.has(required).then_some(row)
    });
    let row = matches.next()?;
    matches.next().is_none().then_some(row)
}
