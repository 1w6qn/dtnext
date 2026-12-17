//! 判定勋章条件，区分标记型与进度型勋章。

use super::*;

/// 2026-11-12 官服档的 142 件家具覆盖 13 个主题，仅集齐 4 个。
/// `medal_build_furniset_02/03` 的进度分别为 4/5、4/10，按集齐数计算。
fn furniture_theme_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let Some(owned) = state.object_rows(&["building", "furniture"]) else {
        return 0;
    };
    let index = pkg.cached_projection(|| crate::furniture::load_furniture_index(pkg));
    index.complete_theme_count(owned.map(|(id, _)| id.as_ref()))
}

/// 模板回算入口：先处理只有达成标记的模板，其余交给进度条回算。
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
            // param = [要求 state, 分号分隔的关卡列表, 目标数量]（目标缺省 = 列表长度）。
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
                if !crate::halfidle::missions::active(state, pkg, now) {
                    return None;
                }
                let target = param_num(param, 2, wanted.len() as i64);
                let saved = crate::halfidle::missions::Progress::read(state);
                let progress = wanted.iter().filter(|id| saved.killed_boss(id)).count() as i64;
                return Some(Derived::Progress { progress, target });
            }
            // 活动关卡章：官服只在活动期间按「通关事件」累加（活动结束后复刻/重打不再推进），
            // 存档里 `dungeon.stages` 是历史累计状态，回算会把活动结束后的通关也补上
            // （官服档 13 枚活动章 val 冻结在部分进度、fts=-1）。这类章退出回算，
            // 改由战斗结算的事件路径 `record_battle_stats` 在活动窗口内累加。
            // 活动配置已下架也不能退化成永久回算章；没有窗口证据时保留历史值。
            let dorothy_rerun = raw.starts_with("act19side_")
                && crate::act19side::edition_at(pkg, now, true) == Some(crate::act19side::RERUN);
            // 崔林特尔梅之金和揭幕者们在复刻时继续按共享的关卡成绩评定。
            let shares_stage_progress = raw.starts_with("act29side_")
                || (raw.starts_with("act38side_")
                    && crate::act38side::edition_at(pkg, now, true).is_some())
                || (raw.starts_with("act46side_")
                    && crate::act46side::edition_at(pkg, now, true) == Some(crate::act46side::RERUN));
            if list.activity_owned && !dorothy_rerun && !shares_stage_progress {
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
        "Act1HalfidleUpgradeChar" => {
            if param.first().map(String::as_str) != Some(crate::halfidle::ID)
                || !crate::halfidle::missions::active(state, pkg, now)
            {
                return None;
            }
            let target = param.get(1)?.parse::<i64>().ok()?;
            let phase = param.get(3)?.parse::<i64>().ok()?;
            let progress = crate::halfidle::missions::Progress::read(state).elite_count(phase);
            Some(Derived::Progress { progress, target })
        }
        "PassStoryStageSome" => {
            // param = [分号分隔的剧情关卡清单, 目标数量]；进度 = 清单内已通关（state>=3）的关卡数。
            // 与 PassStageSome 区别：没有「要求 state 门槛」的首参数（剧情关通关即 state=3）。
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
            // param = [剿灭图 id]；满击杀 400 即视为完成该剿灭图。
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
            // param = [干员 id, 密录组 id]。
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
            // param 只有剧情组 id；「全部故事」是该组 InfoUnlockDatas 的指定 StoryId 列表。
            // 新档目标由内容表推导，不能依赖尚不存在的 medal.val；已有正目标仍由刷新层沿用。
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
            // param = [塔 id, 勋章类别, 困难标记]：类别 1 = 隐藏章（「保全工作没有出现失误」），
            // 0 = 普通/困难通关章（以 困难标记 区分）。参数里的塔 id 是 `tower_n_XX`，与内容包
            // `climb_tower_table.towers` 的 id 一致。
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
        crate::act35side::MEDAL_TEMPLATE => Some(Derived::Progress {
            progress: crate::act35side::cleared_courses(state, pkg, param.first()?)?,
            target: param_num(param, 1, 0),
        }),
        crate::act44side::MEDAL_TEMPLATE => {
            let target = param_num(param, 1, 0);
            let id = param.first()?;
            let (progress, target) = if id == crate::multiplay_verify2::ID {
                crate::mission::multiplay_verify2_medal_progress(state, pkg, now, template, param)?
            } else if crate::act27side::is_activity(id) {
                crate::act27side::medal_progress(state, pkg, now, target)?
            } else {
                crate::act44side::medal_progress(state, pkg, now, id, target)?
            };
            (target > 0).then_some(Derived::Progress { progress, target })
        }
        crate::act42side::MEDAL_TEMPLATE => Some(Derived::Progress {
            progress: crate::act42side::medal_progress(state, pkg, now)?,
            target: param_num(param, 1, 0),
        }),
        crate::act13d5::MEDAL_TEMPLATE => Some(Derived::Progress {
            progress: crate::act9d0::read_count(state, pkg, param.first()?)?,
            target: param_num(param, 1, 0),
        }),
        ARKODC_VAR_MEDAL => {
            let topic = param.first().filter(|topic| !topic.is_empty())?;
            let variable = param.get(1).filter(|variable| !variable.is_empty())?;
            let target = param_num(param, 2, 0);
            let progress = state.get_i64(&["arkodc", "topics", topic, "varSeqs", variable])?;
            (target > 0).then_some(Derived::Progress { progress, target })
        }
        "Act1ArcadeCollectAllBadge" => {
            crate::arcade::has_all_badges(state, pkg, now, param.first()?).map(Derived::Flag)
        }
        crate::football::MEDAL_TEMPLATE => {
            let activity = param.first()?;
            let target = param.get(1)?.parse::<i64>().ok()?;
            let net = param.get(2)?.parse::<i64>().ok()?;
            if target <= 0 || net <= 0 {
                return None;
            }
            let progress = crate::football::medal_progress(state, pkg, activity, net, param.get(3)?)?;
            Some(Derived::Progress { progress, target })
        }
        "ActivityEnemyDuelRank" => {
            let activity = param.first()?;
            let limit = param.get(1)?.parse::<i64>().ok()?;
            let target = param.get(2)?.parse::<i64>().ok()?;
            let progress = crate::enemy_duel::rank_progress(state, activity, limit)?;
            (target > 0).then_some(Derived::Progress { progress, target })
        }
        crate::act55side::MEDAL_ALL => {
            crate::act55side::completed_all(state, pkg, param.first()?).map(Derived::Flag)
        }
        crate::act55side::MEDAL_SCORE => {
            let score = crate::act55side::high_score(state, param.first()?, param.get(1)?)?;
            let target = param.get(2)?.parse::<i64>().ok()?;
            Some(Derived::Flag(score >= target))
        }
        crate::act29side::MEDAL_FORMS | crate::act29side::MEDAL_DAILY => {
            let id = param.first()?.as_str();
            let target = param.get(1)?.parse::<i64>().ok()?;
            let progress = if template == crate::act29side::MEDAL_FORMS {
                crate::act29side::discovered_forms(state, pkg, id)?
            } else {
                crate::act29side::daily_completed(state, id)
                    .max(crate::mission::saved_tuning_completions(state, pkg, id))
            };
            (target > 0).then_some(Derived::Progress { progress, target })
        }
        "ActivityCostAgenda" => {
            let configured = param.first()?.as_str();
            let id = crate::act13side::reward_period_id(pkg, now)?;
            if !matches!(configured, crate::act13side::ORIGINAL | crate::act13side::RERUN) {
                return None;
            }
            let target = if id == crate::act13side::ORIGINAL {
                50
            } else {
                param.get(1)?.parse::<i64>().ok()?
            };
            let progress = crate::act13side::agenda_spent(state, id)
                .max(crate::act13side::agenda_spent(state, crate::act13side::ORIGINAL));
            Some(Derived::Progress { progress, target })
        }
        "ActivityReachPrestigeLevel" => {
            let configured = param.first()?.as_str();
            let id = crate::act13side::reward_period_id(pkg, now)?;
            if !matches!(configured, crate::act13side::ORIGINAL | crate::act13side::RERUN) {
                return None;
            }
            let target = param.get(1)?.parse::<i64>().ok()?;
            let progress = crate::act13side::prestige_count(state, pkg, id, param.get(2)?)?;
            Some(Derived::Progress { progress, target })
        }
        "GotItemBeforeTime" => {
            // param = [数量, 物品 id, 截止时间戳]：在截止时间之前获得该物品。
            // 数量目前恒为 1（活动赠品/时装/家具/头像），>1 的语义无法还原，交给存档原值。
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
            // param = [赛季 id, 关卡 id（可为分号列表）, 评价类型, 分数门槛]。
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
            let scores = crate::ext::ext_get(state, &["crisis", "v1Progress", season_id, "scores"]);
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
        "RecruitCount" | "FullPotentialOverflow" => {
            counter_progress(ctx, state, template, param, param_num(param, 0, 0))
        }
        "BuildingManufactureProductTimes" => {
            // param = [累计制造产出方案数目标]。
            counter_progress(ctx, state, template, param, param_num(param, 0, 0))
        }
        "BuildingRecycleProductCount" => {
            // param = [回收站累计产出次数目标]（计数器已就绪，等回收站生产结算接入）。
            counter_progress(ctx, state, template, param, param_num(param, 0, 0))
        }
        "TotalCheckinCount" => {
            // param = [累计签到天数目标]；进度 = max(存档 showCount, 同族基线 + dnExt 计数器)。
            // showCount 是参考实现每日自动签到天数（checkin.ts:19-43），仅作导入档兜底；
            // 真实官服档无该字段时只信签到事件计数器，避免多点亮（slice120 裁决 a）。
            let target = param_num(param, 0, 0);
            let Some(Derived::Progress { progress, .. }) =
                counter_progress(ctx, state, template, param, target)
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
            // param = [主题家具套数目标]；进度 = 已拥有家具的去重 ThemeId 数。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            if ctx.themes.is_none() {
                ctx.themes = Some(furniture_theme_count(state, pkg));
            }
            Some(Derived::Progress {
                progress: ctx.themes.unwrap_or(0),
                target,
            })
        }
        "BuildingWorkshopSynthesisGroupByID" => {
            // param = [不同配方种数目标, 配方族]；旧次数 counter 不能当作去重配方数。
            counter_progress(ctx, state, template, param, param_num(param, 0, 0))
        }
        "ActivityCoinCost" => {
            // param = [活动 id, 代币物品 id（可能带 _rep_N 后缀）, 累计消耗目标]。
            // 活动与商店关系来自 BasicInfo.TemplateShopId；无明确映射时不按名称猜测。
            let mut activity = param.first().map(String::as_str).unwrap_or("");
            let mut target = param_num(param, 2, 0);
            if activity == crate::act17side::REISSUE {
                activity = crate::act17side::score_shop_activity(pkg, now)?;
                if activity == crate::act17side::ORIGINAL {
                    target = 4000;
                }
            }
            if activity.is_empty() || target <= 0 {
                return None;
            }
            if crate::act27side::is_activity(activity) {
                let edition = crate::act27side::reward_edition(pkg, now)?;
                let original = counter_value(state, "ActivityCoinCost|shop_act27side");
                let (progress, target) = if edition == crate::act27side::ORIGINAL {
                    (original, 4000)
                } else {
                    (original.max(counter_value(state, "ActivityCoinCost|shop_act27sre")), target)
                };
                return Some(Derived::Progress { progress, target });
            }
            if matches!(activity, crate::act13side::ORIGINAL | crate::act13side::RERUN) {
                let activity = crate::act13side::reward_period_id(pkg, now)?;
                let original = counter_value(state, "ActivityCoinCost|shop_act13side");
                let (progress, target) = if activity == crate::act13side::ORIGINAL {
                    (original, 4000)
                } else {
                    (original.max(counter_value(state, "ActivityCoinCost|shop_act13sre")), target)
                };
                return Some(Derived::Progress { progress, target });
            }
            let Some(key) = counter_key(template, param) else {
                return None;
            };
            let shop_id = activity_template_shop(pkg, activity)?;
            let base = ctx.baselines.get(key.as_str()).copied().unwrap_or(0);
            let mut spent = counter_value(state, &format!("ActivityCoinCost|{shop_id}"));
            if activity == crate::act19side::RERUN {
                let original = ctx.baselines
                    .get("ActivityCoinCost|act19side")
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(counter_value(state, "ActivityCoinCost|shop_act19side"));
                return Some(Derived::Progress {
                    progress: original.max(base.saturating_add(spent)),
                    target,
                });
            }
            if activity == crate::act29side::RERUN {
                // 两期货币分开消费，首开记录满足复刻下调的目标时仍可点亮。
                let original = ctx.baselines
                    .get("ActivityCoinCost|act29side")
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(counter_value(state, "ActivityCoinCost|shop_act29side"));
                return Some(Derived::Progress {
                    progress: original.max(base.saturating_add(spent)),
                    target,
                });
            }
            if activity == crate::act13d5::RERUN {
                if let Some(original_shop) = activity_template_shop(pkg, crate::act13d5::ORIGINAL) {
                    spent = spent.max(counter_value(
                        state,
                        &format!("ActivityCoinCost|{original_shop}"),
                    ));
                }
            }
            let mut progress = base.saturating_add(spent);
            let original = match activity {
                crate::act38side::RERUN => Some(crate::act38side::ORIGINAL),
                crate::act44side::RERUN => Some(crate::act44side::ORIGINAL),
                crate::act46side::RERUN => Some(crate::act46side::ORIGINAL),
                _ => None,
            };
            if let Some(original) = original {
                let original_key = format!("ActivityCoinCost|{original}");
                let original_base = ctx.baselines.get(original_key.as_str()).copied().unwrap_or(0);
                if let Some(original_shop) = activity_template_shop(pkg, original) {
                    let original_spent = counter_value(state, &format!("ActivityCoinCost|{original_shop}"));
                    progress = progress.max(original_base.saturating_add(original_spent));
                }
            }
            Some(Derived::Progress { progress, target })
        }
        _ => evaluate_progress(pkg, ctx, state, template, param, now)
            .map(|(progress, target)| Derived::Progress { progress, target }),
    }
}
