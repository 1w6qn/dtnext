use crate::rlv2::common::RunSection;
use super::*;
use crate::rlv2::{
    common, content, exploration, inventory, recruit, rogue_2_combat, rogue_3_chaos, rogue_4_mechanics,
    rogue_4_refresh, rogue_4_relics, rogue_5_copper, rogue_6_relics, RunState,
};

fn section(pkg: &Package, theme: &str, id: &str, item: &Record<'_>) -> Option<&'static str> {
    match pkg.enum_name("enum__Torappu_RoguelikeGameItemType", item.i64_or_zero("Type"))? {
        "RELIC" | "LEGACY" if content::find_relic(pkg, theme, id).is_some() => Some("relic"),
        "RECRUIT_TICKET" | "UPGRADE_TICKET" => Some("recruit"),
        "ACTIVE_TOOL" => Some("trap"),
        "EXPLORE_TOOL" => Some("exploreTool"),
        "KEY_POINT" | "COPPER_DRAW_NUM" | "DIVINATION_KIT" => Some("consumable"),
        _ => None,
    }
}

pub(super) fn catalog(pkg: &Package, theme: &str) -> Value {
    let mut result = json!({});
    if let Some(detail) = pkg.rogue_detail(theme) {
        for (id, item) in dtnext_data::record::key_values(detail.list("Items")) {
            if let Some(key) = section(pkg, theme, id, &item) {
                result[key][id] = json!(item.nonempty_str("Name").unwrap_or(id));
            }
        }
        if let Some(coins) = pkg.rogue_module(theme).and_then(|m| m.table("Copper")) {
            for (id, _) in dtnext_data::record::key_values(coins.list("CopperData")) {
                let name = detail.dict_record("Items", id).and_then(|item| item.nonempty_str("Name"));
                result["copper"][id] = json!(name.unwrap_or(id));
            }
        }
    }
    result
}

fn add_relic(pkg: &Package, current: &mut Value, theme: &str, id: &str, now: i64) -> RuleResult {
    let id = content::effective_relic_id(pkg, current, id);
    let full = if theme == "rogue_6" {
        use rogue_6_relics::{base_id, instances, EXHAUSTED_POOL_RELIC};
        let copies = instances(current)
            .filter(|(_, item)| item["id"].as_str().map(base_id) == Some(base_id(id)))
            .count();
        copies >= if id == EXHAUSTED_POOL_RELIC { 100 } else { 1 }
    } else {
        content::has_relic_family(pkg, current, id)
    };
    RuleError::reject_if(full, "本局已经持有该藏品或同系列藏品")?;
    inventory::add_inventory_relic(current, id, now);
    if theme == "rogue_6" {
        rogue_6_relics::triggers::init_layer(pkg, current, id);
    } else if matches!(theme, "rogue_4" | "rogue_5") {
        let initial = content::run_relic_buffs(pkg, current, theme, id)
            .into_iter()
            .flatten()
            .filter(|buff| match theme {
                "rogue_4" => buff.key.starts_with("layer_"),
                _ => {
                    matches!(buff.key.as_str(), "layer_after_battle_data" | "layer_select_choice")
                        && buff.label_value("src") == Some(id)
                }
            })
            .find_map(|buff| buff.num("init"));
        if let Some(layer) = initial {
            let items = current["inventory"]["relic"].as_object_mut().or_bad_request("缺少藏品库存")?;
            let item = items.values_mut().find(|item| item["id"] == id).or_bad_request("未写入藏品")?;
            item["layer"] = json!(layer as i64);
        }
    }
    Ok(())
}

fn release_relic(state: &mut PlayerState, slot: &str) -> RuleResult {
    // 槽位可能复用，不能让下一件藏品继承已经消耗的招募优惠。
    let path = &["rlv2", "run", "recruitEffects"];
    if let Some(mut effects) = crate::ext::ext_get(state, path) {
        RuleError::reject_if(
            effects["onceReserved"].object_values().any(|slots| slots.array_items().any(|s| s == slot)),
            "招募券正在使用该藏品，请先完成或放弃招募",
        )?;
        if let Some(spent) = effects["onceSpent"].as_array_mut() {
            spent.retain(|s| s != slot);
            crate::ext::ext_set(state, path, effects)?;
        }
    }
    Ok(())
}

fn add_ticket(state: &mut PlayerState, pkg: &Package, now: i64, current: &mut Value, id: &str) -> RuleResult {
    let player = &current["player"];
    RuleError::reject_if(
        player["state"] == "INIT"
            && !common::pending_slice(player)
                .iter()
                .any(|event| event.pointer("/content/initRecruit/tickets/0").is_some()),
        "请先在游戏中选择初始招募组合",
    )?;
    let slot = recruit::add_recruit_ticket_entry(current, id, now, recruit::TicketSource::Battle)?;
    if current["player"]["state"] == "WAIT_MOVE" {
        current["player"]["state"] = json!("PENDING");
    }
    RuleError::reject_if(
        !recruit::activate_recruit_ticket_in_current(state, pkg, now, &slot, current)?,
        "当前主题缺少该招募券的候选配置",
    )?;
    state.save_part(RunSection::Player, &current["player"])
}

pub(super) fn apply(state: &mut PlayerState, pkg: &Package, now: i64, action: &Value) -> RuleResult {
    let mut current = common::require_current(state)?;
    let theme = current["game"]["theme"].as_str().or_bad_request("缺少当前主题")?.to_owned();
    let detail = common::theme_detail(pkg, &theme)?;
    let id = action["id"].as_str().or_bad_request("请选择本局物品")?;
    let op = action["op"].str_or_empty();
    let key = action["section"].str_or_empty();
    let slot = action["slot"].str_or_empty();
    if key == "copper" && op == "replace" {
        let player = &current["player"];
        RuleError::reject_if(
            player["state"] != "WAIT_MOVE" || !common::pending_slice(player).is_empty(),
            "请先处理完本局事件再替换通宝",
        )?;
        let coin = pkg
            .rogue_module(&theme)
            .and_then(|m| m.table("Copper"))
            .and_then(|m| m.dict_record("CopperData", id))
            .or_bad_request("当前主题没有该通宝")?;
        let old = current["module"]["copper"]["bag"].get(slot).or_bad_request("请选择钱袋中的通宝")?;
        RuleError::reject_if(old["id"] == id, "该位置已经是这枚通宝")?;
        state.set_value(
            &["rlv2", "current", "module", "copper", "bag", slot],
            rogue_5_copper::coin_instance(pkg, &coin, id, now),
        )?;
        return Ok(());
    }
    let item = detail.dict_record("Items", id).or_bad_request("物品不属于当前主题")?;
    let held = &current["inventory"][key];
    let existing_stack = key == "consumable" && held[id].is_i64();
    RuleError::reject_if(
        !existing_stack && section(pkg, &theme, id, &item) != Some(key),
        "该物品不能放入所选库存",
    )?;
    if op != "add" {
        let found = match key {
            "trap" => held["id"] == id,
            "consumable" => existing_stack && slot == id,
            _ => held[slot]["id"] == id,
        };
        RuleError::reject_if(!found, "本局库存已变更，请刷新后重试")?;
    }
    let quantity = || {
        action["count"]
            .as_i64()
            .filter(|n| (1..=i64::from(i32::MAX)).contains(n))
            .or_bad_request("数量应为正整数且不超过 2147483647")
    };
    match (key, op) {
        ("relic", "add") => add_relic(pkg, &mut current, &theme, id, now)?,
        ("recruit", "add") => add_ticket(state, pkg, now, &mut current, id)?,
        ("recruit", "remove") => {
            RuleError::reject_if(!matches!(held[slot]["state"].as_i64(), Some(0 | 1)), "该招募券已处理")?;
            return RuleError::reject_if(!recruit::close_recruit_ticket(state, pkg, slot)?, "当前不能放弃该招募券");
        }
        ("trap", "add") => inventory::add_active_tool(&mut current, id, now),
        ("trap", "remove") => current["inventory"]["trap"] = Value::Null,
        ("exploreTool", "add") => inventory::add_explore_tool(&mut current, id, quantity()?, now),
        ("exploreTool", "set") => current["inventory"][key][slot]["count"] = json!(quantity()?),
        ("consumable", "add" | "set") => current["inventory"][key][id] = json!(quantity()?),
        ("relic" | "exploreTool" | "consumable", "remove") => {
            if key == "relic" {
                release_relic(state, slot)?;
            }
            current["inventory"][key].as_object_mut().or_bad_request("库存无效")?.remove(slot);
            state.remove_value_with_delta(&["rlv2", "current", "inventory", key, slot])?;
        }
        _ => return Err(RuleError::bad_request("不支持该库存操作")),
    }
    if key == "relic" {
        match theme.as_str() {
            "rogue_2" => {
                rogue_2_combat::update_battle_layers(pkg, &mut current, None);
            }
            "rogue_3" => {
                let before = exploration::vision_value(&current["module"]);
                rogue_3_chaos::sync_vision_cap(&mut current, pkg);
                if before != exploration::vision_value(&current["module"]) {
                    exploration::refresh_cursor_fog(state, pkg, &mut current)?;
                    state.save_part(RunSection::Map, &current["map"])?;
                }
                state.save_part(RunSection::Module, &current["module"])?;
            }
            "rogue_4" => {
                let player = current["player"].take();
                rogue_4_relics::project_layers(pkg, &detail, &mut current, &player);
                current["player"] = player;
                rogue_4_mechanics::refresh_fragment_weights(pkg, &mut current);
                rogue_4_mechanics::update_troop_weights(state, pkg, &mut current);
                rogue_4_refresh::refresh_projection(state, pkg, &mut current);
                state.save_present(&current, &[RunSection::Module, RunSection::Map])?;
            }
            "rogue_6" => rogue_6_relics::triggers::dynamic_layers(state, pkg, &mut current),
            _ => {}
        }
    }
    state.save_part(RunSection::Inventory, &current["inventory"])
}
