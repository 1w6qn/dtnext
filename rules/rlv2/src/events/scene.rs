mod conditions;
mod content;
pub(crate) mod encounter;
pub(crate) mod menu;

pub(crate) use conditions::{
    authored_choice_condition, authored_idea_cost, authored_idea_id, available_hope,
    choice_costs_affordable, described_collapse_increase, garden_gold_cost,
    garden_hp_copper_exchange, garden_instrument_cost, scene_choice_available_id,
    scene_choice_available_id_native, scene_choice_available_with_pkg,
};
pub(crate) use content::{build_scene_content, item_pool, item_pool_kind};

use crate::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::SeededRng;
use crate::random::{pool_index, pool_pick_indices, rng_below};
use crate::{has_relic, development, portal, recruit, scrap};
use crate::runtime::profile::choice::{self as selection, rewards, routes, SceneStyle};

pub(crate) use crate::event_kind::{
    BATTLE_SHOP as EV_BATTLE_SHOP, EXPEDITION as EV_EXPEDITION, PORTAL as EV_PORTAL,
    REST as EV_REST, SACRIFICE as EV_SACRIFICE, SHOP as EV_SHOP, STORY as EV_STORY,
    STORY_HIDDEN as EV_STORY_HIDDEN, WISH as EV_WISH,
};
use crate::event_kind::VISIBLE_PATH as EV_EVACUATE;

#[derive(Clone)]
pub(crate) struct ChoiceRow {
    // Native display hints (including ForceShowWhenOnlyLeave, SortId, and
    // IsHiddenChoice) are not server permission guards. The menu snapshot
    // remains authoritative, including hidden supports projected by a script.
    pub(crate) id: String,
    pub(crate) ty: i64,
    pub(crate) next_scene: String,
    pub(crate) func_icon: String,
    pub(crate) item_id: String,
    pub(crate) locked: String,
    pub(crate) description: String,
}

fn choice_row(id: &str, value: Record<'_>) -> Option<ChoiceRow> {
    let display = value.table("DisplayData")?;
    Some(ChoiceRow {
        id: id.to_owned(),
        ty: value.enum_value("Type")?,
        next_scene: value.str("NextSceneId").unwrap_or_default().to_owned(),
        func_icon: display.str("FuncIconId").unwrap_or_default().to_owned(),
        item_id: display.str("ItemId").unwrap_or_default().to_owned(),
        locked: value.str("LockedCoverDesc").unwrap_or_default().to_owned(),
        description: value.str("Description").unwrap_or_default().to_owned(),
    })
}

pub(crate) fn detail_choices(detail: &Record<'_>) -> RuleResult<Vec<ChoiceRow>> {
    let choices = detail.list("Choices").or_internal("缺少场景选项配置")?;
    (0..choices.len()).map(|i| {
        let row = choices.table(i).or_internal("场景选项记录无效")?;
        let value = row.table("Value").or_internal("场景选项内容缺失")?;
        choice_row(row.require_str("Key")?, value).or_internal("场景选项类型或显示配置无效")
    }).collect()
}

pub(crate) fn find_choice(detail: &Record<'_>, id: &str) -> Option<ChoiceRow> {
    choice_row(id, detail.dict_record("Choices", id)?)
}

pub(crate) fn theme_number(theme: &str) -> i64 {
    theme
        .strip_prefix("rogue_")
        .and_then(|rest| rest.parse::<i64>().ok())
        .unwrap_or(0)
}

/// 专属条件还会修改可选状态，必须在主题投影完成后检查。
pub(crate) fn ensure_exit(scene: &mut Value) {
    let choices = some_or!(scene["choices"].as_object_mut(), return);
    if !choices.values().any(|enabled| enabled == 1) {
        choices.insert("choice_leave".into(), json!(1));
        scene["choiceAdditional"]["choice_leave"] = json!({"rewards":[]});
    }
}

pub(crate) fn relic_reward_count(description: &str) -> usize {
    description.split("get>").skip(1).find_map(|effect| {
        let (value, tail) = effect.split_once("</>")?;
        let context = tail.split(['<', '，', '。', '；']).next()?;
        if !context.contains("收藏品") {
            return None;
        }
        value.trim().trim_end_matches('件').parse::<usize>().ok()
    }).unwrap_or(1).clamp(1, 10)
}

/// 内容包缺少奖励池映射，暂按 FuncIconId 归类。水月的任务奖励池未收录，不提前抽取。
fn roll_choice_rewards(
    state: &mut PlayerState,
    detail: &Record<'_>,
    theme: &str,
    current: &Value,
    stem: &str,
    choice: &ChoiceRow,
    event_index: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Vec<Value> {
    if stem.contains("task") || (theme == "rogue_2" && !choice.item_id.is_empty()) {
        return Vec::new();
    }
    if let Some(id) = rewards::encounter_relic(state, current, &choice.id, &format!("e_{event_index}")) {
        return vec![json!({"id":id,"type":"ITEM","count":1})];
    }
    let kind = match choice.func_icon.as_str() {
        "relic" => "relic",
        "totem" => "totem",
        "unknown" if choice.description.contains("密文板") => "totem",
        "unknown"
            if choice.description.contains("随机收藏品")
                || choice.description.contains("随机神秘收藏品") =>
        {
            "relic"
        }
        _ => return Vec::new(),
    };
    let pool = rewards::pool(state, detail, current, theme, kind);
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = SeededRng::new(crate::random::keyed(
        state, current, "scene-reward", &format!("{event_index}|{}", choice.id),
    ));
    let count = if kind == "relic" {
        relic_reward_count(&choice.description)
    } else {
        1
    };
    let picked = pool_pick_indices(&mut rng, &pool, count, pool_config, item_pool_kind(kind));
    picked.into_iter()
        .map(|index| {
            json!({
        "id":pool[index],"type":"ITEM","count":1
            })
        })
        .collect()
}
