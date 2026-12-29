use super::shared::content::Schedule;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::mission::BattleMissionCtx;
use dtnext_rules_core::report::{decrypt_battle_data, report_fields};

pub mod act11d0;
pub mod act12d6;
pub mod act13d5;
pub mod act3d0;
pub mod act42d0;
pub mod act5d0;
pub mod act9d0;
pub mod act_dp;
pub mod mainline_clue;
pub mod mainss;

#[derive(Clone, Copy)]
struct BattleActivity<'a> {
    id: &'a str,
    detail: Record<'a>,
    schedule: Schedule,
}

fn battle_activities<'a>(
    package: &'a Package,
    field: &'static str,
    schedule: impl Fn(&str) -> Option<Schedule> + 'a,
) -> impl Iterator<Item = BattleActivity<'a>> + 'a {
    let details = super::shared::tables::detail_list(package, field);
    dtnext_data::record::rows(details).filter_map(move |row| {
        let id = row.str("Key")?;
        Some(BattleActivity {
            id,
            schedule: schedule(id)?,
            detail: row.table("Value")?,
        })
    })
}

fn squad_size(
    state: &mut PlayerState,
    package: &Package,
    squad: &Value,
    assist: Option<&str>,
) -> RuleResult<usize> {
    let mut chars = std::collections::BTreeSet::new();
    chars.extend(assist.map(str::to_owned));
    for mut slot in dtnext_rules_core::squad::parse_slots(&squad["slots"])?.into_iter().flatten() {
        let char_id = slot.resolve_owned(state, Some(package))?;
        RuleError::reject_if(!chars.insert(char_id), "编队包含重复干员")?;
    }
    Ok(chars.len())
}

fn matching_report(data: &str, login_time: i64, battle_id: &str, stage_id: &str) -> Option<Value> {
    let report = decrypt_battle_data(data, login_time).ok()?;
    let (id, rank, _) = report_fields(&report);
    (id == battle_id
        && (1..=3).contains(&rank)
        && report.field_str("stageId")
            .is_none_or(|id| id == stage_id))
    .then_some(report)
}

fn advance_battle_missions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    rank: i64,
    kills: i64,
    has_assist: bool,
) -> RuleResult {
    crate::mission::on_battle_finish(
        state,
        package,
        now,
        &BattleMissionCtx {
            stage_id: stage_id.to_owned(),
            complete_state: rank,
            kills,
            assist_friend: has_assist,
            complete_times: 1,
            ..Default::default()
        },
    )?;
    Ok(())
}
