use crate::rlv2::{self as engine, scene::ChoiceRow};
use dtnext_rules_core::prelude::*;

use super::{ChoiceRules, SceneStyle};

type NativeMenu = fn(&Record<'_>, &str) -> Option<Vec<String>>;
const NATIVE_MENUS: [NativeMenu; 10] = [
    blackstream_reward_claim,
    garden_market_menu,
    authored_one_step_menus,
    super::routes::castle_music_menu,
    super::grid::authored_task_menu,
    engine::rogue_4_story::scene_options,
    engine::rogue_2_story::scene_options,
    engine::rogue_2_events::scene_options,
    engine::rogue_3_exchange::scene_options,
    engine::rogue_3_story::scene_options,
];

fn authored_one_step_menus(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_")?.rsplit_once('_')?;
    let (title, count, native_menu): (&str, usize, &[usize]) = match family {
        "blood2" => ("以血还血", 3, &[1, 2, 3]),
        // Only the fixed branches have sufficient source data in this package.
        "bottle3" => ("废品地摊", 3, &[1, 3]),
        "bottle4" => ("“鉴赏家”", 4, &[1, 2, 3, 4]),
        "recruit1" => ("委托冒险者", 3, &[1, 2, 3]),
        "recruit2" => ("“皇家争执”", 2, &[1, 2]),
        "ro2_blood2" => ("残存微光", 3, &[1, 2, 3]),
        "ro2_recruit1" => ("重返家园", 3, &[1, 2, 3]),
        "ro2_recruit2" => ("引火之木", 2, &[1, 2]),
        "ro3_rec1" => ("野外生存专家", 3, &[1, 2, 3]),
        _ => return None,
    };
    let row = detail.dict_record("ChoiceScenes", scene)?;
    if row.str("Title") != Some(title) { return None; }
    let expected = |index: usize| {
        let option = format!("choice_{family}_{index}");
        let end = format!("scene_{family}_{index}");
        (detail.dict_record("Choices", &option)?.str("NextSceneId") == Some(end.as_str())
            && detail.dict_record("ChoiceScenes", &end)?.str("Title") == Some(title)).then_some(option)
    };
    if step == "enter" {
        return native_menu.iter().map(|&index| expected(index)).collect();
    }
    let step = step.parse::<usize>().ok().filter(|n| (1..=count).contains(n))?;
    expected(step)?;
    Some(vec!["choice_leave".into()])
}

fn garden_market_menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (option, next) = match scene {
        "scene_ro5_market_21" => (Some("choice_ro5_market_35"), "scene_ro5_market_22"),
        "scene_ro5_market_23" => (Some("choice_ro5_market_37"), "scene_ro5_market_24"),
        "scene_ro5_market_25" => (Some("choice_ro5_market_41"), "scene_ro5_market_22"),
        // The original destination and its narration exist, but it does
        // not identify the trade partners/items. Only expose the safe exit.
        "scene_ro5_market_22" | "scene_ro5_market_24" | "scene_ro5_market_26" => (None, ""),
        _ => return None,
    };
    if detail.dict_record("ChoiceScenes", scene)?.str("Title") != Some("点睛") { return None; }
    let mut result = Vec::new();
    if let Some(option) = option {
        if detail.dict_record("Choices", option)?.str("NextSceneId") != Some(next)
            || detail.dict_record("ChoiceScenes", next)?.str("Title") != Some("点睛") {
            return None;
        }
        result.push(option.into());
    }
    detail.dict_record("Choices", "choice_leave")?;
    result.push("choice_leave".into());
    Some(result)
}

fn blackstream_reward_claim(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    if scene == "scene_ro6_wish_1" {
        return (detail.dict_record("ChoiceScenes", scene)?.str("Title") == Some("无人商店")
            && detail.dict_record("Choices", "choice_leave").is_some()).then(|| vec!["choice_leave".into()]);
    }
    let choice = match scene {
        "scene_ro6_normal4_26" => "choice_ro6_normal4_26",
        "scene_ro6_normal4_27" => "choice_leave",
        _ => return None,
    };
    (detail.dict_record("ChoiceScenes", scene)?.str("Title") == Some("被歌颂的影子")
        && detail.dict_record("Choices", choice).is_some()).then(|| vec![choice.into()])
}

pub(in crate::rlv2) fn established_choices(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    // These established menus recognize their native scene ID. The order is
    // intentional and holds even when reading a scene from an older snapshot.
    NATIVE_MENUS.into_iter().find_map(|menu| menu(detail, scene))
}

impl ChoiceRules {
    pub(in crate::rlv2) fn existing_condition(
        self, pkg: Option<&Package>, current: &Value, player: &Value, detail: &Record<'_>, row: &ChoiceRow,
    ) -> Option<bool> {
        let id = row.id.as_str();
        if self.grid.is_some() && row.ty == engine::choice::CHOICE_USE_STASHED_TICKET {
            return Some(engine::recruit::stashed_ticket_count(current) > 0);
        }
        engine::rogue_5_copper::relic_exchange::choice_available(detail, current, id)
            .or_else(|| (id == "choice_ro5_double4b_4").then(|| {
                // A success condition is not an additional participation fee.
                current["module"]["copper"]["bag"].as_object().is_some_and(|bag| !bag.is_empty())
            }))
            .or_else(|| engine::rogue_5_copper::divine_choice_available(pkg, detail, current, player, id, &row.description))
            .or_else(|| engine::rogue_4_story::choice_condition(current, id))
            .or_else(|| engine::portal::sky_choice_condition(current, player, row))
            .or_else(|| engine::rogue_3_story::choice_condition(current, id))
            .or_else(|| engine::rogue_3_exchange::is_exchange(id).then(|| engine::rogue_3_exchange::allowed(current, detail, id)))
            .or_else(|| engine::rogue_3_exchange::choice_condition(detail, current, id))
            .or_else(|| engine::rogue_5_mechanics::choice_condition(current, player, id))
            .or_else(|| {
                if engine::rogue_6_story::handles(id) || matches!(
                    id, "choice_ro6_scout_1" | "choice_ro6_scout_3" | "choice_ro6_final1_8" | "choice_ro6_final1_10"
                ) {
                    return Some(engine::rogue_6_story::allowed(current, id));
                }
                match id {
                    "choice_ro6_normal3_2" => Some(engine::scrap::has_instance(current, "rogue_6_scrap_G_01")),
                    "choice_ro6_normal5_1" => Some(current["module"]["gridZone"]["stepRemain"].i64_or_zero() >= 3),
                    "choice_ro6_normal5_3" => Some(engine::has_relic(current, engine::rogue_6_relics::SOURCE_KEY)),
                    _ => None,
                }
            })
    }

    pub(in crate::rlv2) fn show_choice(
        self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
        id: &str, now: i64, select: bool,
    ) -> bool {
        self.coin.is_none_or(|coin| coin.show(state, pkg, current, id, select))
            && (!select || self.grid.is_none_or(|grid| grid.show(state, detail, current, id, now)))
    }
}

pub(in crate::rlv2) fn text_fallback_condition(
    current: &Value, player: &Value, detail: &Record<'_>, id: &str,
) -> Option<bool> {
    engine::rogue_2_story::choice_available(current, player, id)
        .or_else(|| engine::rogue_2_events::choice_available(detail, current, id))
}

pub(in crate::rlv2) type BadgeMenu = ([u8; 6], usize, bool);

impl SceneStyle {
    pub(in crate::rlv2) fn commissioned(
        self, node: i64, detail: &Record<'_>, player: &Value, now: i64, index: i64,
    ) -> Option<Value> {
        (self == Self::Commission && node == engine::rogue_2_commission::NODE)
            .then(|| engine::rogue_2_commission::offer(detail, player, now, index))
    }

    pub(in crate::rlv2) fn rest_badges(self, node: i64, current: &Value, scenes: &mut Vec<String>) -> Option<BadgeMenu> {
        if self != Self::BadgeRest || node != engine::EV_REST {
            return None;
        }
        let options = engine::rogue_4_upgrade::rest_options(current);
        let badge = engine::rogue_4_story::has_badge(current);
        let recruit = options.2;
        scenes.retain(|id| match id.as_str() {
            "scene_ro4_rest1_enter" | "scene_ro4_rest2_enter" => !badge && !recruit,
            "scene_ro4_rest3_enter" => !badge && recruit,
            "scene_ro4_rest4_enter" | "scene_ro4_rest5_enter" => badge && !recruit,
            "scene_ro4_rest6_enter" => badge && recruit,
            _ => false,
        });
        Some(options)
    }

    pub(in crate::rlv2) fn reserved(self, key: &str) -> bool {
        match self {
            Self::BadgeRest => engine::rogue_4_story::reserved_scene(key),
            Self::Commission => engine::rogue_2_story::story_scene(key),
            _ => false,
        }
    }

    pub(in crate::rlv2) fn excludes_relic(self, detail: &Record<'_>, key: &str) -> bool {
        match self {
            Self::Rogue1 => engine::rogue_1_endings::route_item(key),
            Self::Commission => engine::rogue_2_story::quest_relic(detail, key),
            Self::CoinRest => matches!(key, engine::rogue_5_mechanics::WHISTLE | engine::rogue_5_mechanics::TOWER | "rogue_5_relic_farmer_2"),
            _ => false,
        }
    }
}

pub(in crate::rlv2) fn rest_harvest_unlocked(pkg: &Package, current: &Value) -> bool {
    engine::rogue_5_copper::active_buffs(pkg, current).iter().any(|buff| {
        buff.key == "set_choice_dynamic_param"
            && buff.text("key").as_deref() == Some("ro5_rest_update_lv")
            && buff.num("value").is_some_and(|v| v > 0.0)
    })
}

pub(in crate::rlv2) use engine::rogue_1_endings::route_scene as is_route_scene;
