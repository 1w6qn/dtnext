use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::SeededRng;
use super::random::{pool_index, pool_pick_indices, rng_below};
use super::{has_relic, development, portal, recruit, scrap};
use super::runtime::profile::choice::{self as selection, rewards, routes, SceneStyle};

pub(super) use super::event_kind::{
    BATTLE_SHOP as EV_BATTLE_SHOP, EXPEDITION as EV_EXPEDITION, PORTAL as EV_PORTAL,
    REST as EV_REST, SACRIFICE as EV_SACRIFICE, SHOP as EV_SHOP, STORY as EV_STORY,
    STORY_HIDDEN as EV_STORY_HIDDEN, WISH as EV_WISH,
};
use super::event_kind::VISIBLE_PATH as EV_EVACUATE;

#[derive(Clone)]
pub(super) struct ChoiceRow {
    // Native display hints (including ForceShowWhenOnlyLeave, SortId, and
    // IsHiddenChoice) are not server permission guards. The menu snapshot
    // remains authoritative, including hidden supports projected by a script.
    pub(super) id: String,
    pub(super) ty: i64,
    pub(super) next_scene: String,
    pub(super) func_icon: String,
    pub(super) item_id: String,
    pub(super) locked: String,
    pub(super) description: String,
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

pub(super) fn detail_choices(detail: &Record<'_>) -> RuleResult<Vec<ChoiceRow>> {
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
            ("8", super::choice::CHOICE_USE_STASHED_TICKET, "stashed_recruit") | ("9", 4, "sp_zone_ap"))
        && choice.next_scene.strip_prefix("scene_") == choice.id.strip_prefix("choice_")
        && choice.description.contains("进入岁兽残识")
}

fn garden_rest_band(pkg: &Package, current: &Value) -> bool {
    super::buffs::View::for_run(pkg, current).bands_at("scene", false).any(|buff| {
        buff.key == "set_choice_dynamic_param"
            && buff.label_value("key") == Some("ro5_rest_band")
            && buff.num("value") == Some(1.0)
    })
}

pub(super) fn garden_hp_copper_exchange(choice: &ChoiceRow) -> bool {
    let Some((family, step)) = choice.id.strip_prefix("choice_ro5_").and_then(|id| id.split_once('_')) else {
        return false;
    };
    matches!(family, "swpp" | "swpp1") && matches!(step, "1" | "6" | "13" | "16" | "19" | "122")
        && choice.ty == 6 && choice.func_icon == "sacrifice_copper"
        && choice.description.contains("</>目标生命值，交换<@ro5.get>1枚</>通宝")
}

// Narrow revalidation for old snapshots produced by the former text parser.
// These are still choices in the pending menu, not new choices or rerolls.
pub(super) fn authored_choice_condition(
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

pub(super) fn authored_idea_id<'a>(detail: &Record<'a>) -> Option<&'a str> {
    let id = detail.table("GameConst")?.nonempty_str("RefreshNodeItemId")?;
    (id == "rogue_4_fragment_I_1" && detail.dict_record("Items", id)?.str("Name") == Some("构想"))
        .then_some(id)
}

pub(super) fn authored_idea_cost(choice: &ChoiceRow) -> Option<i64> {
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

pub(super) fn garden_instrument_cost(choice: &ChoiceRow) -> Option<i64> {
    if choice.id != "choice_ro5_market_32" || choice.ty != 4
        || choice.item_id != "rogue_5_relic_final_7" || choice.next_scene != "scene_ro5_market_20"
    {
        return None;
    }
    choice.description.strip_prefix("消耗<@ro4.lose>")?
        .strip_suffix("</>目标生命值上限，获得<@ro5.get>追忆仪</>")?
        .parse::<i64>().ok().filter(|&cost| cost > 0)
}

pub(super) fn scene_choice_available(
    current: &Value,
    player: &Value,
    detail: &Record<'_>,
    choice: &ChoiceRow,
) -> bool {
    scene_choice_available_with_pkg(None, current, player, detail, choice)
}

pub(super) fn scene_choice_available_with_pkg(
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
                && (choice.ty != super::choice::CHOICE_USE_STASHED_TICKET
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

pub(super) fn available_hope(player: &Value) -> i64 {
    super::economy::available_hope(player)
}

pub(super) fn described_collapse_increase(description: &str) -> Option<i64> {
    // In the native copy this is an effect, not a balance requirement.
    let amount = description.split_once("提升<@ro3.lose>")?.1
        .split_once("</>坍缩值")?.0.parse().ok()?;
    (amount > 0).then_some(amount)
}

pub(super) fn garden_gold_cost(token: &str, gold: i64) -> Option<i64> {
    let divisor = match token {
        "十分之一" => 10,
        "五分之一" => 5,
        _ => return None,
    };
    Some((gold + divisor - 1) / divisor)
}

pub(super) fn choice_costs_affordable(current: &Value, player: &Value, description: &str) -> bool {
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

pub(super) fn scene_choice_available_id(
    current: &Value,
    player: &Value,
    detail: &Record<'_>,
    choice_id: &str,
) -> bool {
    find_choice(detail, choice_id)
        .is_some_and(|choice| scene_choice_available(current, player, detail, &choice))
}

pub(super) fn scene_choice_available_id_native(
    pkg: &Package, current: &Value, player: &Value, detail: &Record<'_>, choice: &str,
) -> bool {
    find_choice(detail, choice).is_some_and(|row| {
        scene_choice_available_with_pkg(Some(pkg), current, player, detail, &row)
    })
}

pub(super) fn find_choice(detail: &Record<'_>, id: &str) -> Option<ChoiceRow> {
    choice_row(id, detail.dict_record("Choices", id)?)
}

pub(super) fn theme_number(theme: &str) -> i64 {
    theme
        .strip_prefix("rogue_")
        .and_then(|rest| rest.parse::<i64>().ok())
        .unwrap_or(0)
}

pub(super) fn item_pool(detail: &Record<'_>, theme: &str, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let style = selection::for_theme(theme).scene;
    let prefix = format!("{theme}_");
    for (key, value) in dtnext_data::record::key_values(detail.list("Items")) {
        if !key.starts_with(&prefix) {
            continue;
        }
        let Some(ty) = super::content::item_type_name(&value) else { continue; };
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

pub(super) fn item_pool_kind(kind: &str) -> PoolKind {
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
            && (node_type == super::event_kind::ENTERTAINMENT)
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

pub(super) fn build_scene_content(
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
            "scene_ro3_normal3_enter" => node_type == super::event_kind::INCIDENT,
            "scene_ro3_pick1_enter" => {
                let zone = player["cursor"]["zone"].i64_or_zero().to_string();
                node_type == super::event_kind::INCIDENT && current["map"]["zones"][&zone]["id"].as_str()
                    .is_some_and(|id| super::map::registered_portal(detail, id))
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
    let mut rng = SeededRng::new(super::random::keyed(
        state, current, "scene", &format!("{node_type}|{event_index}"),
    ));
    let all_choices = detail_choices(detail)?;
    let menus = crate::rlv2::catalog::loaded(pkg)?.menus();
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
        let cap=crate::rlv2::catalog::loaded(pkg)?.table("sceneSelection")["customFamilyChoiceCap"].as_u64()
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
pub(super) fn ensure_exit(scene: &mut Value) {
    let choices = some_or!(scene["choices"].as_object_mut(), return);
    if !choices.values().any(|enabled| enabled == 1) {
        choices.insert("choice_leave".into(), json!(1));
        scene["choiceAdditional"]["choice_leave"] = json!({"rewards":[]});
    }
}

pub(super) fn relic_reward_count(description: &str) -> usize {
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
    let mut rng = SeededRng::new(super::random::keyed(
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

pub(in crate::rlv2) mod menu {
    use crate::rlv2::{self as engine, scene::ChoiceRow};
    use dtnext_rules_core::prelude::*;

    use crate::rlv2::runtime::profile::choice::{ChoiceRules, SceneStyle};

    type NativeMenu = fn(&Record<'_>, &str) -> Option<Vec<String>>;
    const NATIVE_MENUS: [NativeMenu; 7] = [
        engine::rogue_6_story::incident_battle_menu,
        incident_battle_menu,
        blackstream_reward_claim,
        garden_market_menu,
        authored_one_step_menus,
        crate::rlv2::runtime::profile::choice::routes::castle_music_menu,
        crate::rlv2::runtime::profile::choice::grid::authored_task_menu,
    ];
    type LocalMenu = fn(crate::rlv2::catalog::SceneMenus<'_>, &Record<'_>, &str) -> Option<Vec<String>>;
    const LOCAL_MENUS: [LocalMenu; 5] = [
        engine::rogue_4_story::scene_options,
        engine::rogue_2_story::scene_options,
        engine::rogue_2_events::scene_options,
        engine::rogue_3_exchange::scene_options,
        engine::rogue_3_story::scene_options,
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

    pub(in crate::rlv2) fn established_choices(menus: crate::rlv2::catalog::SceneMenus<'_>, detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
        // These established menus recognize their native scene ID. The order is
        // intentional and holds even when reading a scene from an older snapshot.
        NATIVE_MENUS.into_iter().find_map(|menu| menu(detail, scene))
            .or_else(|| LOCAL_MENUS.into_iter().find_map(|menu| menu(menus, detail, scene)))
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
                .or_else(|| engine::rogue_6_relic_exchange::choice_available(detail, current, id))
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
            (id != "choice_ro3_bat4_2" || current["module"]["chaos"]["level"].i64_or_zero() >= 3)
                && self.coin.is_none_or(|coin| coin.show(state, pkg, current, id, select))
                && (!select || self.grid.is_none_or(|grid| grid.show(state, detail, current, id, now)))
        }
    }

    pub(in crate::rlv2) fn text_fallback_condition(
        current: &Value, player: &Value, detail: &Record<'_>, id: &str,
    ) -> Option<bool> {
        engine::rogue_2_story::choice_available(current, player, id)
            .or_else(|| engine::rogue_2_events::choice_available(detail, current, id))
    }

    pub(super) struct RestMenu {
        pub pool: Vec<u8>,
        pub count: usize,
        pub fixed: &'static [u8],
    }

    impl SceneStyle {
        pub(in crate::rlv2) fn commissioned(
            self, state: &mut PlayerState, current: &Value, node: i64, detail: &Record<'_>, player: &Value, index: i64,
        ) -> Option<Value> {
            (self == Self::Commission && node == engine::rogue_2_commission::NODE)
                .then(|| {
                    let roll = engine::random::keyed(state, current, "commission-offer", &index.to_string());
                    engine::rogue_2_commission::offer(detail, player, roll)
                })
        }

        pub(super) fn rest_menu(self, node: i64, current: &Value, scenes: &mut Vec<String>) -> Option<RestMenu> {
            if node != engine::EV_REST {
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
            let (options, count, recruit) = engine::rogue_4_upgrade::rest_options(current);
            let badge = engine::rogue_4_story::has_badge(current);
            scenes.retain(|id| match id.as_str() {
                "scene_ro4_rest1_enter" | "scene_ro4_rest2_enter" => !badge && !recruit,
                "scene_ro4_rest3_enter" => !badge && recruit,
                "scene_ro4_rest4_enter" | "scene_ro4_rest5_enter" => badge && !recruit,
                "scene_ro4_rest6_enter" => badge && recruit,
                _ => false,
            });
            Some(RestMenu { pool: options.into(), count, fixed: &[11, 12] })
        }

        pub(in crate::rlv2) fn reserved(self, key: &str) -> bool {
            match self {
                Self::BadgeRest => engine::rogue_4_story::reserved_scene(key),
                Self::Commission => key == "scene_ro2_teleport_enter" || engine::rogue_2_story::story_scene(key),
                _ => false,
            }
        }

        pub(in crate::rlv2) fn excludes_relic(self, detail: &Record<'_>, key: &str) -> bool {
            match self {
                Self::Rogue1 => !engine::rogue_1_endings::ordinary_relic(key),
                Self::Plain => key.starts_with("rogue_3_relic_curse_") || matches!(
                    key.strip_prefix("rogue_3_relic_"), Some("legacy_30" | "fight_6" | "fight_7" | "fight_8" | "fight_9")
                ),
                Self::Commission => !engine::rogue_2_archive::ordinary_relic(detail, key),
                Self::BadgeRest => !engine::rogue_4_mechanics::ordinary_relic(key),
                Self::CoinRest => engine::rogue_5_mechanics::fixed_relic(key),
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
}

pub(in crate::rlv2) mod encounter {
    use crate::rlv2::*;
    use crate::rlv2::runtime::profile::choice as selection;
    use dtnext_rules_core::prelude::{RuleError, RuleOptionExt, RuleResult};

    /// Projection written to the client and persisted on the scene event. Resolving
    /// a choice must use this snapshot, not rebuild the scene or sample its pool.
    #[derive(Default)]
    pub(in crate::rlv2) struct SceneMenu {
        choices: Map<String, Value>,
        additional: Map<String, Value>,
    }

    impl SceneMenu {
        pub(in crate::rlv2) fn insert(&mut self, choice: impl Into<String>, enabled: bool, rewards: Vec<Value>) {
            let choice = choice.into();
            self.choices.insert(choice.clone(), json!(i64::from(enabled)));
            self.additional.insert(choice, json!({ "rewards": rewards }));
        }

        pub(in crate::rlv2) fn finish(self, scene_id: &str) -> Value {
            json!({
                "id": scene_id,
                "choices": self.choices,
                "choiceAdditional": self.additional,
                "independent": false,
            })
        }
    }

    pub(in crate::rlv2) struct ProjectedChoice {
        rewards: Vec<Value>,
    }

    impl ProjectedChoice {
        pub(in crate::rlv2) fn select(scene: &Value, id: &str, authored_condition: Option<bool>) -> RuleResult<Self> {
            let choices = scene["choices"].as_object().or_bad_request("当前场景没有可选选项")?;
            let selected = choices.get(id).and_then(Value::as_i64)
                .ok_or_else(|| RuleError::bad_request(format!("场景选项不存在：{id}")))?;
            RuleError::reject_if(!authored_condition.unwrap_or(selected != 0), "该场景选项当前不可选择")?;
            let rewards = scene.get("choiceAdditional")
                .and_then(|additional| additional.get(id))
                .and_then(|choice| choice.get("rewards"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(Self { rewards })
        }

        pub(in crate::rlv2) fn first_reward_id(&self) -> Option<&str> {
            self.rewards.first()?.get("id")?.as_str()
        }

        pub(in crate::rlv2) fn into_rewards(self) -> Vec<Value> {
            self.rewards
        }
    }


    pub(in crate::rlv2) fn scene_choices(
        menus: crate::rlv2::catalog::SceneMenus<'_>,
        detail: &Record<'_>,
        scene_id: &str,
        choices: &[ChoiceRow],
    ) -> RuleResult<Option<Vec<String>>> {
        let scene = detail
            .dict_record("ChoiceScenes", scene_id)
            .or_bad_request("当前包没有这个场景")?;
        // An explicit package link wins. NextSceneId is a destination and cannot
        // identify a choice's source. Never guess an outgoing edge by ID + 10.
        let native = scene.list("Choices").map(|list| {
            dtnext_data::record::strings(Some(list))
                .map(str::to_owned)
                .collect()
        });
        let menu = native
            .or_else(|| selection::menu::established_choices(menus, detail, scene_id))
            .or_else(|| menus.get(scene_id));
        if let Some(ids) = &menu {
            RuleError::reject_if(
                ids.iter()
                    .any(|id| !choices.iter().any(|row| row.id == *id)),
                "配置的场景选项与当前原包不匹配",
            )?;
        }
        Ok(menu)
    }
}
