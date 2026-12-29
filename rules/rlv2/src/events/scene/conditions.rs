use super::*;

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
