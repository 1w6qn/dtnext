mod choices;
mod effects;
mod native;
mod resolution;
mod rewards;

use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};

use super::{document, draw_count, draw_event, drawable, records, CopperDraw, THEME};
use crate::rlv2::{
    next_event_index, pending_event, pick_n, rogue_5_mechanics, scene_choice_available_id, seed,
    RogueTables,
};

pub(in crate::rlv2) use choices::{
    battle_stage, choice_available, next_scene, project_options, trial_failure,
};
pub(in crate::rlv2) use effects::followup;

const PATH: &[&str] = &["rlv2", "run", "copperDivine"];

#[derive(Default)]
struct Coins {
    flower: usize,
    balance: usize,
    hazard: usize,
}

#[derive(Default, Serialize, Deserialize)]
struct Outcome {
    scene: String,
    options: Vec<String>,
    items: Vec<(String, i64)>,
    #[serde(skip)]
    relics: usize,
    #[serde(skip)]
    rare: bool,
    coins: usize,
    tickets: usize,
}

impl Outcome {
    fn item(&mut self, id: &str, count: i64) {
        self.items.push((id.into(), count));
    }

    fn use_chest_hints(&mut self, scene: &Value) {
        let hinted: BTreeSet<_> = [1, 2, 11]
            .into_iter()
            .filter_map(|option| {
                scene["choiceAdditional"][format!("choice_ro5_chest_{option}")]["rewards"][0]["id"]
                    .as_str()
            })
            .collect();
        if !hinted.is_empty() {
            self.relics = 0;
            for id in hinted {
                self.item(id, 1);
            }
        }
    }

    fn next_scene(self, detail: &Record<'_>, current: &Value, player: &Value) -> Value {
        let options = if self.options.is_empty() {
            vec!["choice_leave".into()]
        } else {
            self.options
        };
        let mut choices = BTreeMap::new();
        let mut additional = BTreeMap::new();
        for id in options {
            let enabled = scene_choice_available_id(current, player, detail, &id);
            choices.insert(id.clone(), i64::from(enabled));
            additional.insert(id, json!({"rewards":[]}));
        }
        json!({
            "id":self.scene, "choices":choices, "choiceAdditional":additional, "independent":false
        })
    }
}

struct Settlement<'a> {
    state: &'a mut PlayerState,
    pkg: &'a crate::Context<'a>,
    detail: &'a Record<'a>,
    current: &'a mut Value,
    player: &'a mut Value,
    now: i64,
    event: &'a str,
}

pub(in crate::rlv2) fn begin(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    scene: &Value,
    choice: &str,
    next_scene: &str,
    now: i64,
) -> RuleResult<Option<Value>> {
    let (family, id) = some_or!(resolution::selector(choice), return Ok(None));
    if let Some((flower, minimum)) = choices::held_suit_limit(detail, choice) {
        RuleError::reject_if(
            !choices::holds_suit(pkg, current, flower, minimum)?,
            "持有的通宝币制不满足检定条件",
        )?;
    }
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    let bag = current["module"]["copper"]["bag"]
        .as_object()
        .filter(|bag| !bag.is_empty())
        .or_bad_request("钱盒里没有通宝")?;
    let seq = next_event_index(state)?;
    let random_seed = seed(now, THEME, &format!("divine|{choice}|{seq}"));
    let indexes = drawable_indexes(pkg, detail, &coins, bag, family, id)?;
    let copper = pick_n(random_seed, &indexes, draw_count(&module, current)?);
    let counts = coin_counts(pkg, &coins, bag, &copper)?;

    let mut outcome = Outcome {
        scene: next_scene.into(),
        ..Default::default()
    };
    let number = resolution::resolve(&counts, family, id, &mut outcome);
    let divine_event_id = format!("rogue_5_copperEve_{number}");
    native::check(pkg, &module, &divine_event_id, family, id, &mut outcome)?;
    if family == "chest" && id == 4 && counts.flower > 0 {
        outcome.use_chest_hints(scene);
    }
    if outcome.relics > 0 {
        for id in rogue_5_mechanics::pick_relics(
            state,
            detail,
            current,
            outcome.rare,
            random_seed ^ 1,
            outcome.relics,
        )? {
            outcome.item(&id, 1);
        }
    }
    if outcome.scene.is_empty() {
        outcome.scene = scene["id"]
            .as_str()
            .or_internal("投钱检定场景缺失")?
            .to_owned();
    }

    super::agent::record_draw(pkg, state, choice)?;
    let result = CopperDraw {
        hit_reason: copper.iter().map(|id| (id.clone(), 0)).collect(),
        copper,
        divine_event_id,
        exchange_info: Vec::new(),
    };
    let event = draw_event(state, &result)?;
    let index = event["index"].as_str().or_internal("投钱检定编号缺失")?;
    crate::ext::ext_set(state, &[PATH, &[index]].concat(), json!(outcome))?;
    Ok(Some(event))
}

fn drawable_indexes(
    pkg: &Package,
    detail: &Record<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    bag: &Map<String, Value>,
    family: &str,
    id: u16,
) -> RuleResult<Vec<String>> {
    let indexes: Vec<_> = bag
        .iter()
        .filter(|(_, coin)| drawable(detail, coin))
        .map(|(index, _)| index.clone())
        .collect();
    RuleError::reject_if(indexes.is_empty(), "钱盒里没有可以投出的通宝")?;
    if family == "chest" {
        let held = coin_counts(pkg, coins, bag, &indexes)?;
        RuleError::reject_if(
            (id == 4 && held.flower == 0) || (id == 5 && held.hazard == 0),
            "钱盒里没有检定要求的币制",
        )?;
    }
    Ok(indexes)
}

fn coin_counts<'a>(
    pkg: &Package,
    coins: &BTreeMap<&str, Record<'_>>,
    bag: &Map<String, Value>,
    indexes: impl IntoIterator<Item = &'a String>,
) -> RuleResult<Coins> {
    let mut counts = Coins::default();
    for index in indexes {
        let coin = bag[index]["id"]
            .as_str()
            .and_then(|id| coins.get(id))
            .or_internal("钱盒记录了未知通宝")?;
        let suit = coin
            .i64("LuckyLevel")
            .and_then(|v| pkg.enum_name("enum__Torappu_RoguelikeCopperLuckyLevel", v));
        let all = coin.bool("IsAllLuckyLevel") == Some(true);
        counts.flower += usize::from(all || suit == Some("HIGH"));
        counts.balance += usize::from(all || suit == Some("MID"));
        counts.hazard += usize::from(all || suit == Some("LOW"));
    }
    Ok(counts)
}

pub(super) fn pending(state: &mut PlayerState, event: &Value) -> bool {
    event["index"]
        .as_str()
        .is_some_and(|index| crate::ext::ext_get(state, &[PATH, &[index]].concat()).is_some())
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    event: &Value,
    now: i64,
) -> RuleResult<bool> {
    let index = some_or!(event["index"].as_str(), return Ok(false));
    let path = &[PATH, &[index]].concat();
    let outcome = some_or!(crate::ext::ext_get(state, path), return Ok(false));
    let outcome: Outcome =
        serde_json::from_value(outcome).map_err(|_| RuleError::internal("投钱检定状态无效"))?;
    let detail = pkg.rogue_detail(THEME).or_internal("界园内容缺失")?;
    let mut player = current["player"].take();
    let existing = player["pending"].as_array().map_or(0, Vec::len);
    Settlement {
        state,
        pkg,
        detail: &detail,
        current,
        player: &mut player,
        now,
        event: index,
    }
    .grant_draw(&outcome)?;
    let scene = outcome.next_scene(&detail, current, &player);
    let seq = next_event_index(state)?;
    let pending = player["pending"]
        .as_array_mut()
        .or_internal("界园事件队列缺失")?;
    // 发奖触发的事件先处理，后续场景排在原有队列之前。
    let index = pending.len().saturating_sub(existing);
    pending.insert(index, pending_event("SCENE", seq, json!({"scene":scene})));
    current["player"] = player;
    crate::ext::ext_remove(state, path)?;
    Ok(true)
}
