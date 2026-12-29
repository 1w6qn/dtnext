//! Native archive projection and private ending receipts.

pub(super) mod collections;
pub(super) mod relics;

pub(in crate::rlv2) mod endbook {
    use dtnext_rules_core::{prelude::{PlayerState, RuleResult}, some_or};
    use dtnext_rules_core::tables::STORY_REVIEW_META_TABLE;
    use dtnext_data::{Package, Record, record::key_values};
    use crate::rlv2::common::enrollment_open;
    use serde_json::{json, Value};


    // 2.7.91 内容包用 UnlockDesc 描述黑流树海和水月的三次见证条件。
    const WITNESS_GOAL: i64 = 3;

    pub(in crate::rlv2) fn repeated_ending_progress(count: i64) -> Value {
        witness_progress(count, WITNESS_GOAL)
    }

    fn witness_progress(count: i64, goal: i64) -> Value {
        if count >= goal {
            json!({"state": 1, "progress": null})
        } else {
            json!({"state": 0, "progress": [count, goal]})
        }
    }

    /// The native archive table may supply an additional release boundary.
    /// It never supplies the player's unlock condition.
    pub(in crate::rlv2) fn released(
        pkg: &Package, detail: &Record<'_>, archive_type: &str, id: &str,
        local_enroll: Option<&str>, now: i64,
    ) -> bool {
        let authored = detail.table("ArchiveUnlockCond").and_then(|rows| rows.dict_record("Enroll", id))
            .filter(|row| row.i64("ArchiveType")
                .and_then(|value| pkg.enum_name("enum__Torappu_ActArchiveType", value)) == Some(archive_type))
            .and_then(|row| row.nonempty_str("EnrollId"));
        enrollment_open(detail, local_enroll, now) && enrollment_open(detail, authored, now)
    }

    fn witness_goal(detail: &Record<'_>, item: &Record<'_>, ending: &str) -> Option<i64> {
        let title = detail.dict_record("Endings", ending)?.nonempty_str("Name")?;
        let (digits, goal_title) = item.str("UnlockDesc")?.strip_prefix("见证")?.split_once("次“")?;
        if goal_title.strip_suffix('”')? != title || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<i64>().ok().filter(|n| *n > 0)
    }

    fn book<'p>(detail: &Record<'p>, ending: &str) -> Option<Record<'p>> {
        let archive = detail.table("ArchiveComp")?.table("Endbook")?;
        archive.records("Endbook").filter_map(|row| row.table("Value"))
            .find(|row| row.str("EndingId") == Some(ending))
    }

    /// Picture ids are the keys of a theme's archive. They are not necessarily the
    /// resource paths (which can even be reused from another theme).
    fn native_picture<'a>(
        pkg: &'a Package, theme: &str, kind: &str, matches: impl Fn(&str, &Record<'_>) -> bool,
    ) -> Option<&'a str> {
        let root = pkg.root(STORY_REVIEW_META_TABLE)?;
        let components = root.table("ActArchiveData")?.dict_record("Components", theme)?.table("Pic")?;
        let resources = root.table("ActArchiveResData")?;
        let mut candidates = key_values(resources.list("Pics")).filter_map(|(id, row)| {
            if row.str("Id") != Some(id)
                || row.i64("Type").and_then(|value| pkg.enum_name("enum__Torappu_ActArchivePicType", value))
                    != Some(kind)
                || !matches(id, &row)
            { return None; }
            let component = components.dict_record("Pics", id)?;
            (component.str("PicId") == Some(id)).then_some(id)
        });
        let found = candidates.next()?;
        candidates.next().is_none().then_some(found)
    }

    pub(in crate::rlv2) fn project_ending_picture(
        pkg: &Package, detail: &Record<'_>, theme: &str, outer: &mut Value, ending: &str, now: i64,
    ) {
        let Some(row) = detail.dict_record("Endings", ending) else { return; };
        let Some((_, variant)) = ending.split_once("_ending_") else { return; };
        let subtype = format!("{theme}_ending_{variant}");
        let background = row.nonempty_str("BgId");
        let cg = book(detail, ending).and_then(|book| book.nonempty_str("CgId"));
        let Some(id) = native_picture(pkg, theme, "ENDING_IMAGE", |id, picture| {
            picture.str("SubType") == Some(subtype.as_str())
                && [background, cg].into_iter().flatten().any(|reference| {
                    reference == id || picture.nonempty_str("AssetPath") == Some(reference)
                })
        }) else { return; };
        if released(pkg, detail, "PIC", id, None, now) && outer["collect"]["pic"][id].as_i64().unwrap_or(0) < 1 {
            outer["collect"]["pic"][id] = json!(1);
        }
    }

    /// A committed scene, not the list of possible scenes or future outcomes.
    pub(in crate::rlv2) fn note_scene_entered(
        state: &mut PlayerState, pkg: &Package, theme: &str, detail: &Record<'_>,
        scene_id: &str, now: i64,
    ) -> RuleResult {
        let Some(background) = detail.dict_record("ChoiceScenes", scene_id)
            .and_then(|row| row.nonempty_str("Background")) else { return Ok(()); };
        let Some(conditions) = detail.table("ArchiveUnlockCond") else { return Ok(()); };
        let Some(id) = native_picture(pkg, theme, "ROGUE_IMAGE", |id, picture| {
            picture.nonempty_str("AssetPath") == Some(background)
                && conditions.dict_record("UnlockCondDesc", id).is_some_and(|row| {
                    row.str("Description") == Some("继续探索以解锁")
                        && row.i64("ArchiveType").and_then(|value| pkg.enum_name("enum__Torappu_ActArchiveType", value))
                            == Some("PIC")
                })
        }) else { return Ok(()); };
        let path = ["rlv2", "outer", theme, "collect", "pic", id];
        if released(pkg, detail, "PIC", id, None, now) && state.get_i64_or_zero(&path) < 1 {
            state.set_i64(&path, 1)?;
        }
        Ok(())
    }

    /// Called by successful exploration reducers after installing the actual
    /// scene. A continuation is not opened while it is behind a pending event.
    pub(in crate::rlv2) fn note_current_scene(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        if state.get_str(&["rlv2", "current", "player", "state"]).as_deref() != Some("PENDING")
            || state.get_i64_or_zero(&["rlv2", "current", "player", "cursor", "zone"]) <= 0
        { return Ok(()); }
        let Some(pending) = state.get(&["rlv2", "current", "player", "pending"]) else { return Ok(()); };
        let Some(scene) = pending.get(0).filter(|event| event["type"] == "SCENE")
            .and_then(|event| event.pointer("/content/scene/id")).and_then(Value::as_str)
        else { return Ok(()); };
        let Some(theme) = crate::rlv2::current_theme(state) else { return Ok(()); };
        let Some(detail) = pkg.rogue_detail(&theme) else { return Ok(()); };
        note_scene_entered(state, pkg, &theme, &detail, scene, now)
    }

    pub(in crate::rlv2) fn project_witnessed_clear(
        pkg: &Package, detail: &Record<'_>, theme: &str, outer: &mut Value, ending: &str, count: i64, now: i64,
    ) {
        project_ending_picture(pkg, detail, theme, outer, ending, now);
        let Some(book) = book(detail, ending) else { return; };
        for row in book.records("ClientEndbookItemDatas") {
            let Some(id) = row.nonempty_str("EndBookId") else { continue; };
            if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now) { continue; }
            let Some(goal) = witness_goal(detail, &row, ending) else { continue; };
            let slot = &mut outer["collect"]["endBook"][id];
            if slot["state"].as_i64().unwrap_or(0) < 1 {
                *slot = witness_progress(count.max(0), goal);
            }
        }
    }

    fn carried_relic(detail: &Record<'_>, current: &Value, display: &str) -> bool {
        let mut candidates = key_values(detail.list("Items"))
            .filter(|(id, item)| item.str("Name") == Some(display) && detail.dict_record("Relics", id).is_some());
        let Some((id, _)) = candidates.next() else { return false; };
        candidates.next().is_none() && crate::rlv2::has_relic(current, id)
    }

    /// Invoke after a real selected ending succeeds, not after merely seeing its
    /// route. Unknown story pointers and unobserved battle conditions stay locked.
    pub(in crate::rlv2) fn project_clear(
        pkg: &Package, detail: &Record<'_>, theme: &str, outer: &mut Value, current: &Value,
        ending: &str, now: i64,
    ) {
        if !crate::rlv2::seed_mode::enabled(&current["game"]) {
            project_ending_picture(pkg, detail, theme, outer, ending, now);
        }
        let Some(book) = book(detail, ending) else { return; };
        let name = detail.dict_record("Endings", ending).and_then(|row| row.nonempty_str("Name"));
        for row in book.records("ClientEndbookItemDatas") {
            let (Some(id), Some(condition)) = (row.nonempty_str("EndBookId"), row.nonempty_str("UnlockDesc"))
            else { continue; };
            if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now)
                || outer["collect"]["endBook"][id]["state"].as_i64().unwrap_or(0) >= 1
            { continue; }
            let with_relic = condition.strip_prefix("携带").and_then(|s| s.strip_suffix("通过结局"))
                .is_some_and(|display| !display.is_empty() && carried_relic(detail, current, display));
            // A clear proves the specifically named ending only for its own book.
            // It does not prove a same-run clear of a different ending.
            let named_own_ending = condition.strip_prefix("通过结局")
                .and_then(|s| s.strip_suffix("的情况下通过结局")).is_some_and(|s| Some(s) == name);
            if !with_relic && !named_own_ending { continue; }
            outer["collect"]["endBook"][id] = json!({"state": 1, "progress": null});
        }
    }

    /// These positive conditions identify a unit in the original handbook and
    /// require its actual REACH_EXIT in the battle that completed this ending.
    pub(in crate::rlv2) fn project_battle_conditions(
        state: &mut dtnext_rules_core::prelude::PlayerState, pkg: &Package, detail: &Record<'_>,
        outer: &mut Value, ending: &str, now: i64,
    ) {
        let Some(book) = book(detail, ending) else { return; };
        let battles = crate::rlv2::ending_details::observed_battles(state);
        for row in book.records("ClientEndbookItemDatas") {
            let (Some(id), Some(condition)) = (row.nonempty_str("EndBookId"), row.nonempty_str("UnlockDesc")) else { continue; };
            if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now)
                || outer["collect"]["endBook"][id]["state"].as_i64().unwrap_or(0) >= 1
            { continue; }
            let Some(targets) = condition.strip_prefix("使<").and_then(|text| text.strip_suffix(">进入目标点并通过结局")) else { continue; };
            let wanted: Vec<_> = targets.split(">或<").collect();
            if wanted.is_empty() || wanted.iter().any(|name| name.is_empty() || name.contains(['<', '>'])) { continue; }
            let witnessed = battles.iter().any(|battle| {
                battle.victory && battle.ending.as_deref() == Some(ending)
                    && battle.enemy_exits.iter().any(|(enemy, &count)| {
                        count > 0 && pkg.enemy_data(enemy)
                            .and_then(|row| row.nonempty_str("Name")).is_some_and(|name| {
                                wanted.iter().any(|target| {
                                    name == *target || name.split_once('，').is_some_and(|(base, _)| base == *target)
                                })
                            })
                    })
            });
            if witnessed { outer["collect"]["endBook"][id] = json!({"state": 1, "progress": null}); }
        }
    }

    pub fn repair_ending_progress(pkg: &Package, theme: &str, outer: &mut Value) {
        let sort_order = match theme {
            "rogue_2" => 2,
            "rogue_6" => 3,
            _ => return,
        };
        let entries = some_or!(outer.pointer_mut("/collect/endBook").and_then(Value::as_object_mut), return);
        if entries.is_empty() {
            return;
        }
        let Some(books) = pkg.rogue_detail(theme)
            .and_then(|detail| detail.table("ArchiveComp"))
            .and_then(|archive| archive.table("Endbook"))
            .and_then(|archive| archive.list("Endbook"))
        else {
            return;
        };
        for book in (0..books.len()).filter_map(|i| books.table(i)?.table("Value")) {
            let items = some_or!(book.list("ClientEndbookItemDatas"), continue);
            for item in items.records() {
                if item.i64("SortId") != Some(sort_order) {
                    continue;
                }
                let entry = some_or!(item.str("EndBookId").and_then(|id| entries.get_mut(id)), continue);
                if entry["state"].as_i64() != Some(0) {
                    continue;
                }
                // PC 2.7.91 的 EndbookModel 无条件读取未解锁条目的 progress[0] 和 progress[1]。
                if let Some(progress) = entry.get_mut("progress").and_then(Value::as_array_mut) {
                    if matches!(progress.as_slice(), [count] if count.is_i64()) {
                        progress.push(json!(WITNESS_GOAL));
                    }
                }
            }
        }
    }
}

pub(in crate::rlv2) mod ending_details {
    //! Original-package narrative details belong to the accepted run, not to an
    //! encounter menu. These receipts are private. Only separately verified wire
    //! fields may be copied into the client report.
    use crate::rlv2::BattleOutcome;
    use dtnext_rules_core::prelude::*;
    use serde::{Deserialize, Serialize};
    use std::collections::{BTreeMap, BTreeSet};

    const ROOT: &[&str] = &["rlv2", "run", "endingDetails"];

    #[derive(Deserialize, Serialize)]
    pub(in crate::rlv2) struct ObservedBattle {
        pub(in crate::rlv2) stage: String,
        pub(in crate::rlv2) ending: Option<String>,
        pub(in crate::rlv2) victory: bool,
        /// An absent raw target-life counter is not evidence for zero loss.
        pub(in crate::rlv2) life_lost: Option<i64>,
        pub(in crate::rlv2) life_left: Option<i64>,
        pub(in crate::rlv2) healing_milli: Option<i64>,
        pub(in crate::rlv2) enemy_kills: BTreeMap<String, i64>,
        pub(in crate::rlv2) enemy_exits: BTreeMap<String, i64>,
        pub(in crate::rlv2) deployments: BTreeMap<String, i64>,
        pub(in crate::rlv2) squad: Vec<Value>,
    }

    /// Store verified private facts beside (never inside) the existing wire battle.
    pub(in crate::rlv2) fn note_battle(
        state: &mut PlayerState, index: usize, battle: &Value, outcome: &BattleOutcome,
        ending: Option<&str>,
    ) -> RuleResult {
        let theme = crate::rlv2::common::current_theme(state);
        let collect = match theme.as_deref() {
            Some("rogue_1") => true,
            Some("rogue_3" | "rogue_4" | "rogue_5") => {
                state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() == Some("NORMAL")
            }
            _ => return Ok(()),
        };
        if !collect && !(matches!(theme.as_deref(), Some("rogue_3" | "rogue_4")) && ending.is_some()) {
            return Ok(());
        }
        let key = index.to_string();
        let path = ["rlv2", "run", "steps", key.as_str(), "archiveBattle"];
        let stage = battle["stage"].as_str().filter(|id| !id.is_empty());
        if let Some(stage) = stage.filter(|_| outcome.played_out()) {
            let hp_known = outcome.hp_left.is_some() || outcome.perfect();
            let proof = ObservedBattle {
                stage: stage.to_owned(),
                ending: ending.map(str::to_owned),
                victory: battle["state"].as_i64() == Some(3),
                life_lost: battle["costHP"].as_i64().filter(|&n| n >= 0 && hp_known),
                life_left: battle["leastHP"].as_i64().filter(|&n| n >= 0 && hp_known),
                healing_milli: outcome.total_heal_milli,
                enemy_kills: if collect { outcome.enemy_kills.clone() } else { BTreeMap::new() },
                enemy_exits: outcome.enemy_exits.clone(),
                deployments: if collect { outcome.deployments.clone() } else { BTreeMap::new() },
                squad: if collect { battle["squadChars"].as_array().cloned().unwrap_or_default() } else { Vec::new() },
            };
            crate::ext::ext_write(state, &path, &proof)?;
        } else {
            crate::ext::ext_remove(state, &path)?;
        }
        Ok(())
    }

    pub(in crate::rlv2) fn observed_battles(state: &mut PlayerState) -> Vec<ObservedBattle> {
        crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default().object_values()
            .filter_map(|row| row.get("archiveBattle"))
            .filter_map(|row| serde_json::from_value(row.clone()).ok())
            .collect()
    }

    #[derive(Deserialize, Serialize)]
    struct SceneChoice {
        scene: String,
        choice: String,
        authored_details: Vec<String>,
    }

    #[derive(Deserialize, Serialize)]
    struct Purchase {
        id: String,
        count: i64,
        currency: String,
        paid: i64,
    }

    #[derive(Deserialize, Serialize, PartialEq, Eq)]
    struct Region {
        source: Option<String>,
        destination: String,
    }

    fn current_step(current: &Value) -> Option<usize> {
        let cursor = &current["player"]["cursor"];
        let zone = cursor["zone"].as_i64().filter(|&n| n > 0)?;
        let place = cursor["position"].as_object()?;
        current["player"]["trace"].as_array()?.iter().rposition(|step| {
            step["zone"].as_i64() == Some(zone) && step["position"].as_object() == Some(place)
        })
    }

    fn append<T>(state: &mut PlayerState, path: &[&str], fact: T) -> RuleResult
    where T: Serialize + serde::de::DeserializeOwned {
        let mut facts = crate::ext::ext_read::<Vec<T>>(state, path)?.unwrap_or_default();
        facts.push(fact);
        crate::ext::ext_write(state, path, &facts).map(|_| ())
    }

    pub(in crate::rlv2) fn note_scene_choice(
        state: &mut PlayerState, pkg: &Package, current: &Value, scene_id: &str, choice_id: &str, now: i64,
    ) -> RuleResult {
        let Some(index) = current_step(current) else { return Ok(()); };
        let Some(theme) = current["game"]["theme"].as_str() else { return Ok(()); };
        let Some(detail) = pkg.rogue_detail(theme) else { return Ok(()); };
        if detail.dict_record("ChoiceScenes", scene_id).is_none()
            || detail.dict_record("Choices", choice_id).is_none()
        { return Ok(()); }
        crate::rlv2::endbook::note_scene_entered(state, pkg, theme, &detail, scene_id, now)?;
        let authored_details = detail.records("EndingDetailList").filter_map(|row| {
            if row.str("ChoiceSceneId") != Some(scene_id) { return None; }
            let params = row.list("ParamList")?;
            // A verified choice or the begin of its dice event does not prove
            // the outcome of an authored result/threshold row.
            if !(0..params.len()).any(|i| params.str(i) == Some(choice_id)) { return None; }
            row.nonempty_str("TextId").map(str::to_owned)
        }).collect();
        append(state, &[ROOT, &["choice", &index.to_string()]].concat(), SceneChoice {
            scene: scene_id.to_owned(),
            choice: choice_id.to_owned(),
            authored_details,
        })
    }

    /// A Mini Theater insertion is one accepted option that actually debited
    /// gold. The two-ingot price is not two insertions, and refunds do not count.
    pub(in crate::rlv2) fn note_paid_choice(
        state: &mut PlayerState, pkg: &Package, current: &Value, scene_id: &str, choice_id: &str,
        paid_gold: i64,
    ) -> RuleResult {
        if paid_gold <= 0 || current["game"]["theme"].as_str() != Some("rogue_1") { return Ok(()); }
        let (Some(index), Some(detail)) = (current_step(current), pkg.rogue_detail("rogue_1")) else { return Ok(()); };
        let scene = detail.dict_record("ChoiceScenes", scene_id);
        let choice = detail.dict_record("Choices", choice_id);
        if scene.and_then(|row| row.str("Title")) != Some("微型舞台")
            || choice.and_then(|row| row.str("Title")) != Some("投入硬币")
            || choice.and_then(|row| row.str("Description")) != Some("消耗<@ro.lose>2</>源石锭")
        { return Ok(()); }
        let key = index.to_string();
        let path = &[ROOT, &["coin", &key]].concat();
        let old = crate::ext::ext_get_i64(state, path).unwrap_or(0);
        crate::ext::ext_set_i64(state, path, old.saturating_add(1)).map(|_| ())
    }

    pub(in crate::rlv2) fn coin_insertions(state: &mut PlayerState) -> RuleResult<(i64, i64)> {
        let rows = crate::ext::ext_read::<BTreeMap<String, i64>>(state, &[ROOT, &["coin"]].concat())?
            .unwrap_or_default();
        Ok(rows.into_values().fold((0_i64, 0_i64), |(total, max), value| {
            (total.saturating_add(value), max.max(value))
        }))
    }

    pub(in crate::rlv2) fn purchase_spent(state: &mut PlayerState, currency: &str) -> RuleResult<i64> {
        let rows = crate::ext::ext_read::<BTreeMap<String, Vec<Purchase>>>(state, &[ROOT, &["purchase"]].concat())?
            .unwrap_or_default();
        Ok(rows.into_values().flatten().filter(|row| row.currency == currency && row.paid > 0)
            .map(|row| row.paid).fold(0, i64::saturating_add))
    }

    pub(in crate::rlv2) fn note_purchase(
        state: &mut PlayerState, pkg: &Package, current: &Value, item_id: &str,
        count: i64, price_id: &str, paid: i64,
    ) -> RuleResult {
        let Some(index) = current_step(current) else { return Ok(()); };
        if current["game"]["theme"].as_str().and_then(|id| pkg.rogue_detail(id)).is_none()
            || item_id.is_empty() || count <= 0 || paid < 0
        { return Ok(()); }
        append(state, &[ROOT, &["purchase", &index.to_string()]].concat(), Purchase {
            id: item_id.to_owned(), count, currency: price_id.to_owned(), paid,
        })
    }

    pub(in crate::rlv2) fn note_region(
        state: &mut PlayerState, pkg: &Package, current: &Value, source: Option<i64>, destination: i64,
    ) -> RuleResult {
        let Some(detail) = current["game"]["theme"].as_str().and_then(|id| pkg.rogue_detail(id)) else { return Ok(()); };
        let zone = |index: i64| {
            let id = current["map"]["zones"][index.to_string()]["id"].as_str()?;
            detail.dict_record("Zones", id).is_some().then_some(id)
        };
        let Some(destination) = zone(destination) else { return Ok(()); };
        let source = source.and_then(zone);
        if source == Some(destination) { return Ok(()); }
        let path = &[ROOT, &["region"]].concat();
        let mut facts = crate::ext::ext_read::<Vec<Region>>(state, path)?.unwrap_or_default();
        let next = Region { source: source.map(str::to_owned), destination: destination.to_owned() };
        if facts.last() == Some(&next) { return Ok(()); }
        facts.push(next);
        crate::ext::ext_write(state, path, &facts).map(|_| ())
    }

    fn scene_choices(state: &mut PlayerState) -> RuleResult<BTreeMap<String, Vec<SceneChoice>>> {
        Ok(crate::ext::ext_read(state, &[ROOT, &["choice"]].concat())?.unwrap_or_default())
    }

    pub(in crate::rlv2) fn sami_contest_plays(state: &mut PlayerState) -> RuleResult<i64> {
        // 北地巫师竞技仅首次报名和继续参与扣款，领取结果不另算一轮。
        Ok(scene_choices(state)?.into_values().map(|choices| {
            choices.iter().filter(|row| {
                matches!(row.choice.as_str(), "choice_ro3_ent1_1" | "choice_ro3_ent1_4")
            }).count() as i64
        }).max().unwrap_or(0))
    }

    pub(in crate::rlv2) fn sami_contest_misses(state: &mut PlayerState, current: &Value) -> RuleResult<usize> {
        let step = current_step(current).or_bad_request("北地巫师竞技缺少当前节点记录")?.to_string();
        let choices = crate::ext::ext_read::<Vec<SceneChoice>>(state, &[ROOT, &["choice", &step]].concat())?
            .unwrap_or_default();
        // 续报与领奖交替出现。遇到上一次获奖或首次报名时，连续空奖计数结束。
        Ok(choices.iter().rev().filter(|row| row.choice != "choice_ro3_ent1_4")
            .take_while(|row| row.choice == "choice_ro3_ent1_9").count())
    }

    /// Committed visits are deduplicated by node and scene: five choices in the
    /// same encounter are not five visits. Kept distinct from text-matcher hits.
    pub(in crate::rlv2) fn visited_scenes(
        state: &mut PlayerState, detail: &Record<'_>,
    ) -> RuleResult<BTreeMap<String, i64>> {
        let steps = scene_choices(state)?;
        let mut counts = BTreeMap::<String, i64>::new();
        for facts in steps.into_values() {
            let titles = facts.into_iter().filter_map(|row| {
                detail.dict_record("ChoiceScenes", &row.scene)?.nonempty_str("Title")
            }).collect::<BTreeSet<_>>();
            for title in titles {
                let count = counts.entry(title.to_owned()).or_default();
                *count = count.saturating_add(1);
            }
        }
        Ok(counts)
    }

    pub(in crate::rlv2) fn passed_regions(state: &mut PlayerState) -> RuleResult<BTreeSet<String>> {
        let rows = crate::ext::ext_read::<Vec<Region>>(state, &[ROOT, &["region"]].concat())?
            .unwrap_or_default();
        Ok(rows.into_iter().filter_map(|row| row.source).collect())
    }

    /// The regular report counts actual purchases, not quote previews or quantity
    /// within a stock slot. Old in-progress games can still have the legacy counter.
    pub(in crate::rlv2) fn purchase_count(state: &mut PlayerState) -> RuleResult<i64> {
        let steps = crate::ext::ext_read::<BTreeMap<String, Vec<Purchase>>>(state, &[ROOT, &["purchase"]].concat())?
            .unwrap_or_default();
        Ok(steps.into_values().map(|facts| facts.len() as i64).fold(0, i64::saturating_add))
    }
}
