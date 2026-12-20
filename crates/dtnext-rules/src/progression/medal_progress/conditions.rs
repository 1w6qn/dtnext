use super::*;

fn furniture_theme_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let Some(owned) = state.object_rows(&["building", "furniture"]) else {
        return 0;
    };
    let index = pkg.cached_projection(|| crate::furniture::load_furniture_index(pkg));
    index.complete_theme_count(owned.map(|(id, _)| id.as_ref()))
}

pub(super) fn evaluate(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    def: &MedalDef,
    param: &[String],
    now: i64,
) -> Option<Derived> {
    let template = def.template.as_str();
    match template {
        "PassStageSome" => {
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
            let wanted = &list.ids;
            if wanted.is_empty() {
                return None;
            }
            if list.halfidle {
                return ctx.editions.halfidle_stages(state, wanted, param);
            }
            // 限时通关只由 record_battle_stats 推进，活动下架后也不能用累计关卡状态回算。
            if list.activity_owned && !ctx.editions.shares_stage_progress(raw) {
                return None;
            }
            let target = match param.get(2).and_then(|raw| raw.trim().parse::<i64>().ok()) {
                Some(value) if value > 0 => value,
                _ => wanted.len() as i64,
            };
            if ctx.stages.is_none() {
                ctx.stages = Some(load_stages(state));
            }
            let stages = ctx.stages.as_ref()?;
            let progress = wanted
                .iter()
                .filter(|id| stages.get(id.as_str()).copied().unwrap_or(0) >= need)
                .count() as i64;
            Some(Derived::Progress { progress, target })
        }
        "PassStoryStageSome" => {
            // 剧情关参数省略普通 PassStageSome 的 state 门槛。
            let raw = param.first().map(String::as_str).unwrap_or("");
            let wanted: Vec<&str> = raw.split(';').filter(|id| !id.trim().is_empty()).collect();
            if wanted.is_empty() {
                return None;
            }
            let target = param_num(param, 1, wanted.len() as i64);
            if target <= 0 {
                return None;
            }
            if ctx.stages.is_none() {
                ctx.stages = Some(load_stages(state));
            }
            let stages = ctx.stages.as_ref()?;
            let progress = wanted
                .iter()
                .filter(|id| stages.get(**id).copied().unwrap_or(0) >= 3)
                .count() as i64;
            Some(Derived::Progress { progress, target })
        }
        "CampaignsComplete" => {
            let camp_id = param.first().map(String::as_str).unwrap_or("");
            if camp_id.is_empty() {
                return None;
            }
            if ctx.campaign_kills.is_none() {
                ctx.campaign_kills = Some(load_campaign_kills(state));
            }
            let kills = ctx
                .campaign_kills
                .as_ref()
                .and_then(|map| map.get(camp_id).copied())
                .unwrap_or(0);
            Some(Derived::Flag(kills >= CAMPAIGN_FULL_KILLS))
        }
        "CharStoryUnlock" => {
            let char_id = param.first().map(String::as_str).unwrap_or("");
            let story_id = param.get(1).map(String::as_str).unwrap_or("");
            if char_id.is_empty() || story_id.is_empty() {
                return None;
            }
            let stories = ctx.char_stories.get_or_insert_with(|| load_char_stories(state));
            Some(Derived::Flag(
                stories.get(char_id).is_some_and(|ids| ids.contains(story_id)),
            ))
        }
        "UnlockStoryGroup" => {
            // 目标取 InfoUnlockDatas 指定的剧情清单，新档尚无 medal.val。
            let group = param.first().map(String::as_str).unwrap_or("");
            if group.is_empty() {
                return None;
            }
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
            if ctx.story_groups.is_none() {
                ctx.story_groups = Some(load_story_groups(state));
            }
            let progress = ctx
                .story_groups
                .as_ref()
                .and_then(|map| map.get(group))
                .map(|unlocked| {
                    unlocked
                        .iter()
                        .filter(|id| wanted.contains(id.as_str()))
                        .count() as i64
                })
                .unwrap_or(0);
            Some(Derived::Progress {
                progress,
                target: wanted.len() as i64,
            })
        }
        "PassTower" => {
            // 类别 1 是无失误隐藏章，类别 0 才按困难标记区分。
            let tower_id = param.first().map(String::as_str).unwrap_or("");
            if tower_id.is_empty() {
                return None;
            }
            let hidden = param.get(1).map(String::as_str) == Some("1");
            let hard = param.get(2).map(String::as_str) == Some("1");
            if hidden {
                if ctx.no_mistake.is_none() {
                    ctx.no_mistake = Some(load_no_mistake(state));
                }
                let done = ctx
                    .no_mistake
                    .as_ref()
                    .is_some_and(|set| set.contains(tower_id));
                return Some(Derived::Progress {
                    progress: i64::from(done),
                    target: 1,
                });
            }
            let counts = ctx.defs.tower_levels.get(tower_id).copied();
            let Some((normal, hard_count)) = counts else {
                // 塔已从内容包下架（tower_n_01..04）：无法回算，保持存档原值。
                return None;
            };
            let need = if hard { hard_count } else { normal };
            if need <= 0 {
                return None;
            }
            if ctx.tower_best.is_none() {
                ctx.tower_best = Some(load_tower_best(state));
            }
            let (best, hard_best) = ctx
                .tower_best
                .as_ref()
                .and_then(|map| map.get(tower_id).copied())
                .unwrap_or((0, 0));
            let have = if hard { hard_best } else { best };
            Some(Derived::Progress {
                progress: i64::from(have >= need),
                target: 1,
            })
        }
        "GotCharsBeforeTime" => {
            let ids: BTreeSet<_> = param.first()?.split(';').map(str::trim)
                .filter(|id| !id.is_empty()).collect();
            let deadline = param.get(1)?.trim().parse::<i64>().ok()?;
            if ids.is_empty() {
                return None;
            }
            let first_gain = ctx.first_gain.get_or_insert_with(|| {
                let mut times = HashMap::<String, i64>::new();
                for entry in ctx.chars.get_or_init(|| char_entries(state)) {
                    let (Some(id), Some(ts)) = (&entry.id, entry.gain_time) else { continue };
                    times.entry(id.to_owned()).and_modify(|t| *t = (*t).min(ts)).or_insert(ts);
                }
                times
            });
            let progress = ids.iter().filter(|&&id| first_gain.get(id).is_some_and(|&ts| ts <= deadline))
                .count() as i64;
            Some(Derived::Progress { progress, target: ids.len() as i64 })
        }
        "GotItemBeforeTime" => {
            // 获得时间只能证明曾经拥有，无法还原多件数量要求。
            let need = param_num(param, 0, 1);
            let item_id = param.get(1).map(String::as_str).unwrap_or("");
            let deadline = param.get(2).and_then(|raw| raw.trim().parse::<i64>().ok());
            if item_id.is_empty() || need > 1 {
                return None;
            }
            let Some(deadline) = deadline else {
                return None;
            };
            if ctx.item_times.is_none() {
                ctx.item_times = Some(load_item_times(state));
            }
            let ts = ctx
                .item_times
                .as_ref()
                .and_then(|map| map.get(item_id).copied());
            Some(Derived::Progress {
                progress: i64::from(ts.is_some_and(|ts| ts <= deadline)),
                target: 1,
            })
        }
        "CrisisStageScoreSome" => {
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let stages = param.get(1).map(String::as_str).unwrap_or("");
            let threshold = param.get(3).and_then(|raw| raw.trim().parse::<i64>().ok());
            if season_id.is_empty() || stages.is_empty() {
                return None;
            }
            let Some(threshold) = threshold else {
                return None;
            };
            if ctx.crisis_points.is_none() {
                ctx.crisis_points = Some(load_crisis_points(state));
            }
            let Some((permanent, temporary)) = ctx
                .crisis_points
                .as_ref()
                .and_then(|map| map.get(season_id).copied())
            else {
                return None;
            };
            let scores = ext::ext_get(state, &["crisis", "v1Progress", season_id, "scores"]);
            let score = if stages.contains(';') {
                scores.as_ref().map_or(temporary, |scores| {
                    stages.split(';').filter_map(|stage| scores[stage].as_i64()).max().unwrap_or(-1)
                })
            } else {
                scores.as_ref().and_then(|scores| scores[stages].as_i64()).unwrap_or(permanent)
            };
            Some(Derived::Progress {
                progress: i64::from(score >= threshold),
                target: 1,
            })
        }
        "RecruitCount" | "FullPotentialOverflow"
        | "BuildingManufactureProductTimes" | "BuildingRecycleProductCount" => {
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 0, 0))
        }
        "TotalCheckinCount" => {
            // showCount 仅用于兼容导入档，缺失时只计已记录的签到事件。
            let target = param_num(param, 0, 0);
            let Some(Derived::Progress { progress, .. }) =
                counter_progress(&ctx.baselines, state, template, param, target)
            else {
                return None;
            };
            let shown = state
                .get(&["checkIn", "showCount"])
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            Some(Derived::Progress {
                progress: progress.max(shown),
                target,
            })
        }
        "BuildingGotFurnitureThemeCount" => {
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            let progress = *ctx
                .completed_furniture_themes
                .get_or_insert_with(|| furniture_theme_count(state, pkg));
            Some(Derived::Progress { progress, target })
        }
        "BuildingWorkshopSynthesisGroupByID" => {
            // param = [不同配方种数目标, 配方族]；旧次数 counter 不能当作去重配方数。
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 0, 0))
        }
        _ => evaluate_progress(pkg, ctx, state, template, param, now),
    }
}
