use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::RLV2_TABLE;
use crate::rlv2;

// 样本上限只决定初始进度，不代表购买等级或完成过对局。
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if dtnext_rules_core::gamedata::feature_flag(package, "IsRoguelikeTopicFuncEnabled") == Some(false) {
        return Ok(());
    }
    let mut draft = state.fork();
    let mut themes = package.keys(RLV2_TABLE, "Topics").unwrap_or_default();
    themes.sort_unstable();
    let context = rlv2::context(package);
    for theme in themes {
        if !package
            .rogue_topic(&theme)
            .and_then(|topic| topic.i64("StartTime"))
            .is_some_and(|start| start <= now)
        {
            continue;
        }
        let detail = some_or!(package.rogue_detail(&theme), continue);
        let init = some_or!(detail.records("Init").find(|row| row.i64("ModeId") == Some(2)), continue);
        rlv2::ensure_outer_theme(&mut draft, package, &theme, &detail, &init)?;
        let cap = some_or!(rlv2::sample_cap(package, &theme, now).filter(|&cap| cap > 0), continue);
        let bp = ["rlv2", "outer", &theme, "bp"];
        if !draft.get(&bp).is_some_and(|value| value.is_object()) {
            continue;
        }
        let mut ids: Vec<_> = detail
            .records("Milestones")
            .filter(|row| {
                row.i64("TokenNum")
                    .is_some_and(|token| (0..=cap).contains(&token))
            })
            .filter_map(|row| row.nonempty_str("Id").map(str::to_owned))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            continue;
        }
        let point = ["rlv2", "outer", &theme, "bp", "point"];
        if draft.get_i64(&point).unwrap_or(0) < cap {
            draft.set_i64(&point, cap)?;
        }
        rlv2::claim_samples(&mut draft, &context, now, &theme, &ids)?;
        if ids.iter().any(|id| {
            !draft
                .get(&["rlv2", "outer", &theme, "bp", "reward", id])
                .is_some_and(|value| value.as_i64() == Some(1) || value == Value::Bool(true))
        }) {
            return Err(RuleError::internal(format!(
                "Integrated Strategies sample claim incomplete for {theme}"
            )));
        }
    }
    rlv2::sync_collections(&mut draft, package, now)?;
    rlv2::seed_template_mode_access(&mut draft, &context, now)?;
    rlv2::seed_template_rogue_4_node_upgrades(&mut draft, &context, now)?;
    *state = draft;
    Ok(())
}
