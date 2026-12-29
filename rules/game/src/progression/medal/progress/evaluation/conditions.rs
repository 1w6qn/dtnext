use super::super::*;
use super::{binary_progress, crisis, stages};

fn furniture_theme_count(state: &mut PlayerState, pkg: &Package) -> Option<i64> {
    let Some(owned) = state.object_rows(&["building", "furniture"]) else {
        return Some(0);
    };
    let index = pkg.cached_projection(|| crate::furniture::load_furniture_index(pkg));
    Some(index.as_ref().as_ref().ok()?.complete_theme_count(owned.map(|(id, _)| id.as_ref())))
}

pub(in super::super) fn evaluate(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    def: &MedalDef,
    now: i64,
) -> Option<Derived> {
    let param = &def.params;
    if let Some((rule, _)) = def.roster {
        return super::progress::roster_progress(pkg, ctx, state, rule, param)
            .map(|(progress, target)| Derived::Progress { progress, target });
    }
    let template = def.template.as_str();
    if def.counter.is_some() {
        match template {
            // 商店按活动期汇总，装置激活只在战报事件内结算。
            "ActivityCoinCost" | "PassStageWithActiveTotal" => return None,
            "ActivityHoldTaichi" if !activity::act9d0::rewarding(pkg, param.first()?, now) => return None,
            _ => return def.counter_progress(&ctx.baselines, state),
        }
    }
    match template {
        "PassStageSome" => stages::pass_stages(ctx, state, def),
        "PassStoryStageSome" => stages::pass_story_stages(ctx, state, param),
        activity_medals::MILESTONE_POINT => {
            let id = required_param(param, 0)?;
            if id == crate::multiplay_verify2::ID
                && !crate::multiplay_verify2::missions::available(state, pkg, now)
            {
                return None;
            }
            let target = positive_param(param, 1)?;
            let linked = ctx.defs.groups.activities.get(&def.id)?;
            let progress = linked.iter().filter_map(|id| {
                let activity = pkg.activity_info(id)?;
                if activity.i64("StartTime")? > now {
                    return None;
                }
                let family = activity.enum_name("Type", dtnext_data::enums::ACTIVITY_TYPE)?;
                state.get_i64(&["activity", family, id, "milestone", "point"])
            }).max()?;
            Some(Derived::Progress { progress, target })
        }
        "CampaignsComplete" => {
            let id = required_param(param, 0)?;
            let done = state.get(&["campaignsV2", "instances", id])
                .is_some_and(|row| crate::campaign::fully_rewarded(pkg, id, &row));
            Some(Derived::Flag(done))
        }
        "CharStoryUnlock" => {
            let char_id = required_param(param, 0)?;
            let story_id = required_param(param, 1)?;
            let stories = ctx
                .char_stories
                .get_or_insert_with(|| load_char_stories(state));
            Some(Derived::Flag(
                stories
                    .get(char_id)
                    .is_some_and(|ids| ids.contains(story_id)),
            ))
        }
        "UnlockStoryGroup" => stages::story_group(pkg, ctx, state, def, param),
        "PassTower" => stages::passed_tower(ctx, state, param).map(binary_progress),
        "GotItemBeforeTime" => {
            // 获得时间只能证明曾经拥有，无法还原多件数量要求。
            let need = param_num(param, 0, 1);
            let item_id = param.get(1)?.as_str();
            let deadline = param.get(2)?.trim().parse::<i64>().ok()?;
            if item_id.is_empty() || need > 1 {
                return None;
            }
            let ts = ctx
                .item_times
                .get_or_insert_with(|| load_item_times(state))
                .get(item_id);
            Some(binary_progress(ts.is_some_and(|&ts| ts > 0 && ts <= deadline)))
        }
        "CrisisStageScoreSome" => {
            crisis::reached_stage_score(ctx, state, param).map(binary_progress)
        }
        "BuildingGotFurnitureThemeCount" => {
            let target = positive_param(param, 0)?;
            if ctx.completed_furniture_themes.is_none() {
                ctx.completed_furniture_themes = furniture_theme_count(state, pkg);
            }
            let progress = ctx.completed_furniture_themes?;
            Some(Derived::Progress { progress, target })
        }
        _ => evaluate_progress(pkg, ctx, state, template, param, now),
    }
}
