use crate::rlv2::common::RunSection;
use dtnext_data::record::key_values;
use dtnext_rules_core::prelude::*;
use super::super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::rlv2) mod triggers;
pub(in crate::rlv2) mod surprise {
    //! 小八界的地图外奇遇。内容包提供选项与结果幕，未提供概率表。
    use super::*;

    pub(in crate::rlv2) fn roll(pkg: &Package, now: i64, zone: i64, origin: &str, instance: &str) -> bool {
        if !pkg.allows_custom_rlv2_rules() { return false; }
        let Some(one_in) = pkg.rule_input::<crate::rlv2::catalog::Catalog>().and_then(|catalog| catalog.table("rogue_6.surprise")["oneIn"].as_u64())
            .and_then(|n| usize::try_from(n).ok()).filter(|&n| n > 0) else { return false; };
        (1000..=1003).contains(&zone)
            && rng_below(
                &mut SeededRng::new(seed(
                    now,
                    THEME,
                    &format!("quiet-room|{zone}|{origin}|{instance}"),
                )),
                one_in,
            ) == 0
    }

    pub(in crate::rlv2) fn enter(
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        mut current: Value,
        instance: &str,
        now: i64,
    ) -> RuleResult<Vec<Value>> {
        let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
        let seq = next_event_index(state)?;
        let mut player = current["player"].take();
        let mut event = crate::rlv2::choice::chain_scene_event(crate::rlv2::catalog::loaded(pkg)?.menus(),
            &detail,
            &current,
            &player,
            "scene_ro6_surprise_enter",
            seq,
        )?;
        if has_relic(&current, SOURCE_KEY) {
            let scene = &mut event["content"]["scene"];
            scene["choices"] = json!({"choice_ro6_surprise_12":1});
            scene["choiceAdditional"] = json!({"choice_ro6_surprise_12":{"rewards":[]}});
        }
        let pushes = scrap::movement_effects(
            state,
            pkg,
            &mut current,
            &mut player,
            now,
            32,
            1,
            0,
            Some(instance),
        )?;
        player["state"] = json!("PENDING");
        player["pending"] = json!([event]);
        set_event_seq(state, seq + 1)?;
        scrap::removal_delta(state, &current)?;
        state.save_part(RunSection::Module, current["module"].take())?;
        state.save_part(RunSection::Inventory, current["inventory"].take())?;
        state.save_part(RunSection::Player, player)?;
        crate::rlv2::endbook::note_current_scene(state, pkg, now)?;
        Ok(pushes)
    }

    pub(in crate::rlv2) fn next_scene<'a>(pkg: &'a Package, choice: &str, now: i64, event: &str) -> RuleResult<Option<&'a str>> {
        let Some(branches) = crate::rlv2::catalog::loaded(pkg)?.table("rogue_6.surprise")["branches"].get(choice) else { return Ok(None); };
        if !pkg.allows_custom_rlv2_rules() {
            return Err(RuleError::bad_request("同版原包未提供该小八界选项的分支概率；保留当前事件"));
        }
        let scenes = branches.as_array().filter(|choices| !choices.is_empty())
            .or_internal("小八界自定义分支不能为空")?;
        let mut rng = SeededRng::new(seed(now, THEME, &format!("quiet-room|{event}|{choice}")));
        Ok(Some(scenes[rng_below(&mut rng, scenes.len())].as_str().or_internal("小八界分支必须是场景 ID")?))
    }

    pub(in crate::rlv2) fn rare_vehicle(
        pkg: &Package,
        detail: &Record<'_>,
        now: i64,
        event: &str,
    ) -> Option<String> {
        let mut pool = scrap::candidates(pkg, |kind| kind == scrap::Kind::Move);
        pool.retain(|id| rarity(detail, id) >= 3);
        pool.sort_unstable();
        let mut rng = SeededRng::new(seed(now, THEME, &format!("quiet-room|vehicle|{event}")));
        let index = rng_below(&mut rng, pool.len());
        pool.get(index).cloned()
    }
}

const THEME: &str = "rogue_6";
pub(in crate::rlv2) const EXHAUSTED_POOL_RELIC: &str = "rogue_6_relic_legacy_1";
pub(in crate::rlv2) const HUNT_MARK: &str = "rogue_6_relic_cargo_12";
pub(in crate::rlv2) const SOURCE_KEY: &str = "rogue_6_relic_cargo_13";
pub(in crate::rlv2) const HUNT_MARK_EVENT: &[&str] = &["rlv2", "run", "huntMarkBattle"];
pub(in crate::rlv2) const UNLOCKS: &[&str] = &["rlv2", "run", "relicUnlocks"];

pub(in crate::rlv2) fn base_id(id: &str) -> &str {
    if id.starts_with("rogue_6_relic_legacy_") {
        if let Some((base, suffix)) = id.rsplit_once('_') {
            if matches!(suffix, "a" | "b" | "c") {
                return base;
            }
        }
    }
    id
}

pub(in crate::rlv2) fn instances(current: &Value) -> impl Iterator<Item = (&str, &Value)> {
    current["inventory"]["relic"].object_entries()
        .map(|(slot, item)| (slot.as_str(), item))
}

pub(in crate::rlv2) fn buffs(pkg: &Package, current: &Value, key: &str) -> Vec<RelicBuff> {
    super::super::content::phase_sources(pkg,current,THEME,&[key]).into_iter()
        .map(|binding|(*binding.definition).clone()).collect()
}

fn archive<'a>(detail: &Record<'a>) -> Option<Record<'a>> {
    detail.table("ArchiveComp")?.table("Relic")
}

pub(in crate::rlv2) fn random_pool(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
) -> Vec<String> {
    let unlocked = crate::ext::ext_get(state, UNLOCKS);
    let owned: BTreeSet<_> = instances(current)
        .filter_map(|(_, row)| row["id"].as_str().map(base_id))
        .collect();
    let unlocked: Option<BTreeSet<_>> = unlocked
        .as_ref()
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(Value::as_str).collect());
    let catalog = some_or!(archive(detail).and_then(|row| row.list("Relic")), return Vec::new());
    let mut pool: Vec<_> = (0..catalog.len())
        .filter_map(|i| catalog.table(i)?.str("Key"))
        .filter(|id| {
            !owned.contains(base_id(id))
                && *id != EXHAUSTED_POOL_RELIC
                && !id.starts_with("rogue_6_relic_final_")
                && !id.starts_with("rogue_6_start_")
                && !matches!(
                    *id,
                    "rogue_6_relic_cargo_10"
                        | "rogue_6_relic_cargo_11"
                        | HUNT_MARK
                        | SOURCE_KEY
                        | "rogue_6_relic_cargo_14"
                        | "rogue_6_relic_cargo_20"
                        | "rogue_6_relic_cargo_22"
                        | "rogue_6_relic_artifact_2"
                        | "rogue_6_relic_artifact_4"
                        | "rogue_6_relic_fight_30"
                        | "rogue_6_relic_fight_11"
                        | "rogue_6_relic_fight_18"
                        | "rogue_6_relic_fight_19"
                        | "rogue_6_relic_legacy_141"
                )
                && unlocked.as_ref().is_none_or(|set| set.contains(id))
        })
        .filter(|id| {
            detail.dict_record("Items", id).is_some_and(|item| item.i64("Type") == Some(9))
        })
        .map(str::to_owned)
        .collect();
    pool.sort_unstable();
    pool.dedup();
    pool
}

pub(in crate::rlv2) fn exhausted_pool_relic(detail: &Record<'_>, current: &Value) -> Option<String> {
    let catalog = archive(detail)?.list("Relic")?;
    // 区分收藏品被抽完与归档、道具或效果表缺行。
    let items: BTreeMap<_, _> = key_values(Some(detail.list("Items")?)).collect();
    let definitions: BTreeMap<_, _> = key_values(Some(detail.list("Relics")?)).collect();
    if items.get(EXHAUSTED_POOL_RELIC)?.i64("Type") != Some(9) {
        return None;
    }
    let mut ids = BTreeSet::new();
    let mut drawables = false;
    for index in 0..catalog.len() {
        let id = catalog.table(index)?.nonempty_str("Key")?;
        let item = items.get(id)?;
        let effect = definitions.get(id)?;
        let kind = item.i64("Type")?;
        if !ids.insert(id)
            || item.str("Id") != Some(id)
            || effect.str("Id") != Some(id)
            || effect.list("Buffs").is_none_or(|buffs| buffs.is_empty())
        {
            return None;
        }
        drawables |= id != EXHAUSTED_POOL_RELIC && kind == 9;
    }
    if !drawables || !ids.contains(EXHAUSTED_POOL_RELIC) {
        return None;
    }
    (instances(current)
        .filter(|(_, item)| item["id"].as_str() == Some(EXHAUSTED_POOL_RELIC))
        .count()
        < 100)
        .then(|| EXHAUSTED_POOL_RELIC.to_owned())
}

pub(in crate::rlv2) fn add_char_buff(operator: &mut Value, id: &str) -> bool {
    let mut buffs = operator["charBuff"].as_array().cloned().unwrap_or_default();
    if !buffs.iter().any(|buff| buff.as_str() == Some(id)) {
        buffs.push(json!(id));
        operator["charBuff"] = json!(buffs);
        return true;
    }
    false
}

pub(in crate::rlv2) fn gain(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let id = super::super::rogue_6_difficulty::relic_variant(pkg, current, base_id(id)).unwrap_or(id);
    let copies = instances(current)
        .filter(|(_, row)| row["id"].as_str().map(base_id) == Some(base_id(id)))
        .count();
    if id.is_empty() || copies >= if id == EXHAUSTED_POOL_RELIC { 100 } else { 1 } {
        return Ok(Vec::new());
    }
    use super::super::content::Acquisition;
    let program=super::super::content::acquisition(pkg,current,THEME,id)
        .ok_or_else(||RuleError::internal(format!("黑流树海收藏品缺少定义：{id}")))?;
    let slot=next_slot_index(current["inventory"]["relic"].object_entries().map(|(key,_)|key), "r_",0);
    gain_exploration_relic(state,pkg,current,THEME,id,now)?;
    if let Some(kind)=roguelike_item_type(pkg,detail,id) {
        super::super::settle::record_step_gain(state,player,id,&kind,1)?;
    }
    let occurrence=super::super::economy::acquisition_key(state,&slot,id)?;
    triggers::init_layer(pkg, current, id);
    super::super::rogue_6_relic_archive::mark_attained(state, pkg, current, id, now)?;
    let mut pushes = Vec::new();
    for (ordinal,effect) in &program.acquisition {
        let Some(_execution)=pkg.reward_flow.effect(&slot,id,*ordinal) else { continue; };
        match effect {
            Acquisition::Grant { id:item, count } => {
                if item.starts_with("pool_") || item=="drop_extra_pool" {
                    // The collectible was acquired; an unresolved automatic draw is not a player-owned item.
                    reward_pools::defer(state,"acquire",&occurrence,&ordinal.to_string(),item,Some(*count))?;
                } else {
                    let salt=format!("relic|{id}|{copies}|{ordinal}");
                    pushes.extend(grant_effect(state,pkg,detail,current,player,item,*count,now,&salt)?);
                }
            }
            Acquisition::Loss { id:item, count } if roguelike_item_type(pkg,detail,item).as_deref()==Some("FEATURE") => {
                let held = current["inventory"]["consumable"][item].i64_or_zero().max(0);
                let debit = held.min(*count);
                if debit>0 { consumable_add(current,item,-debit); }
                let extra = (*count-debit) as usize;
                if extra>0 {
                    let slots:Vec<_>=instances(current).filter(|(_,row)|row["id"].as_str()==Some(item.as_str()))
                        .take(extra).map(|(slot,_)|slot.to_owned()).collect();
                    if let Some(inventory)=current["inventory"]["relic"].as_object_mut() {
                        for key in slots { inventory.remove(&key); }
                    }
                }
            }
            Acquisition::FillScrap(item) => {
                let held=current["module"]["scrap"]["inventory"].as_object().map_or(0,Map::len) as i64;
                let limit=current["module"]["scrap"]["limit"].i64_or_zero();
                for _ in 0..limit.saturating_sub(held).clamp(0,100) {
                    pushes.extend(scrap::gain(state,pkg,current,item,now)?);
                }
            }
            Acquisition::BindChars { marker,count } if super::super::content::operator_effect_exists(pkg,THEME,marker) => {
                let mut candidates:Vec<_>=current["troop"]["chars"].object_entries()
                    .filter(|(_,char)|char["type"].as_str()!=Some(super::super::mercenary::STATE))
                    .map(|(inst,_)|inst.clone()).collect();
                candidates.sort_unstable();
                let seed=super::super::random::RunRandom::load(state)?.derive(super::super::random::RngDomain::Mechanism,&["acquire",THEME,&occurrence,&ordinal.to_string(),"bind"]);
                let assigned:Vec<_>=pick_n(seed,&candidates,*count)
                    .into_iter().filter(|inst|add_char_buff(&mut current["troop"]["chars"][inst],marker)).collect();
                if !assigned.is_empty() { pushes.push(push::relic_assigned(id,assigned)); }
                if current["troop"].is_object() { state.save_part(RunSection::Troop,&current["troop"])?; }
                if let Some(owned)=current["inventory"]["relic"].get_mut(&slot) { owned["used"]=json!(true); }
            }
            Acquisition::RevealNodes(types) => {
                let zone=player["cursor"]["zone"].i64_or_zero().to_string();
                if reveal_node_types(&mut current["map"]["zones"][zone],types) { state.save_part(RunSection::Map,&current["map"])?; }
            }
            _ => {}
        }
    }
    triggers::dynamic_layers(state, pkg, current);
    Ok(pushes)
}

pub(in crate::rlv2) fn reveal_node_types(zone: &mut Value, types: &str) -> bool {
    let mut changed = false;
    if let Some(nodes) = zone["nodes"].as_object_mut() {
        for node in nodes.values_mut() {
            let matches = types.split(',').any(|kind| match kind {
                "BATTLE_SHOP" => matches!(node["type"].as_i64(), Some(8 | 4096)),
                "SCRAP_SHOP" => node["type"].as_i64() == Some(super::super::shop::ROGUE_6_SCRAP_SHOP),
                _ => false,
            });
            if matches && node["visibility"].as_i64() != Some(0) {
                node["visibility"] = json!(0);
                changed = true;
            }
        }
    }
    changed
}

pub(in crate::rlv2) fn mark_used(current: &mut Value, id: &str) {
    if let Some(row) = current["inventory"]["relic"]
        .as_object_mut()
        .into_iter()
        .flat_map(Map::values_mut)
        .find(|row| row["id"].as_str() == Some(id))
    {
        row["used"] = json!(true);
    }
}

fn recruit_marker(pkg: &Package, id: &str) -> Option<String> {
    relic_buffs(pkg, THEME, id)?
        .iter()
        .find(|effect| effect.key == "next_recruit_upgrade_char_buff")?
        .text("char_buff")
}

fn upgrade_marker(id: &str) -> Option<String> {
    let ordinal = id.strip_prefix("rogue_6_relic_assign_")?.parse::<i64>().ok()?;
    (1..=8).contains(&ordinal).then(|| format!("rogue_6_from_relic_{ordinal}"))
}

pub(in crate::rlv2) fn assignment_markers(pkg: &Package, id: &str) -> impl Iterator<Item = String> {
    relic_buffs(pkg, THEME, id)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|effect| match effect.key.as_str() {
            "rand_gain_char_buff" => effect.text("char_buff_list"),
            "next_recruit_upgrade_char_buff" => effect.text("char_buff"),
            _ => None,
        })
        .chain(upgrade_marker(id))
}

pub(in crate::rlv2) fn bind_recruit(
    pkg: &Package,
    current: &mut Value,
    ticket_id: &str,
    upgraded: bool,
    operator: &mut Value,
    inst: &str,
    pushes: &mut Vec<Value>,
) {
    let mut notify = |id: &str| pushes.push(push::relic_assigned(id, [inst]));
    if upgraded && ticket_id.ends_with("_from_relic") {
        let source = instances(current)
            .filter_map(|(_, row)| row["id"].as_str())
            .filter_map(|id| {
                let marker = upgrade_marker(id)?;
                relic_buffs(pkg, THEME, id)?.iter().any(|effect| {
                    effect.key == "immediate_reward"
                        && effect.text("id").as_deref() == Some(ticket_id)
                }).then_some((id.to_owned(), marker))
            })
            .next();
        if let Some((id, marker)) = source {
            if add_char_buff(operator, &marker) {
                notify(&id);
            }
            mark_used(current, &id);
        }
    }
    let effects: Vec<_> = instances(current)
        .filter_map(|(_, row)| {
            if row["used"].as_bool() == Some(true) {
                return None;
            }
            let id = row["id"].as_str()?;
            let marker = recruit_marker(pkg, id)?;
            Some((id.to_owned(), marker))
        })
        .collect();
    for (id, marker) in effects {
        if add_char_buff(operator, &marker) {
            notify(&id);
        }
        mark_used(current, &id);
    }
}

pub(in crate::rlv2) fn grant_effect(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    count: i64,
    now: i64,
    _salt: &str,
) -> RuleResult<Vec<Value>> {
    if count<=0 { return Ok(Vec::new()); }
    if id.starts_with("pool_") || id=="drop_extra_pool" { return Err(reward_pools::missing(id)); }
    RunRewards::new(pkg,THEME,detail,now).from_source(super::super::economy::RewardSource::Effect)
        .give(state,player,current,id,count)
}

pub(in crate::rlv2) fn reward_bonus(pkg: &Package, current: &Value, item: &str) -> Vec<i64> {
    buffs(pkg, current, "up_reward")
        .into_iter()
        .filter(|buff| {
            buff.text("id").as_deref() == Some(item)
                && buff.text("mask").as_deref() == Some("battle")
        })
        .filter_map(|buff| Some((buff.num("up")? * 100.).round() as i64))
        .collect()
}

pub(in crate::rlv2) fn rarity(detail: &Record<'_>, id: &str) -> i64 {
    detail.dict_record("Items", base_id(id))
        .and_then(|row| row.i64("Rarity"))
        .unwrap_or(2)
}

pub(in crate::rlv2) fn shop_price(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    id: &str,
    price: i64,
) -> i64 {
    let kind = some_or!(roguelike_item_type(pkg, detail, id), return price);
    let rarity = match rarity(detail, id) {
        4 => "SUPER_RARE",
        3 => "RARE",
        _ => "NORMAL",
    };
    let ratio = buffs(pkg, current, "shop_discount_item")
        .into_iter()
        .filter(|buff| {
            buff.text("type").as_deref() == Some(kind.as_str())
                && buff.text("rarity").as_deref() == Some(rarity)
        })
        .filter_map(|buff| buff.num("ratio"))
        .fold(1., |acc, ratio| acc * ratio.clamp(0., 1.));
    ((price as f64) * ratio).ceil() as i64
}

pub(in crate::rlv2) fn encounter_pool(stem: &str, choice: &str) -> &'static str {
    match stem
        .strip_prefix("ro6_")
        .or_else(|| choice.strip_prefix("choice_ro6_"))
    {
        Some(name) if name.starts_with("bat5") => "node_incident_lake_fairy_direct",
        Some(name) if name.starts_with("res5") => "node_incident_knock_lever",
        Some(name) if name.starts_with("normal4") => {
            "node_incident_praised_shadow_random_collectible"
        }
        _ => "",
    }
}

pub(in crate::rlv2) mod reward_pools {
    use dtnext_rules_core::prelude::*;

    /// Records a pool granted by an accepted automatic trigger, not a pending player
    /// choice. Unknown quantities stay unknown; no item or claim is created.
    pub(in crate::rlv2) fn defer(
        state: &mut PlayerState,
        phase: &str,
        trigger: &str,
        source: &str,
        pool: &str,
        count: Option<i64>,
    ) -> RuleResult {
        if count.is_some_and(|n| n <= 0) {
            return Ok(());
        }
        let receipt = ["rlv2", "run", "deferredAutomaticRewards", phase, trigger, source, pool];
        if crate::ext::ext_get(state, &receipt).is_none() {
            crate::ext::ext_set(state, &receipt, json!({"pool":pool,"count":count,"claimed":false}))?;
        }
        Ok(())
    }

    // A named pool in a buff or scene is a reference, not a membership/weight
    // table. Item rarity alone does not establish the authoritative distribution.
    pub(in crate::rlv2) fn missing(pool: &str) -> RuleError {
        RuleError::bad_request(format!("当前原包没有黑流树海奖励池 {pool} 的成员与抽取权重，未执行该操作"))
    }
}
