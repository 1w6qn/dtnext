pub(crate) mod encounter;
pub(crate) mod menu;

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

fn garden_rest_omen_choice(choice: &ChoiceRow) -> bool {
    let Some((floor, step)) = choice.id.strip_prefix("choice_ro5_rest").and_then(|id| id.split_once('_')) else {
        return false;
    };
    matches!(floor, "1" | "2" | "3" | "4")
        && matches!((step, choice.ty, choice.func_icon.as_str()),
            ("8", crate::choice::CHOICE_USE_STASHED_TICKET, "stashed_recruit") | ("9", 4, "sp_zone_ap"))
        && choice.next_scene.strip_prefix("scene_") == choice.id.strip_prefix("choice_")
        && choice.description.contains("进入岁兽残识")
}

fn garden_rest_band(pkg: &Package, current: &Value) -> bool {
    crate::buffs::View::for_run(pkg, current).bands_at("scene", false).any(|buff| {
        buff.key == "set_choice_dynamic_param"
            && buff.label_value("key") == Some("ro5_rest_band")
            && buff.num("value") == Some(1.0)
    })
}

pub(crate) fn garden_hp_copper_exchange(choice: &ChoiceRow) -> bool {
    let Some((family, step)) = choice.id.strip_prefix("choice_ro5_").and_then(|id| id.split_once('_')) else {
        return false;
    };
    matches!(family, "swpp" | "swpp1") && matches!(step, "1" | "6" | "13" | "16" | "19" | "122")
        && choice.ty == 6 && choice.func_icon == "sacrifice_copper"
        && choice.description.contains("</>目标生命值，交换<@ro5.get>1枚</>通宝")
}

// Narrow revalidation for old snapshots produced by the former text parser.
// These are still choices in the pending menu, not new choices or rerolls.
pub(crate) fn authored_choice_condition(
    current: &Value, detail: &Record<'_>, choice: &ChoiceRow,
) -> Option<bool> {
    let theme = current["game"]["theme"].as_str()?;
    let owns_all = |ids: &[&str]| {
        ids.iter().all(|id| detail.dict_record("Items", id).is_some() && has_relic(current, id))
    };
    match (theme, choice.id.as_str(), choice.locked.as_str()) {
        ("rogue_1", "choice_blood2_1", "需要<@ro1.get>友谊之证</>") =>
            Some(owns_all(&["rogue_1_relic_m07"])),
        ("rogue_1", "choice_bottle3_1" | "choice_bottle4_2", "需要<@ro1.get>《坎德之花》</>") =>
            Some(owns_all(&["rogue_1_relic_m13"])),
        ("rogue_1", "choice_bottle4_1", "需要<@ro1.get>《坎德之花》</>和<@ro1.get>《麻木与庸俗》</>") =>
            Some(owns_all(&["rogue_1_relic_m13", "rogue_1_relic_m14"])),
        ("rogue_1", "choice_bottle4_3", "需要<@ro1.get>《麻木与庸俗》</>") =>
            Some(owns_all(&["rogue_1_relic_m14"])),
        ("rogue_2", "choice_ro2_blood2_1", "（需要<@ro2.get>达里奥的提灯</>）") =>
            Some(owns_all(&["rogue_2_relic_grace_76"])),
        ("rogue_2", "choice_ro2_san1_2", "（需要<@ro2.get>50</>灯火）")
            if choice.ty == 2 && choice.next_scene == "scene_ro2_san1_2" =>
            Some(current["module"]["san"]["sanity"].i64_or_zero() >= 50),
        ("rogue_2", "choice_ro2_liar1_1", "")
            if choice.ty == 4 && choice.next_scene == "scene_ro2_liar1_1"
                && choice.description.ends_with("以后会惹来什么<@ro2.lose>麻烦</>") => Some(true),
        ("rogue_6", "choice_ro6_normal4_26", "")
            if choice.ty == 4 && choice.item_id == "rogue_6_relic_artifact_4"
                && choice.description == "获得收藏品<@ro6.lose>犬植浆</>" =>
            Some(detail.dict_record("Items", &choice.item_id).is_some()),
        ("rogue_4", _, _) => authored_idea_cost(choice).map(|cost| {
            authored_idea_id(detail).is_some_and(|id| {
                current["module"]["fragment"]["fragments"].object_values().filter(|entry| {
                    entry["id"] == id && entry.field_bool("used") != Some(true)
                }).take(cost as usize).count() == cost as usize
            })
        }),
        ("rogue_5", "choice_ro5_market_32", "") => garden_instrument_cost(choice)
            .map(|cost| current["player"]["property"]["hp"]["max"].i64_or_zero() > cost),
        _ => None,
    }
}

pub(crate) fn authored_idea_id<'a>(detail: &Record<'a>) -> Option<&'a str> {
    let id = detail.table("GameConst")?.nonempty_str("RefreshNodeItemId")?;
    (id == "rogue_4_fragment_I_1" && detail.dict_record("Items", id)?.str("Name") == Some("构想"))
        .then_some(id)
}

pub(crate) fn authored_idea_cost(choice: &ChoiceRow) -> Option<i64> {
    let (item, target, lock) = match choice.id.as_str() {
        "choice_ro4_rec1_2" => ("rogue_4_recruit_ticket_all", None, ""),
        "choice_ro4_normal12_2" => ("rogue_4_relic_explore_7", None, ""),
        "choice_ro4_normal6_2" => ("rogue_4_disaster_8", Some("scene_ro4_normal6_1"), "（需要<@ro4.lose>1缕</>构想）"),
        "choice_ro4_normal8_2" => ("rogue_4_gold", Some("scene_ro4_normal8_2"), ""),
        _ => return None,
    };
    (choice.ty == 4 && choice.item_id == item && choice.locked == lock
        && target.is_none_or(|id| choice.next_scene == id)).then_some(())?;
    let cost: i64 = choice.description.strip_prefix("消耗<@ro4.lose>")?
        .split_once("缕</>构想，")?.0.parse().ok()?;
    (cost > 0 && (target.is_none() || cost == 1)).then_some(cost)
}

pub(crate) fn garden_instrument_cost(choice: &ChoiceRow) -> Option<i64> {
    if choice.id != "choice_ro5_market_32" || choice.ty != 4
        || choice.item_id != "rogue_5_relic_final_7" || choice.next_scene != "scene_ro5_market_20"
    {
        return None;
    }
    choice.description.strip_prefix("消耗<@ro4.lose>")?
        .strip_suffix("</>目标生命值上限，获得<@ro5.get>追忆仪</>")?
        .parse::<i64>().ok().filter(|&cost| cost > 0)
}

pub(crate) fn scene_choice_available(
    current: &Value,
    player: &Value,
    detail: &Record<'_>,
    choice: &ChoiceRow,
) -> bool {
    scene_choice_available_with_pkg(None, current, player, detail, choice)
}

pub(crate) fn scene_choice_available_with_pkg(
    pkg: Option<&Package>, current: &Value, player: &Value, detail: &Record<'_>, choice: &ChoiceRow,
) -> bool {
    let theme = current["game"]["theme"].as_str().unwrap_or_default();
    if let Some(allowed) = authored_choice_condition(current, detail, choice) {
        return allowed;
    }
    if theme == "rogue_5" {
        if let Some(fee) = routes::garden_pacify_fee(choice) {
            return pkg.is_some_and(|pkg| routes::can_pacify_garden(pkg, current, player, fee));
        }
        if garden_hp_copper_exchange(choice) {
            // The base/花团锦簇 fees are authored, but without native exchange
            // candidates and a continuation this is not a payable transaction.
            return false;
        }
        if garden_rest_omen_choice(choice) {
            return pkg.is_some_and(|pkg| garden_rest_band(pkg, current))
                && (choice.ty != crate::choice::CHOICE_USE_STASHED_TICKET
                    || recruit::stashed_ticket_count(current) > 0);
        }
    }
    let rules = selection::for_theme(theme);
    if let Some(allowed) = pkg.and_then(|pkg| portal::grid_quest_choice_available(pkg, current, player, &choice.id)) {
        return allowed;
    }
    if let Some(allowed) = pkg.and_then(|pkg| routes::vision_choice_allows(pkg, theme, current, &choice.id)) {
        return allowed
            && rules.existing_condition(pkg, current, player, detail, choice).unwrap_or(true)
            && choice_costs_affordable(current, player, &choice.description);
    }
    if let Some(available) = rules.existing_condition(pkg, current, player, detail, choice) {
        return available;
    }
    let condition = if !choice.locked.is_empty() {
        choice.locked.as_str()
    } else {
        choice.description.as_str()
    };
    if let Some((_, threshold)) = condition.split_once("抗干扰指数大于") {
        let required = threshold
            .split_once("lose>")
            .and_then(|(_, rest)| rest.split_once("</>").map(|(value, _)| value))
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(i64::MAX);
        let vision = current["module"]["vision"]["value"].i64_or_zero();
        return vision > required && choice_costs_affordable(current, player, &choice.description);
    }
    if condition.contains("持有")
        && (condition.contains("get>笼控器</>") || condition.contains("lose>笼控器</>"))
    {
        return scrap::has_instance(current, "rogue_6_scrap_G_12");
    }
    if condition.contains("持有") || (condition.contains("至少") && !condition.contains("至少保留"))
    {
        let (_, rest) = some_or!(condition.split_once("get>"), return false);
        let (name, _) = some_or!(rest.split_once("</>"), return false);
        let Some((id, _)) = dtnext_data::record::key_values(detail.list("Items"))
            .find(|(_, item)| item.str("Name") == Some(name))
        else {
            return false;
        };
        return current["inventory"].pointer(&format!("/consumable/{id}"))
            .and_then(Value::as_i64).unwrap_or(0) > 0
            || has_relic(current, id) || scrap::has_instance(current, id);
    }
    if choice.locked.starts_with("（需要<@ro4.lose>") && choice.locked.ends_with("源石锭）") {
        return choice_costs_affordable(current, player, &choice.locked)
            && choice_costs_affordable(current, player, &choice.description);
    }
    if !choice.locked.is_empty() {
        return false;
    }
    if let Some(available) = menu::text_fallback_condition(current, player, detail, &choice.id) {
        return available;
    }
    choice_costs_affordable(current, player, &choice.description)
}

pub(crate) fn available_hope(player: &Value) -> i64 {
    crate::economy::available_hope(player)
}

pub(crate) fn described_collapse_increase(description: &str) -> Option<i64> {
    // In the native copy this is an effect, not a balance requirement.
    let amount = description.split_once("提升<@ro3.lose>")?.1
        .split_once("</>坍缩值")?.0.parse().ok()?;
    (amount > 0).then_some(amount)
}

pub(crate) fn garden_gold_cost(token: &str, gold: i64) -> Option<i64> {
    let divisor = match token {
        "十分之一" => 10,
        "五分之一" => 5,
        _ => return None,
    };
    Some((gold + divisor - 1) / divisor)
}

pub(crate) fn choice_costs_affordable(current: &Value, player: &Value, description: &str) -> bool {
    let mut offset = 0;
    while let Some(relative) = description[offset..].find("lose>") {
        let start = offset + relative + "lose>".len();
        let relative_end = some_or!(description[start..].find("</>"), return false);
        let end = start + relative_end;
        let token = description[start..end].trim();
        let context_end = description[end + 3..]
            .find("<@")
            .map(|relative| end + 3 + relative)
            .unwrap_or(description.len());
        let tail = &description[end + 3..context_end];
        let context = tail.split(['，', '。', '；']).next().unwrap_or_default();
        let amount = token.parse::<i64>().ok();
        if description[..start].ends_with("抗干扰指数为<@ro3.lose>") {
            if amount.is_none() || amount != current["module"]["vision"]["value"].as_i64() {
                return false;
            }
            offset = context_end;
            continue;
        }
        if current["game"]["theme"] == "rogue_3" && context == "坍缩值"
            && description[..start].ends_with("提升<@ro3.lose>")
            && amount.is_some_and(|value| value > 0)
        {
            offset = context_end;
            continue;
        }
        if token.ends_with('%') || context.contains("概率") {
            offset = context_end;
            continue;
        }
        if description[..start].ends_with("零件箱容量<@ro6.lose>") {
            offset = context_end;
            continue;
        }
        let balance = if context.starts_with("票券") && current["game"]["theme"].as_str() == Some("rogue_5") {
            current["inventory"]["consumable"]["rogue_5_divinationkit"].i64_or_zero()
        } else if context.starts_with("烛火") && current["game"]["theme"].as_str() == Some("rogue_5") {
            player["cursor"]["zone"].as_i64()
                .and_then(|zone| current.pointer(&format!("/module/sky/zones/{zone}/ap")))
                .and_then(Value::as_i64).unwrap_or(0)
        } else if context.contains("源石锭") {
            player["property"]["gold"].i64_or_zero()
        } else if context.contains("目标生命上限") || context.contains("目标生命值上限") {
            player["property"]["hp"]["max"].i64_or_zero()
        } else if context.contains("目标生命") || context.contains("生命值") {
            player["property"]["hp"]["current"].i64_or_zero()
        } else if context.contains("希望") {
            available_hope(player)
        } else if context.contains("掷骰次数") {
            current["module"]["dice"]["count"].i64_or_zero()
        } else if context.contains("抗干扰指数") {
            current["module"]["vision"]["value"].i64_or_zero()
        } else if context.contains("灯火") {
            current["module"]["san"]["sanity"].i64_or_zero()
        } else if context.contains("护盾") {
            player["property"]["shield"].i64_or_zero()
        } else if context.contains("构想") || context.contains("思绪") {
            current["module"]["fragment"]["fragments"].as_object()
                .map(|fragments| {
                    fragments
                        .values()
                        .filter(|fragment| {
                            fragment.field_bool("used") != Some(true)
                        })
                        .count() as i64
                })
                .unwrap_or(0)
        } else if context.contains("加工品") {
            scrap::count_by_prefix(current, "rogue_6_scrap_M_")
        } else if context.contains("自然物") {
            scrap::count_by_prefix(current, "rogue_6_scrap_G_")
        } else {
            return false;
        };
        let cost = match token {
            "全部" | "所有" => balance,
            "一半" => (balance + 1) / 2,
            _ if current["game"]["theme"] == "rogue_5" && context == "源石锭" =>
                amount.or_else(|| garden_gold_cost(token, balance)).unwrap_or(i64::MAX),
            _ => amount
                .or_else(|| token.strip_suffix('件')?.parse().ok())
                .unwrap_or(i64::MAX),
        };
        if cost < 0 || balance < cost {
            return false;
        }
        if tail.contains("至少保留") && balance - cost < 1 {
            return false;
        }
        if current["game"]["theme"].as_str() == Some("rogue_1")
            && context.contains("目标生命") && balance <= cost
        {
            return false;
        }
        if (context.contains("目标生命上限") || context.contains("目标生命值上限")) && balance <= cost {
            return false;
        }
        offset = context_end;
    }
    true
}

pub(crate) fn scene_choice_available_id(
    current: &Value,
    player: &Value,
    detail: &Record<'_>,
    choice_id: &str,
) -> bool {
    find_choice(detail, choice_id)
        .is_some_and(|choice| scene_choice_available(current, player, detail, &choice))
}

pub(crate) fn scene_choice_available_id_native(
    pkg: &Package, current: &Value, player: &Value, detail: &Record<'_>, choice: &str,
) -> bool {
    find_choice(detail, choice).is_some_and(|row| {
        scene_choice_available_with_pkg(Some(pkg), current, player, detail, &row)
    })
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

pub(crate) fn item_pool(detail: &Record<'_>, theme: &str, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let style = selection::for_theme(theme).scene;
    let prefix = format!("{theme}_");
    for (key, value) in dtnext_data::record::key_values(detail.list("Items")) {
        if !key.starts_with(&prefix) {
            continue;
        }
        let Some(ty) = crate::content::item_type_name(&value) else { continue; };
        let matched = match kind {
            "relic" => {
                ty == "RELIC"
                    && matches!(value.enum_value("Rarity"), Some(2..=4))
                    && !key.contains("_boss_")
                    && !style.excludes_relic(detail, key)
                    && !(matches!(theme, "rogue_5" | "rogue_6")
                        && key
                            .strip_prefix(&prefix)
                            .is_some_and(|id| id.starts_with("relic_final_")))
            }
            "totem" => {
                ty == "TOTEM"
                    && !(theme == "rogue_3" && key.contains("_boss"))
            }
            "ticket" => ty == "RECRUIT_TICKET",
            "tool" => ty == "ACTIVE_TOOL",
            "vision" => ty == "VISION" && (theme != "rogue_3" || key == "rogue_3_vision_item"),
            "fragment" => ty == "FRAGMENT",
            _ => false,
        };
        if matched {
            out.push(key.to_string());
        }
    }
    out
}

pub(crate) fn item_pool_kind(kind: &str) -> PoolKind {
    match kind {
        "relic" => PoolKind::ItemRelic,
        "totem" => PoolKind::ItemTotem,
        "ticket" => PoolKind::ItemTicket,
        "tool" => PoolKind::ItemTool,
        "vision" => PoolKind::ItemVision,
        "fragment" => PoolKind::ItemFragment,
        _ => PoolKind::ItemRelic,
    }
}

fn scene_pool(detail: &Record<'_>, theme: &str, node_type: i64) -> Vec<String> {
    let style = selection::for_theme(theme).scene;
    if style == SceneStyle::Commission && node_type == EV_PORTAL {
        return vec!["scene_ro2_teleport_enter".into()];
    }
    let mut all = Vec::new();
    let mut themed = Vec::new();
    let short = format!("scene_ro{}_", theme_number(theme));
    let list = some_or!(detail.list("ChoiceScenes"), return all);
    for entry in list.records() {
        let key = some_or!(entry.str("Key"), continue);
        if !key.ends_with("_enter") {
            continue;
        }
        if theme == "rogue_6"
            && node_type != EV_EVACUATE
            && key.starts_with("scene_ro6_evacuate")
        {
            continue;
        }
        if style.reserved(key) {
            continue;
        }
        if theme == "rogue_1" {
            let matches_node = match node_type {
                EV_REST => key == "scene_rest_enter",
                64 => key.starts_with("scene_treasure"),
                128 => key.starts_with("scene_ent"),
                _ => !key.starts_with("scene_treasure") && !key.starts_with("scene_ent")
                    && key != "scene_rest_enter" && key != "scene_startbuff_enter"
                    && !menu::is_route_scene(key),
            };
            if matches_node {
                all.push(key.to_owned());
            }
            continue;
        }
        if matches!(theme, "rogue_3" | "rogue_4")
            && (node_type == crate::event_kind::ENTERTAINMENT)
                != key.strip_prefix(&short).is_some_and(|family| family.starts_with("ent"))
        {
            continue;
        }
        // 岁兽残识的专属节点由 portal::sky 按类型指定，普通不期而遇没有对应的烛火状态。
        if theme == "rogue_5"
            && node_type == 32
            && ["scene_ro5_lokk", "scene_ro5_heaven", "scene_ro5_market", "scene_ro5_trash"]
                .iter()
                .any(|family| key.starts_with(family))
        {
            continue;
        }
        all.push(key.to_string());
        if key.starts_with(&short) {
            themed.push(key.to_string());
        }
    }
    if theme == "rogue_1" {
        return all;
    }
    let base = if themed.is_empty() { all } else { themed };
    // 部分主题的 wish 对应 chest，expedition 对应 scout。原名优先。
    let families: &[&str] = match node_type {
        EV_REST => &["_rest"],
        EV_WISH => &["_wish", "_chest"],
        EV_SACRIFICE => &["_sacrifice"],
        EV_PORTAL => &["_portal"],
        262_144 if theme == "rogue_6" => &["_sala"],
        8_388_608 if theme == "rogue_6" => &["_final"],
        EV_EVACUATE if theme == "rogue_6" => &["_evacuate"],
        EV_EXPEDITION => &["_expedition", "_scout"],
        EV_STORY | EV_STORY_HIDDEN => &["_story"],
        _ => &[],
    };
    for &needle in families {
        let hit: Vec<_> = base.iter().filter(|scene| scene.contains(needle)).cloned().collect();
        if !hit.is_empty() {
            return hit;
        }
    }
    let special = [
        "_story",
        "_portal",
        "_sacrifice",
        "_sala",
        "_rest",
        "_chest",
        "_wish",
        "_task",
        "_scout",
        "_expedition",
        "_month",
        "_startbuff",
        "_fin",
    ];
    let generic: Vec<String> = base
        .iter()
        .filter(|scene| {
            (!special.iter().any(|needle| scene.contains(needle))
                || (theme == "rogue_6"
                    && node_type == 32
                    && matches!(
                        scene.as_str(),
                        "scene_ro6_task1_enter" | "scene_ro6_task2_enter"
                    )))
                && !(theme == "rogue_6"
                    && [
                        "_bomb1_",
                        "_chimera2_",
                        "_revive_",
                        "_end1_",
                        "_end2_",
                        "_end3_",
                        "_end4_",
                        "_end5_",
                        "_surprise_",
                    ]
                    .iter()
                    .any(|key| scene.contains(key)))
                && !(theme == "rogue_5"
                    && [
                        "_heaven3_",
                        "_bosslokk_",
                        "_camp1_",
                        "_camp2_",
                        "_end1_",
                        "_end2_",
                        "_end3_",
                        "_end4_",
                    ]
                    .iter()
                    .any(|key| scene.contains(key)))
        })
        .cloned()
        .collect();
    if generic.is_empty() { base } else { generic }
}

pub(crate) fn build_scene_content(
    pkg: &Package,
    state: &mut PlayerState,
    detail: &Record<'_>,
    theme: &str,
    node_type: i64,
    current: &Value,
    player: &Value,
    now: i64,
    event_index: i64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Value> {
    let rules = selection::for_theme(theme);
    if let Some(offer) = rules.scene.commissioned(state, current, node_type, detail, player, event_index) {
        return Ok(offer);
    }
    let mut scenes = scene_pool(detail, theme, node_type);
    let rest = rules.scene.rest_menu(node_type, current, &mut scenes);

    if theme == "rogue_3" {
        scenes.retain(|id| match id.as_str() {
            "scene_ro3_normal3_enter" => node_type == crate::event_kind::INCIDENT,
            "scene_ro3_pick1_enter" => {
                let zone = player["cursor"]["zone"].i64_or_zero().to_string();
                node_type == crate::event_kind::INCIDENT && current["map"]["zones"][&zone]["id"].as_str()
                    .is_some_and(|id| crate::map::registered_portal(detail, id))
            }
            _ => true,
        });
    }
    if theme == "rogue_6" && node_type == 32 {
        let zone = player["cursor"]["zone"].i64_or_zero();
        scenes.retain(|id| match id.as_str() {
            "scene_ro6_normal2_enter" => (1002..=1004).contains(&zone),
            "scene_ro6_normal5_enter" => zone == 1003,
            "scene_ro6_task1_enter" => (1003..=1004).contains(&zone),
            "scene_ro6_task2_enter" => (1001..=1003).contains(&zone),
            _ => true,
        });
    }
    if theme == "rogue_6" && node_type == EV_PORTAL {
        let zone = player["cursor"]["zone"].i64_or_zero();
        scenes.retain(|id| {
            id.strip_prefix("scene_ro6_portal")
                .and_then(|tail| tail.as_bytes().first().copied())
                .filter(u8::is_ascii_digit)
                .is_some_and(|n| portal::portal_family_available(usize::from(n - b'0'), zone))
        });
    }
    RuleError::reject_if(scenes.is_empty(), "该主题没有可用的场景事件")?;
    let mut rng = SeededRng::new(crate::random::keyed(
        state, current, "scene", &format!("{node_type}|{event_index}"),
    ));
    let all_choices = detail_choices(detail)?;
    let menus = crate::catalog::loaded(pkg)?.menus();
    // 保留种子已经抽中的可用事件。缺少入口菜单时仅在同类候选中无放回重抽。
    let (scene_id, exact) = loop {
        let index = pool_index(&mut rng, &scenes, pool_config, PoolKind::Scene)
            .or_bad_request("场景池没有已启用且有菜单的候选")?;
        let id = scenes.remove(index);
        let choices = encounter::scene_choices(menus, detail, &id, &all_choices)?;
        if choices.is_some() || rest.is_some() || pkg.allows_custom_rlv2_rules()
            || (theme == "rogue_5" && node_type == EV_REST && id.starts_with("scene_ro5_rest"))
        {
            break (id, choices);
        }
    };
    let stem = scene_id
        .strip_prefix("scene_")
        .unwrap_or(&scene_id)
        .strip_suffix("_enter")
        .unwrap_or("")
        .to_string();
    let family_prefix = format!("choice_{stem}_");
    let selected: Vec<&ChoiceRow> = if let Some(menu) = rest {
        let ids: Vec<_> = menu.pool.iter().map(|suffix| format!("{family_prefix}{suffix}")).collect();
        let mut selected: Vec<_> = pool_pick_indices(
            &mut rng, &ids, menu.count, pool_config, PoolKind::SceneChoice,
        )
        .into_iter()
        .filter_map(|i| all_choices.iter().find(|choice| choice.id == ids[i]))
        .collect();
        for suffix in menu.fixed {
            let id = format!("{family_prefix}{suffix}");
            if pool_config.and_then(|config| config.weight(PoolKind::SceneChoice, &id)) != Some(0) {
                selected.extend(all_choices.iter().find(|choice| choice.id == id));
            }
        }
        selected
    } else if theme == "rogue_5" && node_type == EV_REST && stem.starts_with("ro5_rest") {
        let ids: Vec<_> = [1, 3, 4, 5, 6, 7, 8, 9, 11].into_iter()
            .filter(|n| !matches!(n, 4 | 8) || recruit::stashed_ticket_count(current) > 0)
            .map(|suffix| format!("{family_prefix}{suffix}"))
            .filter(|id| all_choices.iter().any(|choice| choice.id == *id
                    && scene_choice_available_with_pkg(Some(pkg), current, player, detail, choice)))
            .collect();
        let mut selected: Vec<_> = pool_pick_indices(&mut rng, &ids, 3, pool_config, PoolKind::SceneChoice)
            .into_iter().filter_map(|i| all_choices.iter().find(|choice| choice.id == ids[i])).collect();
        let harvest = format!("{family_prefix}2");
        if pool_config.and_then(|config| config.weight(PoolKind::SceneChoice, &harvest)) != Some(0)
            && menu::rest_harvest_unlocked(pkg, current)
        {
            selected.extend(all_choices.iter().find(|choice| choice.id == harvest));
        }
        selected
    } else if let Some(mut ids) = exact {
        if scene_id == "scene_exchange_enter" {
            ids.retain(|id| id != "choice_exchange_6");
            let picks = pool_pick_indices(&mut rng, &ids, 3, pool_config, PoolKind::SceneChoice);
            ids = picks.into_iter().map(|i| ids[i].clone()).collect();
            ids.push("choice_exchange_6".into());
        }
        ids.iter()
            .filter_map(|id| all_choices.iter().find(|choice| choice.id == *id))
            .collect()
    } else {
        let cap=crate::catalog::loaded(pkg)?.table("sceneSelection")["customFamilyChoiceCap"].as_u64()
            .and_then(|n|usize::try_from(n).ok()).filter(|n|*n>0).or_internal("缺少有效的自定义场景选项上限")?;
        let family: Vec<_> = all_choices
            .iter()
            .filter(|choice| choice.id.starts_with(&family_prefix) && choice.ty != 1)
            // 梦中之会的 11–20 是第二轮交换，均通往醒来场景。
            .filter(|choice| scene_id != "scene_ro2_exchange_enter"
                || choice.next_scene != "scene_ro2_exchange_10")
            .filter(|choice| {
                pool_config.and_then(|config| config.weight(PoolKind::SceneChoice, &choice.id))
                    != Some(0)
            })
            .filter(|choice| scene_choice_available_with_pkg(Some(pkg), current, player, detail, choice))
            .collect();
        let count = if family.is_empty() {
            0
        } else {
            1 + rng_below(&mut rng, family.len().min(cap))
        };
        let choice_ids: Vec<String> = family.iter().map(|choice| choice.id.clone()).collect();
        let mut selected: Vec<_> = pool_pick_indices(
            &mut rng,
            &choice_ids,
            count,
            pool_config,
            PoolKind::SceneChoice,
        )
        .into_iter()
        .filter_map(|index| family.get(index).copied())
        .collect();
        if scene_id == "scene_ro2_exchange_enter" {
            selected.extend(all_choices.iter().find(|choice| choice.id == "choice_ro2_exchange_10"));
        }
        selected
    };
    let mut menu = encounter::SceneMenu::default();
    let unlocked = (theme == "rogue_6")
        .then(|| development::run_unlocked(state))
        .flatten();
    for choice in selected {
        if !rules.show_choice(state, pkg, detail, current, &choice.id, now, false) {
            continue;
        }
        if choice.id == "choice_ro6_rest_7"
            && native_growth::amount(pkg, "rogue_6", unlocked.as_ref(), Growth::StashAtRest, None) == 0
        {
            continue;
        }
        let enabled = scene_choice_available_with_pkg(Some(pkg), current, player, detail, choice)
            && !rewards::dual_recruit_choice(theme, choice);
        let rewards = if enabled {
            roll_choice_rewards(
                state,
                detail,
                theme,
                current,
                &stem,
                choice,
                event_index,
                pool_config,
            )
        } else {
            Vec::new()
        };
        menu.insert(choice.id.clone(), enabled, rewards);
    }
    if theme == "rogue_6"
        && node_type == EV_REST
        && native_growth::amount(pkg, "rogue_6", unlocked.as_ref(), Growth::StashAtRest, None) > 0
    {
        let has_ticket = recruit::stashed_ticket_count(current) > 0;
        menu.insert("choice_ro6_rest_7", has_ticket, Vec::new());
    }
    Ok(menu.finish(&scene_id))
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
