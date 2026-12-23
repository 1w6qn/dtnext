use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
mod holdings {
    use crate::rlv2::content::RogueTables;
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

use crate::rlv2::content::RogueTables;
use dtnext_rules_core::prelude::*;
use crate::rlv2::common::RunState;
use super::RunRewards;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::SeededRng;
use super::content::{band_ref_rows, relic_buffs, vec_strings};
use super::random::{pick_pool_n, pool_index};
use super::{
    development, mode_id,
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
    pub(super) fn push(&mut self, kind: EventKind, field: &str, body: Value) {
        self.0.push(super::pending_event(kind, self.0.len() as i64, json!({(field):body})));
    }

    pub(super) fn mode_relics(&mut self, ids: &[impl serde::Serialize]) {
        if !ids.is_empty() {
            self.push(EventKind::GameInitModeRelic, "initModeRelic", json!({"items":ids}));
        }
    }

    pub(super) fn bands(&mut self, items: Value) {
        self.push(EventKind::GameInitRelic, "initRelic", json!({"items":items}));
    }

    pub(super) fn gifts(&mut self, items: Vec<Value>) {
        if !items.is_empty() {
            self.push(EventKind::GameInitGift, "initGift", json!({"items":items}));
        }
    }

    pub(super) fn support(&mut self, theme: &str, choices: Value, extra: i64) {
        let mut scene = json!({"id":startbuff_scene(theme),"choices":choices});
        if extra > 0 {
            scene["chance"] = json!(1 + extra);
            self.push(EventKind::GameInitSupportMulti, "initSupportMulti", json!({"scene":scene}));
        } else {
            self.push(EventKind::GameInitSupport, "initSupport", json!({"scene":scene}));
        }
    }

    pub(super) fn recruit(&mut self, groups: Vec<String>, team: Option<&str>) {
        self.push(EventKind::GameInitRecruitSet, "initRecruitSet", json!({"option":groups}));
        self.push(EventKind::GameInitRecruit, "initRecruit", json!({"tickets":[],"showChar":[],"team":team}));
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
        row.i64("ModeId") == Some(want)
            && if matches!(want, 1..=3) {
                row.i64_or_zero("ModeGrade") == mode_grade
            } else {
                row.str("PredefinedId").unwrap_or("") == predefined.unwrap_or("")
            }
    })
}

pub(super) fn init_property(detail: &Record<'_>, init: &Record<'_>, previous: Option<&Value>) -> RuleResult<Value> {
    let hp = init.i64_or_zero("InitialHp");
    let max_hp = init.i64("InitialMaxHp").unwrap_or(hp);
    let gold = init.i64_or_zero("InitialGold");
    let initial_limit = |field| {
        let limit = match init.i64(field) {
            Some(value) => Some(value),
            None => {
                let mut ordinary = detail.records("Init").filter(|row| row.i64("ModeId") == Some(mode_id("NORMAL")));
                ordinary.next().and_then(|row| row.i64(field))
                    .filter(|&value| ordinary.all(|row| row.i64(field) == Some(value)))
            }
        };
        limit.filter(|value| *value > 0).ok_or_else(|| {
            RuleError::bad_request(format!("当前内容包无法确定集成战略开局限制：{field}"))
        })
    };
    let population = initial_limit("InitialPopulation")?;
    let capacity = initial_limit("InitialSquadCapacity")?;
    let shield = init.i64_or_zero("InitialShield");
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

pub(super) fn equivalent_grade(detail: &Record<'_>, mode: &str, mode_grade: i64) -> i64 {
    super::common::mode_grades(detail, mode)
        .find(|(grade, _)| *grade == mode_grade)
        .and_then(|(_, row)| row.i64("EquivalentGrade"))
        .unwrap_or(mode_grade)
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
    let band_refs = band_ref_rows(detail);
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
        state.save_part(RunSection::Troop, current["troop"].take())?;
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
    state.save_part(RunSection::Player, player)?;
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
    let rewards = RunRewards::new(pkg, theme, &detail, now)
        .from_source(crate::rlv2::economy::RewardSource::PresetInitial);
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
) -> Value {
    if mode == "NORMAL" && super::growth_bands::uses_authored_bands(theme) {
        let outer = state.get(&["rlv2", "outer", theme]).unwrap_or_default();
        let mastery = training_effects::account_band(state, pkg, theme, "rogue_5_band_3");
        return band_options(super::growth_bands::for_package(pkg).opening(theme, detail, init, &outer, now, mastery));
    }
    let ids = vec_strings(init, "InitialBandRelic");
    let band = state
        .get(&["rlv2", "outer", theme, "collect", "band"])
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let band_refs = band_ref_rows(detail);
    let special = theme == "rogue_2" && matches!(mode, "MONTH_TEAM" | "CHALLENGE");
    let available = |id: &str| {
        if special && !band_refs.iter().any(|(key, row)| key == id && row.band_level > 0) {
            return true;
        }
        band.is_empty() || band.get(id).and_then(|row| row["state"].as_i64()) == Some(1)
    };
    let mut max_level = std::collections::HashMap::<&str, i64>::new();
    for (id, row) in &band_refs {
        if !row.normal_band_id.is_empty() && available(id) && ids.contains(id) {
            max_level.entry(&row.normal_band_id)
                .and_modify(|level| *level = (*level).max(row.band_level))
                .or_insert(row.band_level);
        }
    }
    band_options(ids.into_iter().filter_map(|id| {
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
    }))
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
    draw: u64,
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
    let mut rng = SeededRng::new(draw);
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
    use super::content::Mechanism;
    let module = super::content::ModuleCatalog::load(pkg, theme)?;
    let mut out = Map::new();
    if let Some(full_light) = module.config(Mechanism::SanCheck)
        .and_then(|san|san.records("SanRanges").filter_map(|row|row.i64("SanMax")).max()) {
        out.insert("san".into(), json!({ "sanity": full_light }));
    }
    if let Some(dice) = module.config(Mechanism::Dice) {
        // 官方 createGame 2/2：predefine 1 + 已解锁 outbuff 的 display_dice_point。
        let count = dice_predefine_count(&dice, mode, mode_grade, predefined)
            + unlocked_dice_points(pkg, theme, unlocked);
        out.insert("dice".into(), json!({ "id": "", "count": count }));
    }
    if let Some(threshold) = hooks.chaos_threshold
        .filter(|_| module.config(Mechanism::Chaos).is_some())
        .and_then(|threshold| threshold(pkg, mode, mode_grade, predefined)) {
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
    if module.config(Mechanism::TotemBuff).is_some() {
        out.insert(
            "totem".into(),
            json!({ "totemPiece": [], "predictTotemId": "" }),
        );
    }
    if module.config(Mechanism::Vision).is_some() {
        out.insert("vision".into(), json!({ "value": 0, "isMax": false }));
    }
    if let Some(fragment) = module.config(Mechanism::Fragment) {
        let limit = fragment.table("ModuleConsts")
            .and_then(|row| row.i64("LimitWeightThresholdValue")).unwrap_or(5);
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
    if module.config(Mechanism::Disaster).is_some() {
        out.insert(
            "disaster".into(),
            json!({ "curDisaster": null, "disperseStep": 0 }),
        );
    }
    if module.config(Mechanism::NodeUpgrade).is_some() {
        out.insert("nodeUpgrade".into(), json!({ "nodeTypeInfoMap": {} }));
    }
    if let Some(projection) = hooks.copper.filter(|_| module.config(Mechanism::Copper).is_some()) {
        out.insert("copper".into(), projection());
    }
    if module.config(Mechanism::Wrath).is_some() {
        out.insert("wrath".into(), json!({ "wraths": [], "newWrath": -1 }));
    }
    if module.config(Mechanism::Sky).is_some() {
        out.insert("sky".into(), json!({"zones": {}}));
    }
    if module.config(Mechanism::GridZone).is_some() {
        out.insert(
            "gridZone".into(),
            json!({ "zones": {}, "stepRemain": 0, "needConfirmStepZero": false }),
        );
    }
    if module.config(Mechanism::Weather).is_some() {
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
    if module.config(Mechanism::Scrap).is_some() {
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
) -> i64 {
    let want = mode_id(mode);
    dice.records("DicePredefines")
        .find(|row| {
            row.i64("ModeId") == Some(want)
                && row.i64_or_zero("ModeGrade") == mode_grade
                && row.str("PredefinedId").unwrap_or("") == predefined.unwrap_or("")
        })
        .and_then(|row| row.i64("InitialDiceCount"))
        .unwrap_or(1)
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
    draw: u64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Value> {
    let scene = startbuff_scene(theme);
    let stem = scene.strip_prefix("scene_").and_then(|s| s.strip_suffix("_enter"))
        .or_bad_request("开局支援场景格式错误")?;
    detail.dict_record("ChoiceScenes", &scene).or_bad_request("原包没有本主题开局支援场景")?;
    if !pkg.allows_custom_rlv2_rules() {
        return Err(RuleError::bad_request("原包未提供开局支援基础选项的抽取数量和权重"));
    }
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
    let picked = pick_pool_n(draw, &candidates, count, pool_config, PoolKind::StartBuff);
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
