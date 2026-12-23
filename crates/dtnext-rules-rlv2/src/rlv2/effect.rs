use super::{random, recruit, resource, topic};
use dtnext_data::record::key_values;
use dtnext_rules_core::{ext, prelude::*};

pub(super) struct Effect<'a> {
    pub source: String,
    pub slot: usize,
    pub key: &'a str,
    definition: Record<'a>,
}

impl<'a> Effect<'a> {
    fn param(&self, key: &str) -> Option<Record<'a>> {
        self.definition
            .records("Blackboard")
            .find(|v| v.str("Key") == Some(key))
    }
    pub fn text(&self, key: &str) -> Option<&'a str> {
        self.param(key)?.nonempty_str("ValueStr")
    }
    pub fn value(&self, key: &str) -> Option<f64> {
        let v = self.param(key)?;
        Some(
            v.f32("Value")
                .map(f64::from)
                .or_else(|| v.f64("Value"))
                .unwrap_or_default(),
        )
    }
    pub fn num(&self, key: &str) -> i64 {
        self.value(key).unwrap_or_default() as i64
    }
    pub fn accepts(&self, key: &str, expected: &str) -> bool {
        self.text(key)
            .is_none_or(|list| list.split(',').any(|v| v == expected))
    }
    pub fn required(&self, key: &str) -> RuleResult<&'a str> {
        self.text(key).ok_or_else(|| {
            RuleError::internal(format!(
                "{}[{}] {} 缺少 {key}",
                self.source, self.slot, self.key
            ))
        })
    }
    fn reward(
        &self,
        s: &mut PlayerState,
        p: &Package,
        now: i64,
        pushes: &mut Vec<Value>,
    ) -> RuleResult {
        self.reward_in(&mut resource::RewardFlow::default(), s, p, now, pushes)
    }
    fn reward_in(
        &self,
        flow: &mut resource::RewardFlow,
        s: &mut PlayerState,
        p: &Package,
        now: i64,
        pushes: &mut Vec<Value>,
    ) -> RuleResult {
        let id = self.required("id")?;
        let count = self.value("count").ok_or_else(|| {
            RuleError::internal(format!(
                "{}[{}] {} 缺少数量",
                self.source, self.slot, self.key
            ))
        })? as i64;
        flow.grant(s, p, now, id, count, "buff", pushes)
    }
}

pub(super) fn bind<'a>(d: Record<'a>, table: &str, id: &str, source: &str) -> Vec<Effect<'a>> {
    d.dict_record(table, id)
        .into_iter()
        .flat_map(|row| row.records("Buffs"))
        .enumerate()
        .map(|(slot, definition)| Effect {
            source: source.to_owned(),
            slot,
            key: definition.str("Key").unwrap_or_default(),
            definition,
        })
        .collect()
}

fn relics(s: &mut PlayerState) -> Vec<(String, String)> {
    let mut rows: Vec<_> = s
        .object_rows(&["rlv2", "current", "inventory", "relic"])
        .into_iter()
        .flatten()
        .filter_map(|(index, row)| Some((index.to_string(), row.get_str("id")?.into_owned())))
        .collect();
    rows.sort_by_key(|(id, _)| id.strip_prefix("r_").and_then(|v| v.parse::<u64>().ok()));
    rows
}

pub(super) fn active<'a>(s: &mut PlayerState, d: Record<'a>) -> Vec<Effect<'a>> {
    let mut effects = Vec::new();
    for (index, id) in relics(s) {
        effects.extend(bind(d, "Relics", &id, &index));
    }
    if let Some(buffs) = s.get(&["rlv2", "current", "buff", "squadBuff"]) {
        for id in buffs.array_items().filter_map(Value::as_str) {
            effects.extend(bind(d, "SquadBuffData", id, id));
        }
    }
    let mut chars = s
        .object_keys(&["rlv2", "current", "troop", "chars"])
        .unwrap_or_default();
    chars.sort_by_key(|id| id.parse::<u64>().ok());
    for index in chars {
        if let Some(buffs) = s.get(&["rlv2", "current", "troop", "chars", &index, "charBuff"]) {
            for id in buffs.array_items().filter_map(Value::as_str) {
                effects.extend(bind(d, "CharBuffData", id, &format!("{index}/{id}")));
            }
        }
    }
    effects
}

pub(super) fn reward_count(
    s: &mut PlayerState,
    p: &Package,
    id: &str,
    n: i64,
    source: &str,
) -> RuleResult<i64> {
    if source == "battle_claim" {
        return Ok(n);
    }
    let d = resource::detail(s, p)?;
    let rate: f64 = active(s, d)
        .iter()
        .filter(|e| e.key == "up_reward" && e.text("id") == Some(id) && e.accepts("mask", source))
        .filter_map(|e| e.value("up"))
        .map(|v| 1. + v)
        .product();
    Ok((n as f64 * rate).floor() as i64)
}

pub(super) fn initial_layer(d: Record<'_>, id: &str) -> Option<i64> {
    bind(d, "Relics", id, id)
        .into_iter()
        .find(|e| e.key.starts_with("layer_") && e.text("src") == Some(id))
        .map(|e| e.num("init"))
}

pub(super) fn refresh_layers(s: &mut PlayerState, p: &Package) -> RuleResult {
    let d = resource::detail(s, p)?;
    let items = relics(s);
    for (index, id) in &items {
        for e in bind(d, "Relics", id, index)
            .iter()
            .filter(|e| e.key == "layer_relic_owned")
        {
            let n = items
                .iter()
                .filter_map(|(_, id)| d.dict_record("Items", id))
                .filter(|item| {
                    item.i64("Type") == Some(9)
                        && e.accepts(
                            "sub_type",
                            match item.i64_or_zero("SubType") {
                                0 => "NONE",
                                1 => "CURSE",
                                16 => "SECRET",
                                _ => "OTHER",
                            },
                        )
                })
                .count() as i64;
            let layer = (n * e.num("scale")).min(e.num("max"));
            s.set_i64(
                &["rlv2", "current", "inventory", "relic", index, "layer"],
                layer,
            )?;
        }
    }
    Ok(())
}

fn mutate(s: &mut PlayerState, d: Record<'_>, count: i64, pushes: &mut Vec<Value>) -> RuleResult {
    let pool: Vec<_> = key_values(d.list("CharBuffData"))
        .filter_map(|(k, r)| (r.i64("BuffType") == Some(1)).then_some(k))
        .collect();
    let mut eligible: Vec<_> = s
        .object_rows(&["rlv2", "current", "troop", "chars"])
        .into_iter()
        .flatten()
        .filter(|(_, row)| {
            row.get_value("charBuff")
                .is_none_or(|v| v.array_items().all(|b| !pool.contains(&b.str_or_empty())))
        })
        .map(|(k, _)| k.to_string())
        .collect();
    for _ in 0..count {
        if eligible.is_empty() {
            break;
        }
        let target = eligible.remove(random::below(s, "mutation", "target", eligible.len())?);
        let id = pool[random::below(s, "mutation", &target, pool.len())?];
        let path = &["rlv2", "current", "troop", "chars", &target, "charBuff"];
        let mut buffs = s.get(path).unwrap_or_else(|| json!([]));
        buffs
            .as_array_mut()
            .or_internal("干员效果格式异常")?
            .push(json!(id));
        s.set_value(path, buffs)?;
        pushes.push(json!({"path":"rlv2GotCharBuff","payload":{"charList":[target],"buffId":id}}));
    }
    Ok(())
}

pub(super) fn acquire(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    table: &str,
    id: &str,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    acquire_in(
        &mut resource::RewardFlow::default(),
        s,
        p,
        now,
        table,
        id,
        pushes,
    )
}
pub(super) fn acquire_in(
    flow: &mut resource::RewardFlow,
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    table: &str,
    id: &str,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    let d = resource::detail(s, p)?;
    for e in bind(d, table, id, id) {
        match e.key {
            "immediate_reward" if e.text("trig_type") != Some("COST") => {
                e.reward_in(flow, s, p, now, pushes)?
            }
            "immediate_cost" => resource::lose(s, p, e.required("id")?, e.num("count"))?,
            "immediate_recruit" => recruit::add_guests(s, p, e.required("char_list")?)?,
            "immediate_mutation" => mutate(s, d, e.num("count"), pushes)?,
            "immediate_virtue" => {
                let buffs = s
                    .get(&["rlv2", "current", "buff", "squadBuff"])
                    .unwrap_or_else(|| json!([]));
                let mut ids: Vec<_> = key_values(d.list("SquadBuffData"))
                    .filter(|(k, _)| !buffs.array_items().any(|b| b == k))
                    .map(|v| v.0)
                    .collect();
                for _ in 0..e.num("count") {
                    if ids.is_empty() {
                        break;
                    }
                    let id = ids.remove(random::below(s, "effect", "virtue", ids.len())?);
                    let mut buffs = s
                        .get(&["rlv2", "current", "buff", "squadBuff"])
                        .or_internal("小队效果缺失")?;
                    buffs
                        .as_array_mut()
                        .or_internal("小队效果格式异常")?
                        .push(json!(id));
                    s.set_value(&["rlv2", "current", "buff", "squadBuff"], &buffs)?;
                    acquire_in(flow, s, p, now, "SquadBuffData", id, pushes)?;
                    pushes.push(json!({"path":"rlv2GotSquadBuff","payload":{"idList":[id]}}));
                }
            }
            "level_limitation_up" => {
                let path = &["rlv2", "current", "player", "property", "maxLevel"];
                let old = s.get_i64(path).or_internal("缺少等级上限")?;
                s.set_i64(path, old + e.num("up"))?;
            }
            "set_dice" => topic::grant(s, p, now, "DICE_TYPE", e.required("id")?, 1, pushes)?,
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn on_zone(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    let d = resource::detail(s, p)?;
    let index = s
        .get_i64(&["rlv2", "current", "player", "cursor", "zone"])
        .or_internal("缺少当前区域")?
        .to_string();
    let zone = s
        .get_str(&["rlv2", "current", "map", "zones", &index, "id"])
        .or_internal("缺少区域定义编号")?;
    for e in active(s, d) {
        if !e.accepts("zone", &zone) {
            continue;
        }
        match e.key {
            "zone_into_reward" => e.reward(s, p, now, pushes)?,
            "zone_into_mutation" => mutate(s, d, e.num("count"), pushes)?,
            "zone_into_cost" => resource::lose(s, p, e.required("id")?, e.num("count"))?,
            "zone_into_reward_once" => {
                let slot = e.slot.to_string();
                let key = &["rlv2", "run", "zoneRewards", &e.source, &slot];
                if ext::ext_get(s, key).is_none() {
                    ext::ext_set(s, key, json!(zone))?;
                    e.reward(s, p, now, pushes)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn on_dice(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    let d = resource::detail(s, p)?;
    for e in active(s, d).iter().filter(|e| e.key == "gain_on_dice_roll") {
        e.reward(s, p, now, pushes)?;
    }
    Ok(())
}

pub(super) fn after_battle(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    success: bool,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    let d = resource::detail(s, p)?;
    for e in active(s, d) {
        if e.value("is_success").is_some() && (e.num("is_success") == 1) != success {
            continue;
        }
        match e.key {
            "battle_extra_reward" if success && e.num("is_zone_end_battle") == 0 => {
                e.reward(s, p, now, pushes)?
            }
            "layer_after_battle_data" => {
                let path = &["rlv2", "current", "inventory", "relic", &e.source, "layer"];
                let Some(layer) = s.get_i64(path) else {
                    continue;
                };
                if let Some(prob) = e.value("prob") {
                    if random::below(s, "layer", &e.source, 10000)?
                        >= (prob * 10000.).round() as usize
                    {
                        continue;
                    }
                }
                let n = match e.text("suffix") {
                    Some(key) => {
                        ext::ext_get_i64(s, &["rlv2", "run", "battleData", key]).unwrap_or_default()
                    }
                    None => 1,
                };
                let step = e.value("scale").unwrap_or(1.) as i64;
                s.set_i64(path, (layer + n * step).min(e.num("max")))?;
            }
            _ => {}
        }
    }
    Ok(())
}
