use super::super::*;

fn stage_progress(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    wanted: &[impl AsRef<str>],
    need: i64,
    target: i64,
) -> Derived {
    let stages = ctx.stages.get_or_insert_with(|| load_stages(state));
    let progress = wanted
        .iter()
        .filter(|&id| stages.get(id.as_ref()).copied().unwrap_or(0) >= need)
        .count() as i64;
    Derived::Progress { progress, target }
}

pub(super) fn pass_stages(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    def: &MedalDef,
    param: &[String],
) -> Option<Derived> {
    let need = param_num(param, 0, 1);
    let raw = param.get(1)?;
    let override_list;
    let list = if def.params.get(1) == Some(raw) {
        def.stages.as_deref()?
    } else {
        // 部分原版活动在刷新时覆盖复刻参数。
        override_list = StageList::parse(pkg, raw);
        &override_list
    };
    if list.ids.is_empty() {
        return None;
    }
    if list.halfidle {
        return ctx.editions.halfidle_stages(state, &list.ids, param);
    }
    // 限时通关只由 record_battle_stats 推进，活动下架后也不能用累计关卡状态回算。
    if list.activity_owned && !ctx.editions.shares_stage_progress(raw) {
        return None;
    }
    let target = positive_param(param, 2).unwrap_or(list.ids.len() as i64);
    Some(stage_progress(ctx, state, &list.ids, need, target))
}

pub(super) fn pass_story_stages(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    param: &[String],
) -> Option<Derived> {
    // 剧情关参数省略普通 PassStageSome 的 state 门槛。
    let wanted: Vec<&str> = param
        .first()?
        .split(';')
        .filter(|id| !id.trim().is_empty())
        .collect();
    let target = param_num(param, 1, wanted.len() as i64);
    if wanted.is_empty() || target <= 0 {
        return None;
    }
    Some(stage_progress(ctx, state, &wanted, 3, target))
}

pub(super) fn story_group(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    def: &MedalDef,
    param: &[String],
) -> Option<Derived> {
    // 目标取 InfoUnlockDatas 指定的剧情清单，新档尚无 medal.val。
    let group = required_param(param, 0)?;
    let override_stories;
    let wanted = if def.params.first() == param.first() {
        def.story_ids.as_deref()?
    } else {
        override_stories = story_ids(pkg, group)?;
        &override_stories
    };
    if wanted.is_empty() {
        return None;
    }
    let progress = ctx
        .story_groups
        .get_or_insert_with(|| load_story_groups(state))
        .get(group)
        .map_or(0, |unlocked| unlocked.intersection(wanted).count() as i64);
    Some(Derived::Progress {
        progress,
        target: wanted.len() as i64,
    })
}

pub(super) fn passed_tower(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    param: &[String],
) -> Option<bool> {
    let tower_id = required_param(param, 0)?;
    // 类别 1 是无失误隐藏章，类别 0 才按困难标记区分。
    if param.get(1).is_some_and(|kind| kind == "1") {
        return Some(
            ctx.no_mistake
                .get_or_insert_with(|| load_no_mistake(state))
                .contains(tower_id),
        );
    }
    let hard = param.get(2).is_some_and(|flag| flag == "1");
    let level = |&(normal, hard_count): &(i64, i64)| if hard { hard_count } else { normal };
    // 已下架的塔缺少关卡数，无法回算，保持存档原值。
    let need = level(ctx.defs.tower_levels.get(tower_id)?);
    if need <= 0 {
        return None;
    }
    let best = ctx
        .tower_best
        .get_or_insert_with(|| load_tower_best(state))
        .get(tower_id)
        .map_or(0, level);
    Some(best >= need)
}
