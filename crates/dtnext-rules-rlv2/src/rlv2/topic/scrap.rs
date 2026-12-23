use super::*;
use crate::rlv2::{effect, lifecycle};
use crate::Context;

const INVENTORY: &[&str] = &["rlv2", "current", "module", "scrap", "inventory"];
const VEHICLE: &[&str] = &["rlv2", "current", "module", "scrap", "activeVehicle"];
const LEGACY: &[&str] = &["rlv2", "outer", "rogue_6", "record", "legacy"];

fn module(p: &Package) -> RuleResult<Record<'_>> {
    p.record(RLV2_TABLE, "Modules", "rogue_6")
        .and_then(|m| m.table("Scrap"))
        .or_internal("缺少黑流零件规则")
}

pub(super) fn add(c: &mut ActionContext<'_, '_>, id: &str) -> RuleResult {
    let m = module(c.p)?;
    let definition = ["MoveScrapData", "GoodsScrapData", "PassiveScrapData"]
        .iter()
        .find_map(|table| m.dict_record(table, id))
        .or_internal("缺少零件定义")?;
    let value = definition.i64_or_zero("SellPrice");
    let inst = resource::next_instance(c.s, "s")?;
    let changes: Vec<_> =
        c.s.object_rows(INVENTORY)
            .into_iter()
            .flatten()
            .filter_map(|(key, row)| {
                let extra = match row.get_str("id")?.as_ref() {
                    "rogue_6_scrap_G_07" => 1,
                    "rogue_6_scrap_G_09" => 4,
                    _ => return None,
                };
                Some((key.to_string(), row.get_i64("value")? + extra))
            })
            .collect();
    for (key, new) in changes {
        c.s.set_i64(
            &[
                "rlv2",
                "current",
                "module",
                "scrap",
                "inventory",
                &key,
                "value",
            ],
            new,
        )?;
    }
    c.s.set_value(
        &["rlv2", "current", "module", "scrap", "inventory", &inst],
        json!({"instId":inst,"id":id,"value":value,"useCnt":0,"ts":c.now}),
    )?;
    resource::record_item(c.s, "scrapList", id)?;
    if id == "rogue_6_scrap_G_07" {
        resource::grant(
            c.s,
            c.p,
            c.now,
            "rogue_6_scrap_G_08",
            3,
            "buff",
            &mut Vec::new(),
        )?;
    }
    Ok(())
}

pub fn scrap_change_vehicle(
    s: &mut PlayerState,
    p: &Package,
    inst_id: Option<&str>,
) -> RuleResult<Vec<Value>> {
    if let Some(key) = inst_id {
        let id = s
            .get_str(&["rlv2", "current", "module", "scrap", "inventory", key, "id"])
            .or_bad_request("零件不存在")?;
        module(p)?
            .dict_record("MoveScrapData", &id)
            .or_bad_request("无法装载该零件")?;
    }
    s.set_value(
        VEHICLE,
        json!({"instId":inst_id,"isWalk":inst_id.is_none()}),
    )?;
    Ok(Vec::new())
}

fn take(s: &mut PlayerState, key: &str) -> RuleResult<String> {
    let path = &["rlv2", "current", "module", "scrap", "inventory", key];
    let id = s
        .get_str(&["rlv2", "current", "module", "scrap", "inventory", key, "id"])
        .or_bad_request("零件不存在")?;
    if s.get(VEHICLE).is_some_and(|v| v["instId"] == key) {
        s.set_value(VEHICLE, json!({"isWalk":true,"instId":null}))?;
    }
    s.remove_value_with_delta(path)?;
    Ok(id)
}

pub fn scrap_discard(
    s: &mut PlayerState,
    _c: &Context<'_>,
    _now: i64,
    inst_id: &str,
) -> RuleResult<Vec<Value>> {
    let id = take(s, inst_id)?;
    resource::fact(s, "discard", Some(&id), 1)?;
    Ok(Vec::new())
}

pub struct ScrapIdentifyOutcome {
    pub scrap: Vec<Value>,
    pub legacy: Vec<Value>,
    pub push_messages: Vec<Value>,
}

pub fn scrap_identify(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    count: i64,
) -> RuleResult<ScrapIdentifyOutcome> {
    let (_, content) = event::front(s, event::Kind::BattleShop)?;
    RuleError::reject_if(
        content["battleShop"]["id"] != "scrap_shop",
        "当前不是秘境行商",
    )?;
    let seed = module(p)?
        .table("ModuleConsts")
        .and_then(|v| v.nonempty_str("IdentifyScrapId"))
        .or_internal("缺少培育种子定义")?;
    let mut seeds: Vec<_> = s
        .object_rows(INVENTORY)
        .into_iter()
        .flatten()
        .filter(|(_, row)| row.get_str("id").as_deref() == Some(seed))
        .map(|(key, _)| key.to_string())
        .collect();
    seeds.sort_by_key(|v| v.strip_prefix("s_").and_then(|k| k.parse::<u64>().ok()));
    RuleError::reject_if(count <= 0 || count as usize > seeds.len(), "种子数量不足")?;
    let d = resource::detail(s, p)?;
    let pool: Vec<_> = key_values(d.list("Items"))
        .filter_map(|(id, item)| match item.i64("Type") {
            Some(48) if id != seed => Some((id, false)),
            Some(49)
                if d.dict_record("LegacyItems", id)
                    .is_some_and(|v| v.native_bool("HideLegacyItem") != Some(true)) =>
            {
                Some((id, true))
            }
            _ => None,
        })
        .collect();
    let mut result = ScrapIdentifyOutcome {
        scrap: Vec::new(),
        legacy: Vec::new(),
        push_messages: Vec::new(),
    };
    let mut future = s.get(LEGACY).unwrap_or_else(|| json!([]));
    for key in seeds.iter().take(count as usize) {
        take(s, key)?;
        let (id, legacy) = pool[random::below(s, "seed", "identify", pool.len())?];
        let bundle = json!({"sub":0,"id":id,"count":1});
        if legacy {
            future
                .as_array_mut()
                .or_internal("襁褓培育记录无效")?
                .push(json!(id));
            result.legacy.push(bundle);
        } else {
            resource::grant(s, p, now, id, 1, "seed", &mut result.push_messages)?;
            result.scrap.push(bundle);
        }
    }
    s.set_value(LEGACY, future)?;
    let path = &["rlv2", "run", "growSeed"];
    let n = ext::ext_get_i64(s, path).unwrap_or_default();
    ext::ext_set_i64(s, path, n + count)?;
    Ok(result)
}

pub(in crate::rlv2) fn apply_legacy(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    let Some(items) = s.get(LEGACY) else {
        return Ok(());
    };
    let d = resource::detail(s, p)?;
    let mut support = 0;
    let mut options = Vec::new();
    for id in items.array_items().filter_map(Value::as_str) {
        for e in effect::bind(d, "Relics", id, id) {
            match e.key {
                "init_gift" => resource::grant(
                    s,
                    p,
                    now,
                    e.required("id")?,
                    e.num("count"),
                    "opening",
                    &mut Vec::new(),
                )?,
                "init_mode_relic"
                    if e.accepts(
                        "cond_mode_grade",
                        &s.get_i64_or_zero(&["rlv2", "current", "game", "modeGrade"])
                            .to_string(),
                    ) =>
                {
                    resource::grant(s, p, now, e.required("id")?, 1, "opening", &mut Vec::new())?;
                }
                "init_support_multi_chance" => support += e.num("add"),
                "force_add_choice" => options.push(e.required("choice_id")?),
                _ => {}
            }
        }
    }
    if support > 0 || !options.is_empty() {
        ext::ext_set(
            s,
            &["rlv2", "run", "legacySupport"],
            json!({"extra":support,"choices":options}),
        )?;
    }
    s.set_value(LEGACY, json!([]))?;
    Ok(())
}

pub fn scrap_sacrifice_choice(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    let (id, content) = event::front(s, event::Kind::Sacrifice)?;
    let sacrifice = &content["sacrifice"];
    let mut pushes = Vec::new();
    if !leave {
        let index = choice.or_bad_request("未选择交换物品")?;
        let d = resource::detail(s, p)?;
        let kind = sacrifice.field_str("type").or_internal("缺少交换类型")?;
        let (path, pool): (&[&str], &str) = match kind {
            "SCRAP" => (
                &["rlv2", "current", "module", "scrap", "inventory", index],
                "pool_scrap_3",
            ),
            "RELIC" => (&["rlv2", "current", "inventory", "relic", index], "relic"),
            _ => return Err(RuleError::bad_request("当前交换类型不支持该操作")),
        };
        let item = s.get(path).or_bad_request("交换对象不存在")?;
        let original = item.field_str("id").or_internal("交换物品缺少定义")?;
        RuleError::reject_if(
            !d.dict_record("Items", original)
                .is_some_and(|v| v.native_bool("CanSacrifice") == Some(true)),
            "该物品不可交换",
        )?;
        let cost = sacrifice["cost"].i64_or_zero();
        if cost > 0 {
            resource::pay(
                s,
                p,
                sacrifice.field_str("priceId").or_internal("缺少交换费用")?,
                cost,
            )?;
        }
        let result = resource::draw(s, p, pool)?;
        if kind == "SCRAP" {
            take(s, index)?;
        } else {
            s.remove_value_with_delta(path)?;
            effect::refresh_layers(s, p)?;
        }
        resource::grant(s, p, now, &result, 1, "sacrifice", &mut pushes)?;
    }
    event::consume(s, &id)?;
    if event::first_id(s).is_none() {
        pushes.extend(lifecycle::finish_visit(s, p, now)?);
    }
    Ok(pushes)
}
