mod holdings {
    use dtnext_rules_core::prelude::*;

    #[derive(Default)]
    pub(in crate::rlv2) struct ChallengeHoldings {
        pub items: Vec<String>,
        pub random_negative: bool,
    }

    fn consume_relics(
        detail: &Record<'_>,
        mut names: &str,
        holdings: &mut ChallengeHoldings,
    ) -> RuleResult {
        const RANDOM_NEGATIVE: &str = "及一件随机负面收藏品";
        let candidates: Vec<_> = dtnext_data::record::key_values(detail.list("Items"))
            .filter_map(|(id, row)| {
                (detail.dict_record("Relics", id).is_some()).then_some((id, row.nonempty_str("Name")?))
            })
            .collect();
        while !names.is_empty() {
            let suffix = |name| {
                names.strip_prefix(name).filter(|rest| {
                    rest.is_empty() || rest.starts_with(['、', '，']) || *rest == RANDOM_NEGATIVE
                })
            };
            let mut matching = candidates
                .iter()
                .filter_map(|&(id, name)| suffix(name).map(|rest| (name.len(), id, rest)))
                .collect::<Vec<_>>();
            matching.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.0));
            let &(length, id, rest) = matching
                .first()
                .ok_or_else(|| RuleError::bad_request(format!("原包中无法确认开局收藏品：{names}")))?;
            RuleError::reject_if(
                matching.get(1).is_some_and(|next| next.0 == length),
                "原包内开局收藏品名称不唯一",
            )?;
            holdings.items.push(id.to_owned());
            if rest == RANDOM_NEGATIVE {
                holdings.random_negative = true;
                break;
            }
            names = rest.strip_prefix(['、', '，']).unwrap_or(rest);
            if names.starts_with("初始携带的") {
                break;
            }
        }
        Ok(())
    }

    fn thought<'a>(
        pkg: &'a Package,
        theme: &str,
        detail: &Record<'a>,
        name: &str,
    ) -> RuleResult<&'a str> {
        let module = pkg
            .rogue_module(theme)
            .and_then(|row| row.table("Fragment"));
        let mut matching = dtnext_data::record::key_values(detail.list("Items"))
            .filter(|(id, row)| {
                row.str("Name") == Some(name)
                    && module
                        .as_ref()
                        .and_then(|row| row.dict_record("FragmentData", id))
                        .is_some()
            })
            .map(|(id, _)| id);
        let item = matching.next().or_bad_request("原包中无法确认开局思绪")?;
        RuleError::reject_if(matching.next().is_some(), "原包内开局思绪名称不唯一")?;
        Ok(item)
    }

    pub(in crate::rlv2) fn challenge_holdings(
        pkg: &Package,
        detail: &Record<'_>,
        theme: &str,
        id: &str,
    ) -> RuleResult<ChallengeHoldings> {
        let challenge = detail
            .dict_record("Challenges", id)
            .or_bad_request("当前原包没有该探索条目")?;
        let mut holdings = ChallengeHoldings::default();
        for line in dtnext_data::record::strings(challenge.list("ChallengeConditionDes")) {
            for clause in line.split(['；', '\n']).map(str::trim) {
                if let Some(names) = clause
                    .strip_prefix("初始持有收藏品")
                    .or_else(|| clause.strip_prefix("初始拥有收藏品"))
                    .or_else(|| {
                        clause
                            .strip_prefix("初始持有")
                            .filter(|rest| rest.starts_with('“'))
                    })
                {
                    consume_relics(detail, names, &mut holdings)?;
                } else if let Some((name, names)) = clause
                    .strip_prefix("初始持有思绪")
                    .and_then(|rest| rest.split_once("，收藏品"))
                {
                    let item = thought(pkg, theme, detail, name)?;
                    holdings.items.push(item.to_owned());
                    // This preset has always delivered two copies of its repeatable thought.
                    if id == "rogue_4_challenge_04" {
                        holdings.items.push(item.to_owned());
                    }
                    consume_relics(detail, names, &mut holdings)?;
                }
            }
        }
        // The text specifies membership, not assignment of opening slots. Preserve existing slot order.
        match (id, holdings.items.len()) {
            // 原包只注明四件诅咒收藏品，未列出具体编号。
            ("rogue_4_challenge_03", 0) if theme == "rogue_4" => {
                holdings.items = [1, 3, 4, 5].map(|n| format!("rogue_4_relic_curse_{n}")).into();
            }
            ("rogue_2_challenge_09" | "rogue_2_challenge_10", 3) | ("rogue_3_challenge_09", 2) => {
                holdings.items.reverse()
            }
            ("rogue_3_challenge_08", 3) => holdings.items.rotate_right(1),
            ("rogue_3_challenge_11", 3) => holdings.items.rotate_left(1),
            ("rogue_3_challenge_13", 3) => holdings.items.swap(0, 1),
            _ => {}
        }
        Ok(holdings)
    }
}
pub(in crate::rlv2) use holdings::challenge_holdings;

use dtnext_rules_core::prelude::*;
use crate::rlv2::common::RunState;
use super::RunRewards;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::SeededRng;
use super::content::{band_ref_rows, relic_buffs, vec_strings};
use super::random::{pick_pool_n, pool_index};
use super::{
    development, mode_id, seed,
    training_effects,
};

pub(super) fn band_options(ids: impl IntoIterator<Item = String>) -> Value {
    Value::Object(ids.into_iter().enumerate()
        .map(|(index, id)| (index.to_string(), json!({"id":id,"count":1})))
        .collect())
}

pub(super) fn recruit_groups(init: &Record<'_>, random: bool) -> Vec<String> {
    vec_strings(init, "InitialRecruitGroup").into_iter()
        .filter(|id| random || id != "recruit_group_random")
        .collect()
}

// MonthSquad 的 Items 是完成奖励，开局藏品按月队编号另列。
pub(super) fn month_entry<T: Copy>(team: &str, entries: &[T]) -> Option<T> {
    let index = [
        "month_team_1", "month_team_2", "month_team_3", "month_team_4",
        "month_team_5", "month_team_6", "month_team_7", "month_team_8",
    ].iter().position(|&id| id == team)?;
    entries.get(index).copied()
}

pub(super) fn number_steps(events: &mut [Value], step_first: bool) {
    let total = events.len();
    for (index, event) in events.iter_mut().enumerate() {
        event["index"] = json!(format!("e_{index}"));
        if let Some(body) = event["content"].as_object_mut().and_then(|map| map.values_mut().next()) {
            let step = json!([index + 1, total]);
            if step_first {
                body.as_object_mut().expect("opening event").shift_insert(0, "step".into(), step);
            } else {
                body["step"] = step;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct OpeningEvents(Vec<Value>);

impl OpeningEvents {
    pub(super) fn push(&mut self, kind: &str, field: &str, body: Value) {
        self.0.push(super::pending_event(kind, self.0.len() as i64, json!({(field):body})));
    }

    pub(super) fn mode_relics(&mut self, ids: &[impl serde::Serialize]) {
        if !ids.is_empty() {
            self.push("GAME_INIT_MODE_RELIC", "initModeRelic", json!({"items":ids}));
        }
    }

    pub(super) fn bands(&mut self, items: Value) {
        self.push("GAME_INIT_RELIC", "initRelic", json!({"items":items}));
    }

    pub(super) fn gifts(&mut self, items: Vec<Value>) {
        if !items.is_empty() {
            self.push("GAME_INIT_GIFT", "initGift", json!({"items":items}));
        }
    }

    pub(super) fn support(&mut self, theme: &str, choices: Value, extra: i64) {
        let mut scene = json!({"id":startbuff_scene(theme),"choices":choices});
        if extra > 0 {
            scene["chance"] = json!(1 + extra);
            self.push("GAME_INIT_SUPPORT_MULTI", "initSupportMulti", json!({"scene":scene}));
        } else {
            self.push("GAME_INIT_SUPPORT", "initSupport", json!({"scene":scene}));
        }
    }

    pub(super) fn recruit(&mut self, groups: Vec<String>, team: Option<&str>) {
        self.push("GAME_INIT_RECRUIT_SET", "initRecruitSet", json!({"option":groups}));
        self.push("GAME_INIT_RECRUIT", "initRecruit", json!({"tickets":[],"showChar":[],"team":team}));
    }

    pub(super) fn finish(mut self, theme: &str) -> Vec<Value> {
        // 古堡与黑流的 step 追加在内容之后，其他主题保留首字段。
        number_steps(&mut self.0, !matches!(theme, "rogue_1" | "rogue_6"));
        self.0
    }
}

pub(super) fn find_init_row<'a>(
    detail: &Record<'a>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> Option<Record<'a>> {
    let want = mode_id(mode);
    detail.records("Init").find(|row| {
        row.enum_value("ModeId") == Some(want)
            && if matches!(want, 1 | 2) {
                row.i64("ModeGrade") == Some(mode_grade)
            } else {
                row.nonempty_str("PredefinedId") == predefined.filter(|id| !id.is_empty())
            }
    })
}

pub(super) fn init_property(detail: &Record<'_>, init: &Record<'_>, previous: Option<&Value>) -> RuleResult<Value> {
    let hp = init.require_i64("InitialHp")?;
    // 古堡的生命上限均为 0，部分预设队伍的人口上限也为 0。
    let max_hp = match init.require_i64("InitialMaxHp")? { 0 => hp, limit => limit };
    let gold = init.require_i64("InitialGold")?;
    let initial_limit = |field| {
        let value = init.require_i64(field)?;
        let limit = if value == 0 {
            let mut ordinary = detail.records("Init").filter(|row| row.enum_value("ModeId") == Some(mode_id("NORMAL")));
            let value = ordinary.next().or_internal("缺少常规探索开局配置")?.require_i64(field)?;
            ordinary.all(|row| row.i64(field) == Some(value)).then_some(value)
        } else {
            Some(value)
        };
        limit.filter(|value| *value > 0).ok_or_else(|| {
            RuleError::bad_request(format!("当前内容包无法确定集成战略开局限制：{field}"))
        })
    };
    let population = initial_limit("InitialPopulation")?;
    let capacity = initial_limit("InitialSquadCapacity")?;
    let shield = init.require_i64("InitialShield")?;
    let level = previous.and_then(|p| p.field_i64("level")).unwrap_or(1);
    let exp = previous.and_then(|p| p.field_i64("exp")).unwrap_or(0);
    Ok(json!({
        "exp": exp,
        "level": level,
        "maxLevel": 10,
        "hp": { "current": hp, "max": max_hp },
        "gold": gold,
        "shield": shield,
        "capacity": capacity,
        "population": { "cost": 0, "max": population },
        "conPerfectBattle": 0,
    }))
}

pub(super) fn equivalent_grade(detail: &Record<'_>, mode: &str, mode_grade: i64) -> RuleResult<i64> {
    super::common::difficulty(detail, mode, mode_grade)
        .or_internal("缺少难度配置")?.require_i64("EquivalentGrade")
}

/// 归航信标的支援资格从历史关卡编号推断。
pub(super) fn has_reached_zone3(record: &Value) -> bool {
    let stage_cnt = some_or!(record.field_object("stageCnt"), return false);
    stage_cnt.keys().any(|key| {
        let (head, tail) = some_or!(key.split_once('_'), return false);
        if !head.starts_with("ro") || !head[2..].chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        let mut parts = tail.split('_');
        let kind = some_or!(parts.next(), return false);
        let zone_number = some_or!(parts.next().and_then(|n| n.parse::<i64>().ok()), return false);
        match kind {
            // ro<N>_n_2_5 / ro<N>_e_3_1：层号之后还有节点号。
            "n" | "e" => zone_number >= 2 && parts.next().is_some(),
            // ro<N>_b_3 / ro<N>_c_2：节点号就是层号。
            "b" | "c" => zone_number >= 2,
            _ => false,
        }
    })
}

pub fn ensure_outer_theme(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
) -> RuleResult {
    let existing = state.get(&["rlv2", "outer", theme]);
    let mut outer = existing
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut collect = outer.field_object("collect")
        .cloned()
        .unwrap_or_default();
    for key in [
        "relic",
        "capsule",
        "activeTool",
        "bgm",
        "pic",
        "chat",
        "band",
        "buff",
        "endBook",
        "mode",
        "recruitSet",
        "chatV2",
    ] {
        if !collect.contains_key(key) {
            collect.insert(key.to_string(), json!({}));
        }
    }
    let mut band = collect.field_object("band")
        .cloned()
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail)?;
    let mut band_ids: Vec<String> = vec_strings(init, "InitialBandRelic");
    for (id, _) in &band_refs {
        if !band_ids.contains(id) {
            band_ids.push(id.clone());
        }
    }
    let native_bands = matches!(theme, "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6")
        .then(|| super::growth_bands::for_package(pkg));
    for id in band_ids {
        let level = band_refs.iter().find(|(key, _)| key == &id)
            .map(|(_, row)| row.band_level).unwrap_or(0);
        if let Some(open) = native_bands.as_ref().filter(|_| theme == "rogue_6" && level == 0)
            .and_then(|rules| rules.growth_ownership(theme, &id, outer.get("buff").and_then(|buff| buff.get("unlocked"))))
        {
            band.insert(id, json!({"state": i64::from(open), "progress":null}));
            continue;
        }
        if band.contains_key(&id) {
            continue;
        }
        let unlocked = match theme {
            "rogue_1" => level == 0 && id == "rogue_1_band_1",
            "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5" | "rogue_6" => level == 0 && native_bands.as_ref().is_some_and(|rules| rules.initial(theme, &id)),
            _ => level == 0,
        };
        band.insert(id, json!({"state": i64::from(unlocked), "progress": null}));
    }
    collect.insert("band".into(), Value::Object(band));
    outer.insert("collect".into(), Value::Object(collect));

    outer
        .entry("bank".to_string())
        .or_insert_with(|| json!({ "show": false, "current": 0, "record": 0, "reward": {} }));
    outer
        .entry("bp".to_string())
        .or_insert_with(|| json!({ "point": 0, "reward": {} }));
    outer
        .entry("buff".to_string())
        .or_insert_with(|| json!({ "pointOwned": 0, "pointCost": 0, "unlocked": {}, "score": 0 }));
    outer
        .entry("mission".to_string())
        .or_insert_with(|| json!({ "updateId": "", "refresh": 0, "list": [] }));
    if !outer.contains_key("record") {
        let mut record = Map::new();
        record.insert("last".into(), json!(0));
        record.insert("stageCnt".into(), json!({}));
        record.insert("bandCnt".into(), json!({}));
        record.insert("bandGrade".into(), json!({}));
        outer.insert("record".into(), Value::Object(record));
    }

    state.set_value(&["rlv2", "outer", theme], Value::Object(outer))?;
    Ok(())
}

/// 只解析本次待选快照中的选项；优先按编号匹配，分队 ID 必须唯一。
pub(super) fn resolve_initial_relic<'a>(
    event: &'a Value,
    select: &str,
) -> Option<(&'a str, &'a Value)> {
    if select.is_empty() {
        return None;
    }
    let items = event["content"]["initRelic"]["items"].as_object()?;
    if let Some((key, item)) = items.get_key_value(select) {
        return Some((key.as_str(), item));
    }
    let mut matches = items.iter().filter(|(_, item)| item["id"].as_str() == Some(select));
    let (key, item) = matches.next()?;
    matches.next().is_none().then_some((key.as_str(), item))
}

pub(super) fn finish_mapped_opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    mut current: Value,
    mut player: Value,
    event: Value,
) -> RuleResult<Vec<Value>> {
    let pushes = if event["type"] == "GAME_INIT_TEAM" {
        let path = ["rlv2", "run", "mappedCharacter"];
        let character = crate::ext::ext_get(state, &path).or_bad_request("没有待加入的映射对象")?;
        current["troop"]["chars"]["1"] = character;
        crate::ext::ext_remove(state, &path)?;
        state.save_part("troop", current["troop"].take())?;
        Vec::new()
    } else {
        let pushes = grant_mode_relics(
            state, pkg, now, theme, &mut current, &mut player, &event,
        )?;
        for part in ["inventory", "module", "buff"] {
            state.set_value(&["rlv2", "current", part], current[part].take())?;
        }
        pushes
    };
    state.save_part("player", player)?;
    Ok(pushes)
}

pub(super) fn grant_mode_relics(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    current: &mut Value,
    player: &mut Value,
    event: &Value,
) -> RuleResult<Vec<Value>> {
    let detail = pkg.rogue_detail(theme)
        .ok_or_else(|| RuleError::internal(format!("缺少集成战略主题内容 {theme}")))?;
    let items = event["content"]["initModeRelic"]["items"].as_array().or_internal("开局藏品列表缺失")?;
    let mut pushes = Vec::new();
    let rewards = RunRewards::new(pkg, theme, &detail, now);
    for item in items {
        let id = item.as_str().filter(|id| !id.is_empty()).or_internal("开局藏品编号缺失")?;
        pushes.extend(rewards.give(state, player, current, id, 1)?);
    }
    Ok(pushes)
}

pub(super) fn init_relic_items(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    init: &Record<'_>,
    mode: &str,
    now: i64,
) -> RuleResult<Value> {
    if mode == "NORMAL" && super::growth_bands::uses_authored_bands(theme) {
        let outer = state.get(&["rlv2", "outer", theme]).unwrap_or_default();
        let mastery = training_effects::account_band(state, pkg, theme, "rogue_5_band_3");
        return super::growth_bands::for_package(pkg).opening(theme, detail, init, &outer, now, mastery).map(band_options);
    }
    let ids = vec_strings(init, "InitialBandRelic");
    let band = state
        .get(&["rlv2", "outer", theme, "collect", "band"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail)?;
    let special = theme == "rogue_2" && matches!(mode, "MONTH_TEAM" | "CHALLENGE");
    let available = |id: &str| {
        if special && !band_refs.iter().any(|(key, row)| key == id && row.band_level > 0) {
            return true;
        }
        band.is_empty() || band.get(id).and_then(|row| row["state"].as_i64()) == Some(1)
    };
    let mut max_level = std::collections::HashMap::<&str, i64>::new();
    for (id, row) in &band_refs {
        if available(id) && ids.contains(id) {
            max_level.entry(&row.normal_band_id)
                .and_modify(|level| *level = (*level).max(row.band_level))
                .or_insert(row.band_level);
        }
    }
    Ok(band_options(ids.into_iter().filter_map(|id| {
        match (theme, mode, id.as_str()) {
            ("rogue_5", _, "rogue_5_band_4") => return None,
            ("rogue_5", _, "rogue_5_band_3") => {
                let upgrade = training_effects::account_band(state, pkg, theme, &id);
                return Some(upgrade.map(str::to_owned).unwrap_or(id));
            }
            _ => {}
        }
        if !available(&id) {
            return None;
        }
        if !band.is_empty() {
            let row = band_refs.iter().find(|(key, _)| key == &id);
            if let Some((_, row)) = row {
                if max_level.get(row.normal_band_id.as_str()).is_some_and(|&top| row.band_level != top) {
                    return None;
                }
            }
        }
        Some(id)
    })))
}

pub(super) fn init_gift_items(pkg: &Package, theme: &str, legacy: &[String]) -> Vec<Value> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for id in legacy {
        let buffs = some_or!(relic_buffs(pkg, theme, id), continue);
        for buff in buffs {
            if buff.key != "init_gift" {
                continue;
            }
            let (Some(item), Some(count)) = (buff.text("id"), buff.num("count")) else {
                continue;
            };
            let count = count as i64;
            if count <= 0 {
                continue;
            }
            if !counts.contains_key(&item) {
                order.push(item.clone());
            }
            *counts.entry(item).or_insert(0) += count;
        }
    }
    order
        .into_iter()
        .map(|id| {
            let count = counts.get(&id).copied().unwrap_or(1);
            json!({ "id": id, "count": count })
        })
        .collect()
}

/// 客户端按 ExploreTools 的原始键序展示与选择探索工具。
pub(super) fn challenge_explore_tool_items(detail: &Record<'_>, mode: &str) -> Option<Value> {
    if mode != "CHALLENGE" {
        return None;
    }
    let ids = detail.records("ExploreTools")
        .filter_map(|row| row.nonempty_str("Key").map(str::to_owned));
    let items = band_options(ids);
    items.as_object().is_some_and(|items| !items.is_empty()).then_some(items)
}

pub(super) fn pick_band_grant(
    pkg: &Package,
    theme: &str,
    relic_id: &str,
    run_seed: i64,
    select: &str,
    pool_config: Option<&RunPoolConfig>,
) -> String {
    let detail = some_or!(pkg.rogue_detail(theme), return relic_id.to_string());
    let relics = some_or!(detail.list("Relics"), return relic_id.to_string());
    let prefix = format!("{relic_id}_");
    let mut variants: Vec<String> = Vec::new();
    for entry in relics.records() {
        let key = some_or!(entry.str("Key"), continue);
        let suffix = some_or!(key.strip_prefix(&prefix), continue);
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            variants.push(key.to_string());
        }
    }
    if variants.is_empty() {
        return relic_id.to_string();
    }
    variants.sort();
    let mut rng = SeededRng::new(seed(run_seed, theme, select));
    let Some(picked) = pool_index(&mut rng, &variants, pool_config, PoolKind::BandVariant) else {
        return relic_id.to_string();
    };
    variants
        .get(picked.min(variants.len() - 1))
        .cloned()
        .unwrap_or_else(|| relic_id.to_string())
}

type ChaosThreshold = fn(&Package, &str, i64, Option<&str>) -> Option<i64>;

#[derive(Clone, Copy)]
pub(in crate::rlv2) struct ModuleHooks {
    pub chaos_threshold: Option<ChaosThreshold>,
    pub copper: Option<fn() -> Value>,
}

impl ModuleHooks {
    pub const NONE: Self = Self { chaos_threshold: None, copper: None };
}

/// 除 DicePredefines 外，内容包只提供模块常量与候选池，未提供完整初值。
pub(super) fn module_state(
    pkg: &Package,
    theme: &str,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
    unlocked: Option<&Value>,
    hooks: ModuleHooks,
) -> RuleResult<Value> {
    let module = pkg.rogue_module(theme).or_internal("缺少集成战略主题模块配置")?;
    let mut out = Map::new();
    if let Some(san) = module.table("SanCheck") {
        let ranges = san.list("SanRanges").or_internal("缺少灯火区间配置")?;
        let mut full_light = None;
        for row in ranges.records() {
            full_light = full_light.max(Some(row.require_i64("SanMax")?));
        }
        let full_light = full_light.or_internal("灯火区间为空")?;
        out.insert("san".into(), json!({ "sanity": full_light }));
    }
    if let Some(dice) = module.table("Dice") {
        // 官方 createGame 2/2：predefine 1 + 已解锁 outbuff 的 display_dice_point。
        let count = dice_predefine_count(&dice, mode, mode_grade, predefined)?
            + unlocked_dice_points(pkg, theme, unlocked);
        out.insert("dice".into(), json!({ "id": "", "count": count }));
    }
    if let Some(threshold) = hooks.chaos_threshold {
        let threshold = threshold(pkg, mode, mode_grade, predefined).or_internal("缺少初始坍缩等级配置")?;
        out.insert(
            "chaos".into(),
            json!({
                "value": 0,
                "level": 0,
                "curMaxValue": threshold,
                "chaosList": [],
                "predict": "",
                "deltaChaos": { "dValue": 0, "preLevel": 0, "afterLevel": 0, "dChaos": [] },
                "lastBattleGain": 0,
            }),
        );
    }
    if module.table("TotemBuff").is_some() {
        out.insert(
            "totem".into(),
            json!({ "totemPiece": [], "predictTotemId": "" }),
        );
    }
    if module.table("Vision").is_some() {
        out.insert("vision".into(), json!({ "value": 0, "isMax": false }));
    }
    if let Some(fragment) = module.table("Fragment") {
        let limit = fragment.table("ModuleConsts").or_internal("缺少思绪模块常量")?
            .require_i64("LimitWeightThresholdValue")?;
        out.insert(
            "fragment".into(),
            json!({
                "totalWeight": 0,
                "limitWeight": limit,
                "overWeight": limit * 3 / 2,
                "fragments": {},
                "troopWeights": {},
                "troopCarry": [],
                "currInspiration": null,
            }),
        );
    }
    if module.table("Disaster").is_some() {
        out.insert(
            "disaster".into(),
            json!({ "curDisaster": null, "disperseStep": 0 }),
        );
    }
    if module.table("NodeUpgrade").is_some() {
        out.insert("nodeUpgrade".into(), json!({ "nodeTypeInfoMap": {} }));
    }
    if let Some(projection) = hooks.copper.filter(|_| module.table("Copper").is_some()) {
        out.insert("copper".into(), projection());
    }
    if module.table("Wrath").is_some() {
        out.insert("wrath".into(), json!({ "wraths": [], "newWrath": -1 }));
    }
    if module.table("Sky").is_some() {
        out.insert("sky".into(), json!({"zones": {}}));
    }
    if module.table("GridZone").is_some() {
        out.insert(
            "gridZone".into(),
            json!({ "zones": {}, "stepRemain": 0, "needConfirmStepZero": false }),
        );
    }
    if module.table("Weather").is_some() {
        out.insert(
            "weather".into(),
            json!({
                "currentMain": "",
                "currentSub": "",
                "eye": "",
                "effectArea": {},
                "weatherStep": 0,
            }),
        );
    }
    if module.table("Scrap").is_some() {
        out.insert(
            "scrap".into(),
            json!({
                "activeVehicle": { "isWalk": true },
                "inventory": {},
                "limit": 10,
            }),
        );
    }
    Ok(Value::Object(out))
}

fn dice_predefine_count(
    dice: &Record<'_>,
    mode: &str,
    mode_grade: i64,
    predefined: Option<&str>,
) -> RuleResult<i64> {
    let want = mode_id(mode);
    dice.records("DicePredefines")
        .find(|row| {
            row.enum_value("ModeId") == Some(want)
                && row.i64("ModeGrade") == Some(mode_grade)
                && row.nonempty_str("PredefinedId") == predefined.filter(|id| !id.is_empty())
        })
        .or_internal("缺少对应模式的骰子开局配置")?
        .require_i64("InitialDiceCount")
}

pub(super) fn buff_unlocked(unlocked: Option<&Value>, buff_id: &str) -> bool {
    let map = some_or!(unlocked.and_then(Value::as_object), return false);
    match map.get(buff_id) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(num)) => num.as_i64().unwrap_or(1) > 0,
        Some(_) => true,
    }
}

fn unlocked_dice_points(pkg: &Package, theme: &str, unlocked: Option<&Value>) -> i64 {
    if theme != "rogue_2" {
        return 0;
    }
    development::theme_display_total(pkg, theme, unlocked, "display_dice_point")
}

pub(super) fn startbuff_scene(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    if num == "1" {
        "scene_startbuff_enter".to_string()
    } else {
        format!("scene_ro{num}_startbuff_enter")
    }
}

pub(super) fn startbuff_choices(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    run_seed: i64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Value> {
    let scene = startbuff_scene(theme);
    let stem = scene.strip_prefix("scene_").and_then(|s| s.strip_suffix("_enter"))
        .or_bad_request("开局支援场景格式错误")?;
    detail.dict_record("ChoiceScenes", &scene).or_bad_request("原包没有本主题开局支援场景")?;
    let count = crate::rlv2::catalog::loaded(pkg)?.table("openingSupport")["offerCount"]
        .as_u64().and_then(|n| usize::try_from(n).ok()).filter(|&n| n > 0)
        .or_bad_request("本地开局支援没有配置正的候选数")?;
    let prefix = format!("choice_{stem}_");
    // 传承效果另外插入指定选项，不能仅凭 Choices 内存在一个编号就纳入基础抽取。
    let reserved: std::collections::BTreeSet<_> = detail.records("LegacyItems")
        .filter_map(|entry| entry.str("Key"))
        .filter_map(|id| relic_buffs(pkg, theme, id))
        .flatten().filter(|buff| buff.key == "force_add_choice")
        .filter_map(|buff| buff.text("choice_id")).collect();
    let mut candidates: Vec<_> = dtnext_data::record::key_values(detail.list("Choices"))
        .filter(|(key, _)| key.strip_prefix(&prefix).is_some_and(|tail|
            !tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit()))
            && !reserved.contains(*key))
        .map(|(id, _)| id.to_owned()).collect();
    candidates.sort();
    let picked = pick_pool_n(seed(run_seed, theme, "startbuff"), &candidates, count, pool_config, PoolKind::StartBuff);
    RuleError::reject_if(picked.is_empty(), "该开局支援场景没有可抽的基础选项")?;
    Ok(Value::Object(picked.into_iter().map(|id| (id, json!(1))).collect()))
}

pub(super) fn sync_months(
    outer: &mut Value,
    detail: &Record<'_>,
    available: impl Fn(&Record<'_>) -> bool,
) {
    let valid: Vec<_> = dtnext_data::record::key_values(detail.list("MonthSquad"))
        .filter_map(|(id, row)| available(&row).then_some(id))
        .collect();
    if !outer["monthTeam"].is_object() {
        outer["monthTeam"] = json!({"reward":{},"mission":{}});
    }
    outer["monthTeam"]["valid"] = json!(valid);
}
