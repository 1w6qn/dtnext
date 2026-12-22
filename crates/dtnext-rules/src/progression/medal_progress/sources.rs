//! Advance medals from verified battle and scenario events, not account projections.

pub(super) mod act42d0 {
    use dtnext_rules_core::prelude::*;
    use super::super::{activity_medals, entry_done, finish_event_medals, medal_defs, saved_progress, write_event_progress};

    /// 更新勋章前，战斗结算已写回区域和创伤干预状态。
    pub(crate) fn settle_act42d0_medals(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        battle: activity_medals::Act42D0Battle<'_>,
    ) -> RuleResult<Vec<String>> {
        if !dtnext_rules_core::activity::window::event_open(package, battle.activity_id, now) {
            return Ok(Vec::new());
        }

        let defs = medal_defs(package, now);
        let mut finished = Vec::new();
        for def in defs.iter().filter(|def| battle.includes(def)) {
            let id = def.id.as_str();
            if entry_done(state, id) {
                continue;
            }
            let previous = saved_progress(state, id);
            let (progress, target) = some_or!(battle.progress(state, def, previous), continue);
            let progress = progress.min(target);
            if target <= 0 || progress <= previous {
                continue;
            }
            write_event_progress(state, now, id, Some((progress, target)), progress == target, &mut finished)?;
        }
        finish_event_medals(state, &defs, now, &mut finished)?;
        Ok(finished)
    }
}

pub(super) mod battle {
    use std::collections::HashSet;
    use dtnext_rules_core::prelude::*;
    use super::super::activity_medals::battle::{
        BATTLE_MEDAL_TEMPLATES, CUMULATIVE_BATTLE_TEMPLATES, SingleAward, battle_event, cumulative_battle_delta,
    };
    use super::super::{
        MedalDef, bump_counter, counter_key, counter_value, entry_done,
        finish_event_medals, freeze_baselines, load_stages, medal_defs, saved_progress, saved_target, write_event_progress,
    };

    pub struct BattleMedalStats<'a> {
        pub stage_id: &'a str,
        pub complete_state: i64,
        /// stats.enemyStats：行形如 {"Key":{"enemyId":..,"counterType":..},"Value":N}。
        pub enemy_stats: &'a Value,
        /// stats.charStats：尚未激活的动力装甲由单位死亡计数记录。
        pub char_stats: &'a Value,
        pub extra_info: &'a Value,
        pub total_heal: i64,
        pub deepsea_tech: Option<&'a [String]>,
    }

    impl<'a> BattleMedalStats<'a> {
        pub(crate) fn from_stats(stage_id: &'a str, complete_state: i64, stats: &'a Value) -> Self {
            Self {
                stage_id,
                complete_state,
                enemy_stats: &stats["enemyStats"],
                char_stats: &stats["charStats"],
                extra_info: &stats["extraBattleInfo"],
                total_heal: dtnext_rules_core::medal::stat_number(stats.get("totalHeal")).max(0),
                deepsea_tech: None,
            }
        }
    }

    #[derive(Debug, Default)]
    pub struct BattleMedalOutcome {
        pub achieved: Vec<String>,
        pub counters: Vec<(String, i64)>,
        pub vals: Vec<(String, i64, i64)>,
    }

    impl BattleMedalOutcome {
        fn record_progress(
            &mut self,
            state: &mut PlayerState,
            now: i64,
            def: &MedalDef,
            progress: i64,
            target: i64,
            partial: bool,
            update_value: bool,
        ) -> RuleResult {
            let id = &def.id;
            if progress < target && !partial && !state.contains(&["medal", "medals", id]) {
                return Ok(());
            }
            let value = update_value.then_some((progress, target));
            write_event_progress(state, now, id, value, progress >= target, &mut self.achieved)?;
            if update_value {
                self.vals.push((id.clone(), progress, target));
            }
            Ok(())
        }
    }

    pub fn record_battle_stats(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        started_at: i64,
        stats: &BattleMedalStats<'_>,
    ) -> RuleResult<BattleMedalOutcome> {
        let mut out = BattleMedalOutcome::default();
        let event = some_or!(battle_event(stats, pkg, started_at, now), return Ok(out));
        let defs = medal_defs(pkg, event.time);
        for def in defs.iter() {
            if stats.complete_state < 2 || !BATTLE_MEDAL_TEMPLATES.contains(&def.template.as_str()) {
                continue;
            }
            if entry_done(state, &def.id) {
                continue;
            }
            let award = some_or!(event.single_award(pkg, def, stats), continue);
            let value = matches!(award, SingleAward::Progress).then_some((1, 1));
            write_event_progress(state, now, &def.id, value, true, &mut out.achieved)?;
        }
        // 活动关卡章仅在活动窗口内由通关事件推进。dungeon.stages 包含常驻后的通关，无法据此回补。
        let mut stages = None;
        for def in defs.iter().filter(|def| stats.complete_state >= 2 && def.template == "PassStageSome") {
            if entry_done(state, &def.id) {
                continue;
            }
            let rule = some_or!(event.stage_rule(def, stats), continue);
            let stages = stages.get_or_insert_with(|| load_stages(state));
            let progress = rule.wanted.iter()
                .filter(|id| stages.get(id.as_str()).copied().unwrap_or(0) >= rule.need)
                .count() as i64;
            if progress > saved_progress(state, &def.id) {
                out.record_progress(state, now, def, progress, rule.target, rule.partial, true)?;
            }
        }
        let consumption = super::super::activity_consumption::Targets::for_package(pkg);
        let baselines = freeze_baselines(state, &defs, &consumption)?;
        let mut seen: HashSet<String> = HashSet::new();
        for def in defs.iter() {
            let (key, delta) = some_or!(cumulative_battle_delta(pkg, def, stats, event.time), continue);
            if seen.insert(key.clone()) {
                bump_counter(state, &key, delta);
                out.counters.push((key, delta));
            }
        }
        if !out.counters.is_empty() {
            for def in defs.iter() {
                if !CUMULATIVE_BATTLE_TEMPLATES.contains(&def.template.as_str())
                    || entry_done(state, &def.id)
                {
                    continue;
                }
                let key = some_or!(counter_key(&def.template, &def.params), continue);
                if !seen.contains(&key) {
                    continue;
                }
                let rule = some_or!(event.counter_rule(def, saved_target(state, &def.id)), continue);
                let base = baselines.get(key.as_str()).copied().unwrap_or(0);
                let saved = saved_progress(state, &def.id);
                let progress = base.saturating_add(counter_value(state, &key)).max(saved);
                out.record_progress(
                    state, now, def, progress, rule.target, rule.partial, progress > saved || rule.correct_target,
                )?;
            }
        }
        finish_event_medals(state, &medal_defs(pkg, now), now, &mut out.achieved)?;
        Ok(out)
    }
}

pub(super) mod counters {
    use super::super::*;

    pub(crate) fn record_sandbox_v2(state: &mut PlayerState, topic: &str, char_id: Option<&str>) {
        let key = match char_id {
            Some(id) => format!("Sbv2BattleFinishWithChar|{topic}|{id}"),
            None => format!("Sbv2PassRiftCount|{topic}"),
        };
        bump_counter(state, &key, 1);
    }

    pub(crate) fn record_sandbox_v2_catch(
        state: &mut PlayerState,
        topic: &str,
        item: &str,
        count: i64,
    ) -> RuleResult {
        let path = &["medal", "sandboxV2Catches", topic, item];
        let total = ext::ext_read::<i64>(state, path)?.unwrap_or(0).saturating_add(count);
        ext::ext_set_i64(state, path, total)?;
        Ok(())
    }

    pub(crate) fn record_rlv2_weather_clear(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        theme: &str,
    ) -> RuleResult {
        let template = "Rlv2KillWeather";
        bump_counter(state, &format!("{template}|{theme}"), 1);
        settle_event_counter_medals(state, pkg, now, template)?;
        Ok(())
    }

    pub(in super::super) const RECRUIT_COUNT: &str = "RecruitCount";

    pub fn record_recruit(state: &mut PlayerState) {
        bump_counter(state, RECRUIT_COUNT, 1);
    }

    /// 勋章 ActivityCoinCost：活动商店代币消耗累计（按商店 id 记账，刷新时按活动 id 汇总）。
    pub fn record_activity_coin(state: &mut PlayerState, shop_id: &str, cost: i64) {
        if shop_id.is_empty() || cost <= 0 {
            return;
        }
        bump_counter(state, &format!("ActivityCoinCost|{shop_id}"), cost);
    }

    pub fn record_checkin(state: &mut PlayerState) {
        bump_counter(state, "TotalCheckinCount", 1);
    }

    // 危机合约 V1、V2 的助战次数按模板和赛季分别累计。
    pub fn record_crisis_assist(state: &mut PlayerState, template: &str, season_id: &str) {
        let Some(key) = counter_key(template, &[season_id.to_string()]) else {
            return;
        };
        bump_counter(state, &key, 1);
    }

    pub(crate) fn record_rebuild_clear(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        activity_id: &str,
    ) -> RuleResult {
        let template = activity::act46side::MEDAL_TEMPLATE;
        let key = format!("{template}|{activity_id}");
        bump_counter(state, &key, 1);
        settle_event_counter_medals(state, package, now, template)?;
        Ok(())
    }

    pub(crate) fn record_full_potential_overflow(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult {
        let template = "FullPotentialOverflow";
        let next = counter_value(state, template).saturating_add(1);
        ext::ext_set_i64(state, &["medal", "counters", template], next)?;
        settle_event_counter_medals(state, package, now, template)?;
        Ok(())
    }
}

pub(super) mod sandbox {
    use super::super::*;

    // 已完成成就只保留达成标记，内容表阈值只能证明进度下界。
    fn achievement(topic: &Value, id: &str, threshold: i64) -> Option<i64> {
        let collect = &topic["collect"];
        if collect["complete"]["achievement"].array_items().any(|item| item.as_str() == Some(id)) {
            return Some(threshold);
        }
        let progress = collect["pending"]["achievement"][id][0].i64_or_zero();
        (progress > 0).then_some(progress)
    }

    fn dungeon_count(state: &mut PlayerState, theme: &str, key: &str, min_level: i64) -> Option<i64> {
        let counts = state.get(&[ext::EXT, "sandboxV3", theme, key])?;
        Some(counts.as_object()?.iter()
            .filter(|(id, _)| id.parse::<i64>().is_ok_and(|level| level >= min_level))
            .map(|(_, value)| value.i64_or_zero())
            .fold(0i64, i64::saturating_add))
    }

    fn difficulty_level(id: &str) -> Option<i64> {
        id.rsplit('_').next()?.parse().ok()
    }

    // 导入档只能从兽栏和仓库推导捕获数下界，两者可能与新捕捉记录重叠。
    fn caught_animals(state: &mut PlayerState, theme: &str, ids: &str) -> i64 {
        let wanted: Vec<_> = ids.split(';').filter(|id| !id.is_empty()).collect();
        let matches = |id: &str| wanted.is_empty() || wanted.contains(&id);
        let mut caught = 0i64;
        let nodes = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "main", "stage", "node"]);
        for (_, node) in nodes.into_iter().flatten() {
            let Some(Value::Array(animals)) = node.get_value("animal") else { continue };
            for enemy in animals.iter().flat_map(|animal| animal["enemy"].array_items()) {
                if matches(enemy["id"].str_or_empty()) {
                    caught += enemy["count"].i64_or_zero();
                }
            }
        }
        let book = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "build", "animal"]);
        for (id, count) in book.into_iter().flatten() {
            if matches(id) {
                caught += count.as_i64().unwrap_or(0);
            }
        }
        let recorded = state.object_rows(&[ext::EXT, "medal", "sandboxV2Catches", theme])
            .into_iter().flatten()
            .filter(|(id, _)| matches(id))
            .filter_map(|(_, count)| count.as_i64())
            .fold(0i64, i64::saturating_add);
        caught.max(recorded)
    }

    fn sandbox_v2(
        state: &mut PlayerState,
        template: &str,
        theme: &str,
        param: &[String],
    ) -> Option<(i64, i64)> {
        let arg = param.get(1).map_or("", String::as_str);
        let target = match template {
            "Sbv2FinishQuest" if arg.is_empty() => return None,
            "Sbv2FinishQuest" | "Sbv2PlaceBuilding" | "Sbv2PassRiftLevel" => 1,
            "Sbv2SurviveDays" => positive_param(param, 2)?,
            _ => positive_param(param, 1)?,
        };
        let topic = state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
        let progress = match template {
            "Sbv2UpgradeBase" => topic.member("base").and_then(|base| base.get_i64("baseLv")).unwrap_or(0),
            "Sbv2FinishQuest" => {
                // V2 的 quest.complete 保存任务行 ID，必须精确匹配。
                let done = topic.member("quest").and_then(|quest| quest.get_value("complete"))
                    .is_some_and(|list| list.array_items().any(|item| item.as_str() == Some(arg)));
                i64::from(done)
            }
            "Sbv2UnlockCook" => topic.member("cook")
                .and_then(|cook| cook.member("book")?.field_count()).unwrap_or(0) as i64,
            "Sbv2PlaceBuilding" => {
                let placed = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "main", "stage", "node"])
                    .is_some_and(|mut nodes| nodes.any(|(_, node)| {
                        node.get_value("building").is_some_and(|list| {
                            list.array_items().any(|item| arg.is_empty() || item["key"].str_or_empty() == arg)
                        })
                    }));
                i64::from(placed)
            }
            "Sbv2PassRiftLevel" => {
                // 百变陌域与狩猎陌域各有难度体系，同级狩猎通关不能计入。
                let need = difficulty_level(arg);
                let done = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "riftInfo", "difficultyLvMax"])
                    .is_some_and(|mut levels| levels.any(|(id, level)| {
                        id.starts_with("random_dungeon_")
                            && need.is_none_or(|need| level.as_i64().is_some_and(|level| level >= need))
                    }));
                i64::from(done)
            }
            "Sbv2CatchAnimal" => caught_animals(state, theme, param.get(2).map_or("", String::as_str)),
            "Sbv2UnlockTech" | "Sbv2KillBoss" => {
                let (group, key) = if template == "Sbv2UnlockTech" { ("tech", "unlock") } else { ("base", "bossKill") };
                topic.member(group).and_then(|row| row.get_value(key))
                    .map_or(0, |list| list.array_items().len() as i64)
            }
            "Sbv2SurviveDays" => {
                // 只有当前险途局的 main.game.day 能与历史最佳天数比较。
                let best = topic.member("challenge")
                    .and_then(|challenge| challenge.member("best")?.get_i64("day")).unwrap_or(0);
                let running = if arg == "challenge"
                    && topic.member("status").and_then(|status| status.get_value("isChallenge")) == Some(Value::Bool(true))
                {
                    topic.member("main").and_then(|main| main.member("game")?.get_i64("day")).unwrap_or(0)
                } else {
                    0
                };
                best.max(running)
            }
            _ => return None,
        };
        Some((progress, target))
    }

    pub(in super::super) fn sandbox_progress(
        ctx: &mut Ctx,
        state: &mut PlayerState,
        template: &str,
        param: &[String],
    ) -> Option<(i64, i64)> {
        if template == "Sbv3DungeonKillEnemyType" {
            if param.get(2)? != "BOSS" {
                return None;
            }
            let target = positive_param(param, 3)?;
            let count = dungeon_count(state, param.first()?, "dungeonBossKills", param_num(param, 1, 0))?;
            return Some((count, target));
        }
        let theme = required_param(param, 0)?;
        if template.starts_with("Sbv2") {
            return sandbox_v2(state, template, theme, param);
        }
        let target = match template {
            "Sbv3QuestFinish" => 1,
            "Sbv3DeployBuilding" if param.get(1)? != "DECORATION" => return None,
            "Sbv3DeployBuilding" => positive_param(param, 2)?,
            _ => positive_param(param, 1)?,
        };
        let topic = ctx.sandbox_v3_topic(state, theme);
        let progress = match template {
            // 未进局时 summary.baseLv 可能已为 1，官服勋章仍为 0，须以主题档为准。
            "Sbv3BaseUpgrade" => topic.map_or(0, |topic| topic["base"]["level"].i64_or_zero().max(0)),
            "Sbv3QuestFinish" => {
                // V3 的 quest.complete 可存任务线 ID，例如 mainline4_7 属于 mainline4。
                let quest = required_param(param, 1)?;
                let line = quest.rsplit_once('_')
                    .filter(|(_, tail)| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
                    .map_or(quest, |(line, _)| line);
                let group = &topic?["quest"];
                let completed = group["complete"].array_items().filter_map(Value::as_str)
                    .any(|id| id == quest || id == line);
                let pending = group["pending"].array_items().any(|item| {
                    item.field_str("id") == Some(quest) && item["state"].i64_or_zero() >= 1
                });
                i64::from(completed || pending)
            }
            "Sbv3BattleTaskCount" => achievement(topic?, "achieve_3_26", 50)?,
            "Sbv3ElectricScore" => achievement(topic?, "achieve_2_3", 4000)?,
            "Sbv3GainCookbook" => topic?["inventory"]["cookbook"].array_items().len() as i64,
            "Sbv3ClearDebris" => topic?["base"]["debris"].array_items().len() as i64,
            "Sbv3TechUnlock" => topic?["tech"]["unlock"].array_items().len() as i64,
            "Sbv3DeployBuilding" => {
                let prefix = format!("{theme}_building_base_decoration");
                topic?["base"]["building"].object_entries()
                    .filter(|(id, _)| id.starts_with(&prefix))
                    .map(|(_, entries)| entries.array_items().len() as i64)
                    .sum()
            }
            "Sbv3PassDungeon" => {
                // 导入档只能推断难度通关下界，新局另计实际完成次数。
                let min_level = param.get(2).and_then(|value| value.parse().ok()).unwrap_or(0);
                let cleared = topic?["dungeon"]["difficulty"].object_entries().filter(|(id, entry)| {
                    difficulty_level(id).is_none_or(|level| level >= min_level) && entry["state"].i64_or_zero() >= 2
                }).count() as i64;
                cleared.max(dungeon_count(state, theme, "dungeonClears", min_level).unwrap_or(0))
            }
            _ => return None,
        };
        Some((progress, target))
    }
}
