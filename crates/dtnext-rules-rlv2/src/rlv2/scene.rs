use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::SeededRng;
use super::random::{pool_index, pool_pick_indices, rng_below};
use super::{
    has_relic, rogue_6_relics, rogue_6_story, rogue_2_archive,
    rogue_2_commission, rogue_2_events, rogue_2_story, choice, development, encounter,
    rogue_5_copper, rogue_5_mechanics, rogue_1_endings, portal, recruit, rogue_3_exchange, rogue_3_story,
    rogue_4_mechanics, rogue_4_story, scrap, seed, training_effects,
};

pub(super) use super::event_kind::{
    BATTLE_SHOP as EV_BATTLE_SHOP, EXPEDITION as EV_EXPEDITION, PORTAL as EV_PORTAL,
    REST as EV_REST, SACRIFICE as EV_SACRIFICE, SHOP as EV_SHOP, STORY as EV_STORY,
    STORY_HIDDEN as EV_STORY_HIDDEN, WISH as EV_WISH,
};
use super::event_kind::VISIBLE_PATH as EV_EVACUATE;

#[derive(Clone)]
pub(super) struct ChoiceRow {
    pub(super) id: String,
    pub(super) ty: i64,
    pub(super) next_scene: String,
    pub(super) func_icon: String,
    pub(super) item_id: String,
    pub(super) locked: String,
    pub(super) description: String,
}

fn choice_row(id: &str, value: Record<'_>) -> ChoiceRow {
    let display = value.table("DisplayData");
    ChoiceRow {
        id: id.to_owned(),
        ty: value.i64_or_zero("Type"),
        next_scene: value.str("NextSceneId").unwrap_or_default().to_owned(),
        func_icon: display.and_then(|row| row.str("FuncIconId")).unwrap_or_default().to_owned(),
        item_id: display.and_then(|row| row.str("ItemId")).unwrap_or_default().to_owned(),
        locked: value.str("LockedCoverDesc").unwrap_or_default().to_owned(),
        description: value.str("Description").unwrap_or_default().to_owned(),
    }
}

pub(super) fn detail_choices(detail: &Record<'_>) -> Vec<ChoiceRow> {
    dtnext_data::record::key_values(detail.list("Choices"))
        .map(|(id, value)| choice_row(id, value))
        .collect()
}

pub(super) fn scene_choice_available(
    current: &Value,
    player: &Value,
    detail: &Record<'_>,
    choice: &ChoiceRow,
) -> bool {
    if current["game"]["theme"] == "rogue_6" && choice.ty == choice::CHOICE_USE_STASHED_TICKET {
        return recruit::stashed_ticket_count(current) > 0;
    }
    if let Some(enabled) = rogue_5_copper::relic_exchange::choice_available(detail, current, &choice.id) {
        return enabled;
    }
    if choice.id == "choice_ro5_double4b_4" {
        // 厉钱数量是投钱后的成功条件，不是参加检定的费用。
        return current["module"]["copper"]["bag"].as_object().is_some_and(|bag| !bag.is_empty());
    }
    if let Some(enabled) = rogue_5_copper::divine_choice_available(current, player, &choice.id, &choice.description) {
        return enabled;
    }
    if let Some(allowed) = rogue_4_story::choice_condition(current, &choice.id) {
        return allowed;
    }
    if let Some(available) = portal::sky_choice_condition(current, player, choice) {
        return available;
    }
    if let Some(available) = rogue_3_story::choice_condition(current, &choice.id) {
        return available;
    }
    if rogue_3_exchange::is_exchange(&choice.id) {
        return rogue_3_exchange::allowed(current, detail, &choice.id);
    }
    if let Some(available) = rogue_3_exchange::choice_condition(current, &choice.id) {
        return available;
    }
    if let Some(available) = rogue_5_mechanics::choice_condition(current, player, &choice.id) {
        return available;
    }
    if rogue_6_story::handles(&choice.id)
        || matches!(
            choice.id.as_str(),
            "choice_ro6_scout_1"
                | "choice_ro6_scout_3"
                | "choice_ro6_final1_8"
                | "choice_ro6_final1_10"
        )
    {
        return rogue_6_story::allowed(current, &choice.id);
    }
    match choice.id.as_str() {
        "choice_ro6_normal3_2" => return scrap::has_instance(current, "rogue_6_scrap_G_01"),
        "choice_ro6_normal5_1" => {
            return current["module"]["gridZone"]["stepRemain"].i64_or_zero()
                >= 3;
        }
        "choice_ro6_normal5_3" => {
            return has_relic(current, rogue_6_relics::SOURCE_KEY);
        }
        _ => {}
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
    if let Some(available) = rogue_2_story::choice_available(current, player, &choice.id) {
        return available;
    }
    if let Some(available) = rogue_2_events::choice_available(detail, current, &choice.id) {
        return available;
    }
    choice_costs_affordable(current, player, &choice.description)
}

pub(super) fn available_hope(player: &Value) -> i64 {
    let hope = &player["property"]["population"];
    hope["max"].i64_or_zero()
        .saturating_sub(hope["cost"].i64_or_zero())
        .max(0)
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

pub(super) fn find_choice(detail: &Record<'_>, id: &str) -> Option<ChoiceRow> {
    dtnext_data::record::key_values(detail.list("Choices"))
        .find(|(key, _)| *key == id)
        .map(|(_, value)| choice_row(id, value))
}

pub(super) fn theme_number(theme: &str) -> i64 {
    theme
        .strip_prefix("rogue_")
        .and_then(|rest| rest.parse::<i64>().ok())
        .unwrap_or(0)
}

pub(super) fn item_pool(detail: &Record<'_>, theme: &str, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let prefix = format!("{theme}_");
    for (key, value) in dtnext_data::record::key_values(detail.list("Items")) {
        if !key.starts_with(&prefix) {
            continue;
        }
        let ty = value.i64_or_zero("Type");
        let rarity = value.i64_or_zero("Rarity");
        let matched = match kind {
            "relic" => {
                ty == 9
                    && rarity >= 2
                    && !key.contains("_boss_")
                    && !(theme == "rogue_1" && rogue_1_endings::route_item(key))
                    && !(theme == "rogue_2" && rogue_2_story::quest_relic(key))
                    && !(theme == "rogue_3" && key.starts_with("rogue_3_relic_curse_"))
                    && !(theme == "rogue_5" && matches!(key, rogue_5_mechanics::WHISTLE | rogue_5_mechanics::TOWER | "rogue_5_relic_farmer_2"))
                    && !(matches!(theme, "rogue_4" | "rogue_5" | "rogue_6")
                        && key
                            .strip_prefix(&prefix)
                            .is_some_and(|id| id.starts_with("relic_final_")))
            }
            "totem" => {
                ty == 25
                    && !(theme == "rogue_3" && key.contains("_boss"))
            }
            "ticket" => ty == 7,
            "tool" => ty == 13,
            "vision" => ty == 28 && (theme != "rogue_3" || key == "rogue_3_vision_item"),
            "fragment" => ty == 33,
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
    if theme == "rogue_2" && node_type == EV_PORTAL {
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
        if theme == rogue_4_mechanics::THEME && rogue_4_story::reserved_scene(key) {
            continue;
        }
        if theme == "rogue_1" {
            let matches_node = match node_type {
                EV_REST => key == "scene_rest_enter",
                64 => key.starts_with("scene_treasure"),
                128 => key.starts_with("scene_ent"),
                _ => !key.starts_with("scene_treasure") && !key.starts_with("scene_ent")
                    && key != "scene_rest_enter" && key != "scene_startbuff_enter"
                    && !rogue_1_endings::route_scene(key),
            };
            if matches_node {
                all.push(key.to_owned());
            }
            continue;
        }
        if theme == "rogue_2" && rogue_2_story::story_scene(key) {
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
    if theme == "rogue_2" && node_type == rogue_2_commission::NODE {
        return Ok(rogue_2_commission::offer(detail, player, now, event_index));
    }
    let mut scenes = scene_pool(detail, theme, node_type);
    let rest = (theme == rogue_4_mechanics::THEME && node_type == EV_REST)
        .then(|| super::rogue_4_upgrade::rest_options(current));
    if let Some((_, _, recruit)) = rest {
        // rest3 的第 11 项是寻找帮手，rest4–6 的第 11 项才是胸牌交易。
        let badge = rogue_4_story::has_badge(current);
        scenes.retain(|id| match id.as_str() {
            "scene_ro4_rest1_enter" | "scene_ro4_rest2_enter" => !badge && !recruit,
            "scene_ro4_rest3_enter" => !badge && recruit,
            "scene_ro4_rest4_enter" | "scene_ro4_rest5_enter" => badge && !recruit,
            "scene_ro4_rest6_enter" => badge && recruit,
            _ => false,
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
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("scene|{node_type}|{event_index}"),
    ));
    let index = pool_index(&mut rng, &scenes, pool_config, PoolKind::Scene)
        .or_bad_request("场景池没有启用的候选")?;
    let scene_id = scenes[index].clone();
    let stem = scene_id
        .strip_prefix("scene_")
        .unwrap_or(&scene_id)
        .strip_suffix("_enter")
        .unwrap_or("")
        .to_string();
    let family_prefix = format!("choice_{stem}_");
    let all_choices = detail_choices(detail);
    let exact = encounter::scene_choices(detail, &scene_id, &all_choices)?;
    let selected: Vec<&ChoiceRow> = if let Some((options, count, _)) = rest {
        let ids = options.map(|suffix| format!("{family_prefix}{suffix}"));
        let mut selected: Vec<_> = pool_pick_indices(
            &mut rng, &ids, count, pool_config, PoolKind::SceneChoice,
        )
        .into_iter()
        .filter_map(|i| all_choices.iter().find(|choice| choice.id == ids[i]))
        .collect();
        for suffix in [11, 12] {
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
            .filter(|id| training_effects::choice_available(state, id)
                && all_choices.iter().any(|choice| choice.id == *id
                    && scene_choice_available(current, player, detail, choice)))
            .collect();
        let mut selected: Vec<_> = pool_pick_indices(&mut rng, &ids, 3, pool_config, PoolKind::SceneChoice)
            .into_iter().filter_map(|i| all_choices.iter().find(|choice| choice.id == ids[i])).collect();
        let harvest = format!("{family_prefix}2");
        if pool_config.and_then(|config| config.weight(PoolKind::SceneChoice, &harvest)) != Some(0)
            && super::rogue_5_copper::active_buffs(pkg, current).iter().any(|buff| {
                buff.key == "set_choice_dynamic_param"
                    && buff.text("key").as_deref() == Some("ro5_rest_update_lv")
                    && buff.num("value").is_some_and(|v| v > 0.0)
            })
        {
            selected.extend(all_choices.iter().find(|choice| choice.id == harvest));
        }
        selected
    } else if exact.is_none() {
        RuleError::reject_if(!pkg.allows_custom_rlv2_rules(),
            "原包和项目配置都没有这幕的选项归属，不会从名称猜测菜单")?;
        let cap=crate::rlv2::catalog::table("sceneSelection")["customFamilyChoiceCap"].as_u64()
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
            .filter(|choice| scene_choice_available(current, player, detail, choice))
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
    } else {
        exact.as_deref().unwrap_or_default()
            .iter()
            .filter_map(|id| all_choices.iter().find(|choice| choice.id == *id))
            .collect()
    };
    let mut choices = Map::new();
    let mut additional = Map::new();
    let unlocked = (theme == "rogue_6")
        .then(|| development::run_unlocked(state))
        .flatten();
    let scrap_exchange_unlocked = if theme == "rogue_6" && node_type == EV_SACRIFICE {
        native_growth::amount(pkg, "rogue_6", unlocked.as_ref(), Growth::ScrapExchange, None) > 0
            && current["module"]["scrap"]["inventory"].as_object()
                .is_some_and(|items| !items.is_empty())
    } else {
        false
    };
    for choice in selected {
        if theme == "rogue_5"
            && (!training_effects::choice_available(state, &choice.id)
                || !rogue_5_mechanics::show_choice(state, pkg, current, &choice.id))
        {
            continue;
        }
        if choice.id == "choice_ro6_rest_7"
            && native_growth::amount(pkg, "rogue_6", unlocked.as_ref(), Growth::StashAtRest, None) == 0
        {
            continue;
        }
        if choice.func_icon == "sacrifice_scrap" && !scrap_exchange_unlocked {
            continue;
        }
        let value = i64::from(scene_choice_available(current, player, detail, choice));
        choices.insert(choice.id.clone(), json!(value));
        let rewards = if value == 0 {
            Vec::new()
        } else {
            roll_choice_rewards(
                state, pkg,
                detail,
                theme,
                current,
                &stem,
                choice,
                now,
                event_index,
                pool_config,
            )
        };
        additional.insert(choice.id.clone(), json!({ "rewards": rewards }));
    }
    if theme == "rogue_6"
        && node_type == EV_REST
        && native_growth::amount(pkg, "rogue_6", unlocked.as_ref(), Growth::StashAtRest, None) > 0
    {
        let has_ticket = recruit::stashed_ticket_count(current) > 0;
        choices.insert("choice_ro6_rest_7".into(), json!(i64::from(has_ticket)));
        additional.insert("choice_ro6_rest_7".into(), json!({"rewards":[]}));
    }
    Ok(json!({
        "id": scene_id,
        "choices": choices,
        "choiceAdditional": additional,
        "independent": false,
    }))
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
    pkg: &Package,
    detail: &Record<'_>,
    theme: &str,
    current: &Value,
    stem: &str,
    choice: &ChoiceRow,
    now: i64,
    event_index: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Vec<Value> {
    if stem.contains("task") || (theme == "rogue_2" && !choice.item_id.is_empty()) {
        return Vec::new();
    }
    if let Some(id) = rogue_2_events::encounter_relic(&choice.id, now, &event_index.to_string()) {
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
    let mut pool_kind = item_pool_kind(kind);
    let mut pool = if theme == "rogue_6" && kind == "relic" {
        // Don't preview a reward for an unreported pool. Direct selection
        // checks the same source before it can consume anything.
        return Vec::new();
    } else if theme == "rogue_2" {
        rogue_2_archive::pool(state, pkg, detail, current, kind)
    } else if theme == "rogue_5" && kind == "relic" {
        rogue_5_mechanics::relic_pool(state, detail, current, false)
    } else {
        item_pool(detail, theme, kind)
    };
    if pool.is_empty() && kind == "totem" {
        pool = if theme == "rogue_5" {
            rogue_5_mechanics::relic_pool(state, detail, current, false)
        } else {
            item_pool(detail, theme, "relic")
        };
        pool_kind = PoolKind::ItemRelic;
    }
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("reward|{event_index}|{}", choice.id),
    ));
    let count = if kind == "relic" {
        relic_reward_count(&choice.description)
    } else {
        1
    };
    let picked = pool_pick_indices(&mut rng, &pool, count, pool_config, pool_kind);
    picked.into_iter()
        .map(|index| {
            json!({
        "id":pool[index],"type":"ITEM","count":1
            })
        })
        .collect()
}
