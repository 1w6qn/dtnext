use crate::scene::ChoiceRow;
use dtnext_rules_core::prelude::*;

use crate::runtime::profile::choice::{ChoiceRules, SceneStyle};

type NativeMenu = fn(&Record<'_>, &str) -> Option<Vec<String>>;
const NATIVE_MENUS: [NativeMenu; 7] = [
    crate::rogue_6_story::incident_battle_menu,
    incident_battle_menu,
    blackstream_reward_claim,
    garden_market_menu,
    authored_one_step_menus,
    crate::runtime::profile::choice::routes::castle_music_menu,
    crate::runtime::profile::choice::grid::authored_task_menu,
];
type LocalMenu = fn(crate::catalog::SceneMenus<'_>, &Record<'_>, &str) -> Option<Vec<String>>;
const LOCAL_MENUS: [LocalMenu; 5] = [
    crate::rogue_4_story::scene_options,
    crate::rogue_2_story::scene_options,
    crate::rogue_2_events::scene_options,
    crate::rogue_3_exchange::scene_options,
    crate::rogue_3_story::scene_options,
];

fn incident_battle_menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_")?.rsplit_once('_')?;
    // 入口为第 0 幕，后续按原包幕号索引，空列表为只可离开的末幕。
    let steps: &[&[u8]] = match family {
        "ro2_bat1" | "ro2_bat2" | "ro2_t1" | "ro2_t2" | "ro2_t3" | "ro2_t4"
        | "ro2_t5" | "ro4_bat1" | "ro4_bat2" => &[&[1, 2], &[3], &[]],
        "ro3_bat1" | "ro3_bat2" | "ro3_bat3" | "ro3_bat4" => &[&[1, 2, 3], &[4], &[], &[]],
        "ro4_bat3" | "ro4_bat4" => &[&[1, 2, 4], &[3], &[5], &[]],
        "ro5_bat1" | "ro5_bat2" | "ro5_bat5" | "ro5_bat7" => &[&[1, 2, 3], &[4], &[5], &[]],
        "ro5_bat3" => &[&[1, 2, 6, 3], &[4], &[5], &[], &[]],
        _ => return None,
    };
    let index = if step == "enter" { 0 } else { step.parse::<usize>().ok()? };
    let options = steps.get(index)?;
    detail.dict_record("ChoiceScenes", scene)?;
    if options.is_empty() {
        return Some(vec!["choice_leave".into()]);
    }
    options.iter().map(|index| {
        let id = format!("choice_{family}_{index}");
        detail.dict_record("Choices", &id)?;
        Some(id)
    }).collect()
}

fn authored_one_step_menus(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (family, step) = scene.strip_prefix("scene_")?.rsplit_once('_')?;
    let (title, count, native_menu): (&str, usize, &[usize]) = match family {
        "hp" => ("扎营", 1, &[1]),
        "gold" => ("善良的木偶", 1, &[1]),
        "population" => ("讲故事的人", 1, &[1]),
        "up1" => ("先遣小队", 1, &[1]),
        "up2" => ("高卢老兵", 1, &[1]),
        "trade1" => ("迷幻烛火", 2, &[1, 2]),
        "trade2" => ("哥伦比亚酒商", 2, &[1, 2]),
        "trade3" => ("“锡人”", 2, &[1, 2]),
        "1" => ("剧目需求", 2, &[1, 2]),
        "2" => ("狂舞之人", 2, &[1, 2]),
        "4" => ("“石中剑”", 3, &[1, 2, 3]),
        "blood1" => ("邪恶之棺", 2, &[1, 2]),
        "blood2" => ("以血还血", 3, &[1, 2, 3]),
        "bottle1" => ("暗门", 2, &[1, 2]),
        "bottle2" => ("密室", 2, &[1, 2]),
        // Only the fixed branches have sufficient source data in this package.
        "bottle3" => ("废品地摊", 3, &[1, 3]),
        "bottle4" => ("“鉴赏家”", 4, &[1, 2, 3, 4]),
        "recruit1" => ("委托冒险者", 3, &[1, 2, 3]),
        "recruit2" => ("“皇家争执”", 2, &[1, 2]),
        "ro2_2" => ("海边的歌者", 2, &[1, 2]),
        "ro2_key" => ("天灾信使", 2, &[1, 2]),
        "ro2_hp" => ("扎营", 1, &[1]),
        "ro2_hp2" => ("噬尘扩散", 1, &[1]),
        "ro2_up1" => ("先遣小队", 1, &[1]),
        "ro2_up2" => ("灯塔看守人", 1, &[1]),
        "ro2_dice2" => ("阴云如聚", 1, &[1]),
        "ro2_blood2" => ("残存微光", 3, &[1, 2, 3]),
        "ro2_recruit1" => ("重返家园", 3, &[1, 2, 3]),
        "ro2_recruit2" => ("引火之木", 2, &[1, 2]),
        "ro3_rec1" => ("野外生存专家", 3, &[1, 2, 3]),
        "ro3_rec2" => ("在地公共信号放大站756号", 3, &[2, 3, 1]),
        "ro3_res1" => ("吉兆", 2, &[1, 2]),
        "ro3_res2" => ("雨！", 2, &[1, 2]),
        "ro3_res3" => ("随到随取", 2, &[1, 2]),
        "ro3_spring" => ("度假胜地", 1, &[1]),
        "ro3_normal1" => ("萨米之语", 1, &[1]),
        "ro3_normal2" => ("乌萨斯", 3, &[1, 2, 3]),
        "ro3_normal3" => ("无用之物", 3, &[1, 2, 3]),
        "ro4_res1" => ("解惑", 3, &[1, 2, 3]),
        "ro4_res2" => ("高空坠物", 2, &[1, 2]),
        "ro4_res3" => ("好心的女士", 3, &[1, 2, 3]),
        "ro4_res4" => ("在故事结束之后", 3, &[1, 2, 3]),
        "ro4_res5" => ("竣工仪式", 2, &[1, 2]),
        "ro5_res1" => ("偏安", 3, &[1, 2, 3]),
        "ro6_res5" => ("敲动杠杆", 3, &[1, 2, 3]),
        "ro6_relic1" => ("血衣之下", 4, &[1, 2, 3, 4]),
        "ro6_relic2" => ("擒与缚", 3, &[1, 2, 3]),
        _ => return None,
    };
    let row = detail.dict_record("ChoiceScenes", scene)?;
    if row.str("Title") != Some(title) { return None; }
    let expected = |index: usize| {
        let option = format!("choice_{family}_{index}");
        let destination = if family == "ro4_res3" { 4 - index } else { index };
        let end = format!("scene_{family}_{destination}");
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

pub(crate) fn established_choices(menus: crate::catalog::SceneMenus<'_>, detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    // These established menus recognize their native scene ID. The order is
    // intentional and holds even when reading a scene from an older snapshot.
    NATIVE_MENUS.into_iter().find_map(|menu| menu(detail, scene))
        .or_else(|| LOCAL_MENUS.into_iter().find_map(|menu| menu(menus, detail, scene)))
}

impl ChoiceRules {
    pub(crate) fn existing_condition(
        self, pkg: Option<&Package>, current: &Value, player: &Value, detail: &Record<'_>, row: &ChoiceRow,
    ) -> Option<bool> {
        let id = row.id.as_str();
        if self.grid.is_some() && row.ty == crate::choice::CHOICE_USE_STASHED_TICKET {
            return Some(crate::recruit::stashed_ticket_count(current) > 0);
        }
        crate::rogue_5_copper::relic_exchange::choice_available(detail, current, id)
            .or_else(|| crate::rogue_6_relic_exchange::choice_available(detail, current, id))
            .or_else(|| (id == "choice_ro5_double4b_4").then(|| {
                // A success condition is not an additional participation fee.
                current["module"]["copper"]["bag"].as_object().is_some_and(|bag| !bag.is_empty())
            }))
            .or_else(|| crate::rogue_5_copper::divine_choice_available(pkg, detail, current, player, id, &row.description))
            .or_else(|| crate::rogue_4_story::choice_condition(current, id))
            .or_else(|| crate::portal::sky_choice_condition(current, player, row))
            .or_else(|| crate::rogue_3_story::choice_condition(current, id))
            .or_else(|| crate::rogue_3_exchange::is_exchange(id).then(|| crate::rogue_3_exchange::allowed(current, detail, id)))
            .or_else(|| crate::rogue_3_exchange::choice_condition(detail, current, id))
            .or_else(|| crate::rogue_5_mechanics::choice_condition(current, player, id))
            .or_else(|| {
                if crate::rogue_6_story::handles(id) || matches!(
                    id, "choice_ro6_scout_1" | "choice_ro6_scout_3" | "choice_ro6_final1_8" | "choice_ro6_final1_10"
                ) {
                    return Some(crate::rogue_6_story::allowed(current, id));
                }
                match id {
                    "choice_ro6_normal3_2" => Some(crate::scrap::has_instance(current, "rogue_6_scrap_G_01")),
                    "choice_ro6_normal5_1" => Some(current["module"]["gridZone"]["stepRemain"].i64_or_zero() >= 3),
                    "choice_ro6_normal5_3" => Some(crate::has_relic(current, crate::rogue_6_relics::SOURCE_KEY)),
                    _ => None,
                }
            })
    }

    pub(crate) fn show_choice(
        self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
        id: &str, now: i64, select: bool,
    ) -> bool {
        (id != "choice_ro3_bat4_2" || current["module"]["chaos"]["level"].i64_or_zero() >= 3)
            && self.coin.is_none_or(|coin| coin.show(state, pkg, current, id, select))
            && (!select || self.grid.is_none_or(|grid| grid.show(state, detail, current, id, now)))
    }
}

pub(crate) fn text_fallback_condition(
    current: &Value, player: &Value, detail: &Record<'_>, id: &str,
) -> Option<bool> {
    crate::rogue_2_story::choice_available(current, player, id)
        .or_else(|| crate::rogue_2_events::choice_available(detail, current, id))
}

pub(super) struct RestMenu {
    pub pool: Vec<u8>,
    pub count: usize,
    pub fixed: &'static [u8],
}

impl SceneStyle {
    pub(crate) fn commissioned(
        self, state: &mut PlayerState, current: &Value, node: i64, detail: &Record<'_>, player: &Value, index: i64,
    ) -> Option<Value> {
        (self == Self::Commission && node == crate::rogue_2_commission::NODE)
            .then(|| {
                let roll = crate::random::keyed(state, current, "commission-offer", &index.to_string());
                crate::rogue_2_commission::offer(detail, player, roll)
            })
    }

    pub(super) fn rest_menu(self, node: i64, current: &Value, scenes: &mut Vec<String>) -> Option<RestMenu> {
        if node != crate::EV_REST {
            return None;
        }
        if current["game"]["theme"] == "rogue_3" {
            scenes.retain(|id| matches!(id.as_str(),
                "scene_ro3_rest1_enter" | "scene_ro3_rest2_enter" |
                "scene_ro3_rest3_enter" | "scene_ro3_rest4_enter"));
            return Some(RestMenu { pool: (1..=6).collect(), count: 3, fixed: &[] });
        }
        if self == Self::Grid {
            scenes.retain(|id| id == "scene_ro6_rest_enter");
            return Some(RestMenu { pool: (2..=6).collect(), count: 2, fixed: &[1] });
        }
        if self != Self::BadgeRest {
            return None;
        }
        let (options, count, recruit) = crate::rogue_4_upgrade::rest_options(current);
        let badge = crate::rogue_4_story::has_badge(current);
        scenes.retain(|id| match id.as_str() {
            "scene_ro4_rest1_enter" | "scene_ro4_rest2_enter" => !badge && !recruit,
            "scene_ro4_rest3_enter" => !badge && recruit,
            "scene_ro4_rest4_enter" | "scene_ro4_rest5_enter" => badge && !recruit,
            "scene_ro4_rest6_enter" => badge && recruit,
            _ => false,
        });
        Some(RestMenu { pool: options.into(), count, fixed: &[11, 12] })
    }

    pub(crate) fn reserved(self, key: &str) -> bool {
        match self {
            Self::BadgeRest => crate::rogue_4_story::reserved_scene(key),
            Self::Commission => key == "scene_ro2_teleport_enter" || crate::rogue_2_story::story_scene(key),
            _ => false,
        }
    }

    pub(crate) fn excludes_relic(self, detail: &Record<'_>, key: &str) -> bool {
        match self {
            Self::Rogue1 => !crate::rogue_1_endings::ordinary_relic(key),
            Self::Plain => key.starts_with("rogue_3_relic_curse_") || matches!(
                key.strip_prefix("rogue_3_relic_"), Some("legacy_30" | "fight_6" | "fight_7" | "fight_8" | "fight_9")
            ),
            Self::Commission => !crate::rogue_2_archive::ordinary_relic(detail, key),
            Self::BadgeRest => !crate::rogue_4_mechanics::ordinary_relic(key),
            Self::CoinRest => crate::rogue_5_mechanics::fixed_relic(key),
            _ => false,
        }
    }
}

pub(crate) fn rest_harvest_unlocked(pkg: &Package, current: &Value) -> bool {
    crate::rogue_5_copper::active_buffs(pkg, current).iter().any(|buff| {
        buff.key == "set_choice_dynamic_param"
            && buff.text("key").as_deref() == Some("ro5_rest_update_lv")
            && buff.num("value").is_some_and(|v| v > 0.0)
    })
}

pub(crate) use crate::rogue_1_endings::route_scene as is_route_scene;
