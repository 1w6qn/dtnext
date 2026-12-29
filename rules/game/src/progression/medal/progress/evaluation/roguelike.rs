use super::super::*;
use dtnext_data::record::key_values;

fn owned_relics(pkg: &Package, state: &mut PlayerState, theme: &str) -> Option<i64> {
    let detail = pkg.rogue_detail(theme)?;
    let archive = detail.table("ArchiveComp")?.table("Relic")?;
    // 按图鉴编号计数。多元奇物的各阶共用一个编号，部分主题的战术道具另有独立编号。
    let numbered: HashSet<_> = key_values(archive.list("Relic")).map(|(id, _)| id).collect();
    let excluded = ext::ext_get(state, &["rlv2", "progress", theme, "presetRelics"]).unwrap_or_default();
    let collect = state.object_row(&["rlv2", "outer", theme, "collect"])?;
    let relics = collect.member("relic");
    let tools = collect.member("activeTool");
    let owned = key_values(detail.list("Items"))
        .filter(|(id, _)| numbered.contains(id) && excluded[*id] != true)
        .filter_map(|(id, item)| {
            let branch = match item.enum_name("Type", "enum__Torappu_RoguelikeGameItemType")? {
                "RELIC" => relics,
                "ACTIVE_TOOL" => tools,
                _ => None,
            };
            branch?.member(id)
        })
        .filter(|item| item.get_i64("state").or_else(|| item.as_i64()) == Some(2))
        .count();
    Some(owned as i64)
}

pub(super) fn theme_progress(
    pkg: &Package,
    ctx: &Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
) -> Option<(i64, i64)> {
    let theme = required_param(param, 0)?;
    let target = positive_param(param, 1)?;
    let row = ctx.rlv2_theme(state, theme)?;
    let progress = match template {
        "Rlv2EndingCollect" => row.ending_modes.len() as i64,
        "Rlv2CollectRelic" => (*row.relics_owned.get_or_init(|| owned_relics(pkg, state, theme)))?,
        "Rlv2GetTeamReward" => row.team_rewards,
        "Rlv2BpLevel" => {
            let excluded = ext::ext_get_i64(state, &["rlv2", "progress", theme, "presetSamples"]).unwrap_or(0);
            rlv2_bp_level(pkg, theme, row.bp_point.saturating_sub(excluded))
        }
        _ => return None,
    };
    Some((progress, target))
}

pub(super) fn ending_grade(
    ctx: &Ctx,
    state: &mut PlayerState,
    param: &[String],
) -> Option<(i64, i64)> {
    let target = positive_param(param, 2)?;
    let row = ctx.rlv2_theme(state, param.first()?)?;
    let best = param
        .get(1)?
        .split(',')
        .filter_map(|mode| row.ending_grade.get(mode))
        .copied()
        .max()
        .unwrap_or(0);
    Some((i64::from(best >= target), 1))
}

pub(super) fn unlocked_bands(
    pkg: &Package, state: &mut PlayerState, param: &[String],
) -> Option<(i64, i64)> {
    let theme = required_param(param, 0)?;
    let detail = pkg.rogue_detail(theme)?;
    let bands = state.get(&["rlv2", "outer", theme, "collect", "band"])?;
    let unlocked: HashSet<_> = bands.object_entries()
        .filter(|(_, row)| row["state"].as_i64() == Some(1))
        .map(|(id, _)| rlv2::normal_band_id(&detail, id))
        .filter(|id| detail.dict_record("Items", id).is_some_and(|row| row.nonempty_str("UnlockCondDesc").is_some()))
        .collect();
    Some((unlocked.len() as i64, positive_param(param, 1)?))
}
