use super::*;
use crate::rlv2::lifecycle;
const ROOT: &[&str] = &["rlv2", "current", "module", "fragment"];
fn fragment(p: &Package) -> RuleResult<Record<'_>> {
    p.record(RLV2_TABLE, "Modules", "rogue_4")
        .and_then(|v| v.table("Fragment"))
        .or_internal("缺少构想定义")
}
pub(super) fn init(s: &mut PlayerState, m: Record<'_>) -> RuleResult<Value> {
    let config = m
        .table("Fragment")
        .and_then(|f| f.table("ModuleConsts"))
        .or_internal("缺少构想常量")?;
    let base = config.i64_or_zero("LimitWeightThresholdValue");
    let mut nodes = json!({});
    for (ty, _) in key_values(
        m.table("NodeUpgrade")
            .and_then(|r| r.list("NodeUpgradeDataMap")),
    ) {
        let unlocked = s
            .get(&[
                "rlv2",
                "outer",
                "rogue_4",
                "collect",
                "nodeUpgrade",
                ty,
                "unlockList",
            ])
            .unwrap_or_else(|| json!([]));
        nodes[ty] = json!({"tempUpgrade":null,"upgradeList":unlocked,"currUpgradeIndex":unlocked.array_items().len() as i64-1});
    }
    Ok(
        json!({"fragment":{"totalWeight":0,"limitWeight":base,"overWeight":base*3/2,"fragments":{},"troopWeights":{},"troopCarry":[],"currInspiration":null},
        "disaster":{"curDisasterId":null,"disperseStep":0},"nodeUpgrade":{"nodeTypeInfoMap":nodes}}),
    )
}
pub(super) fn add(c: &mut ActionContext<'_, '_>, id: &str) -> RuleResult {
    let row = fragment(c.p)?
        .dict_record("FragmentData", id)
        .or_internal("缺少构想配置")?;
    let weight = row.i64_or_zero("Weight");
    let key = resource::next_instance(c.s, "f")?;
    resource::record_item(c.s, "fragmentList", id)?;
    c.s.set_value(&["rlv2","current","module","fragment","fragments",&key],json!({"id":id,"index":key,"used":false,"ts":c.now,"weight":weight,"value":row.i64_or_zero("Value"),"ei":-1}))?;
    change(
        c.s,
        &["rlv2", "current", "module", "fragment", "totalWeight"],
        weight,
        i64::MAX,
    )?;
    Ok(())
}
fn take(s: &mut PlayerState, index: &str) -> RuleResult<Value> {
    let path = ["rlv2", "current", "module", "fragment", "fragments", index];
    let item = s
        .get(&path)
        .filter(|v| v["used"] == false)
        .or_bad_request("构想不存在或已使用")?;
    s.set_value(
        &[
            "rlv2",
            "current",
            "module",
            "fragment",
            "fragments",
            index,
            "used",
        ],
        json!(true),
    )?;
    change(
        s,
        &["rlv2", "current", "module", "fragment", "totalWeight"],
        -item["weight"].i64_or_zero(),
        i64::MAX,
    )?;
    Ok(item)
}
pub(super) fn pay(s: &mut PlayerState, id: &str, n: i64) -> RuleResult {
    let items = s
        .get(&["rlv2", "current", "module", "fragment", "fragments"])
        .or_bad_request("尚无构想")?;
    let keys = items
        .object_entries()
        .filter(|(_, v)| v["used"] == false && v["id"] == id)
        .take(n as usize)
        .map(|(k, _)| k)
        .collect::<Vec<_>>();
    RuleError::reject_if(keys.len() != n as usize, "构想不足")?;
    for k in keys {
        take(s, k)?;
    }
    Ok(())
}
pub fn lose_fragment(
    s: &mut PlayerState,
    _p: &Package,
    _now: i64,
    index: &str,
) -> RuleResult<Vec<Value>> {
    take(s, index)?;
    Ok(vec![])
}
pub fn use_inspiration(
    s: &mut PlayerState,
    p: &Package,
    _now: i64,
    index: &str,
) -> RuleResult<Vec<Value>> {
    let item = take(s, index)?;
    let id = item["id"].str_or_empty();
    fragment(p)?
        .dict_record("FragmentBuffData", id)
        .or_bad_request("该构想不可用作灵感")?;
    s.set_value(
        &["rlv2", "current", "module", "fragment", "currInspiration"],
        json!({"instId":index,"id":id,"ei":item["ei"]}),
    )?;
    Ok(vec![])
}
pub fn set_troop_carry(
    s: &mut PlayerState,
    p: &Package,
    _now: i64,
    carry: &[String],
) -> RuleResult<Vec<Value>> {
    let constants = fragment(p)?
        .table("ModuleConsts")
        .or_internal("构想常量缺失")?;
    RuleError::reject_if(
        carry.len() > constants.i64_or_zero("CharWeightSlot") as usize,
        "携带干员过多",
    )?;
    let mut f = s.get(ROOT).or_bad_request("当前无构想模块")?;
    let mut limit = f["limitWeight"].i64_or_zero();
    for key in f["troopCarry"].array_items().filter_map(Value::as_str) {
        limit -= f["troopWeights"][key].i64_or_zero();
    }
    for key in carry {
        let ch = s
            .get(&["rlv2", "current", "troop", "chars", key])
            .or_bad_request("队员不存在")?;
        let w = f["troopWeights"][key].as_i64().unwrap_or_else(|| {
            constants.i64_or_zero("LimitWeightThresholdValue") + ch["evolvePhase"].i64_or_zero()
        });
        f["troopWeights"][key] = json!(w);
        limit += w;
    }
    f["limitWeight"] = json!(limit);
    f["overWeight"] = json!(limit * 3 / 2);
    f["troopCarry"] = json!(carry);
    s.set_value(ROOT, f)?;
    Ok(vec![])
}
pub fn upgrade_node(
    s: &mut PlayerState,
    p: &Package,
    _now: i64,
    ty: &str,
) -> RuleResult<Vec<Value>> {
    let path = [
        "rlv2",
        "current",
        "module",
        "nodeUpgrade",
        "nodeTypeInfoMap",
        ty,
    ];
    let mut info = s.get(&path).or_bad_request("不可升级的节点")?;
    let list = info["upgradeList"]
        .as_array_mut()
        .or_internal("缺少升级记录")?;
    let module = p
        .record(RLV2_TABLE, "Modules", "rogue_4")
        .and_then(|v| v.table("NodeUpgrade"))
        .or_internal("没有升级表")?;
    let entry = module
        .dict_record("NodeUpgradeDataMap", ty)
        .and_then(|r| r.records("PermItemList").nth(list.len()))
        .or_bad_request("已达最高等级")?;
    let item = entry
        .nonempty_str("CostItemId")
        .or_internal("缺少升级消耗")?;
    resource::pay(s, p, item, entry.i64_or_zero("CostItemCount"))?;
    list.push(json!(entry
        .nonempty_str("UpgradeId")
        .or_internal("缺少升级编号")?));
    s.set_value(
        &[
            "rlv2",
            "outer",
            "rogue_4",
            "collect",
            "nodeUpgrade",
            ty,
            "unlockList",
        ],
        json!(list),
    )?;
    info["currUpgradeIndex"] = json!(list.len() - 1);
    s.set_value(&path, info)?;
    crate::rlv2::runtime::count(s, "permUpgrade", 1)?;
    Ok(vec![])
}
pub fn alchemy(
    s: &mut PlayerState,
    p: &crate::Context<'_>,
    now: i64,
    leave: bool,
    indices: &[String],
) -> RuleResult<Vec<Value>> {
    let (parent, _) = event::front(s, event::Kind::Alchemy)?;
    if leave {
        event::consume(s, &parent)?;
        return lifecycle::finish_visit(s, p, now);
    }
    let table = fragment(p)?;
    let fields = table
        .table("ModuleConsts")
        .and_then(|v| v.i64("MaxAlchemyField"))
        .or_internal("缺少炼制槽位")?;
    RuleError::reject_if(indices.len() != fields as usize, "构想数量不符")?;
    let mut ids = vec![];
    let mut kinds = vec![];
    let mut power = 0;
    for key in indices {
        let item = take(s, key)?;
        let id = item["id"].str_or_empty();
        let row = table
            .dict_record("FragmentData", id)
            .or_internal("未知构想")?;
        ids.push(id.to_owned());
        kinds.push(row.i64_or_zero("Type"));
        power += item["value"].i64_or_zero().pow(2);
    }
    ids.sort();
    kinds.sort();
    let fixed = key_values(table.list("AlchemyFormulaData")).find(|(_, r)| {
        let mut required = dtnext_data::record::strings(r.list("FragmentIds")).collect::<Vec<_>>();
        required.sort();
        required == ids
    });
    let mut items = Vec::new();
    if let Some((_, recipe)) = fixed {
        items.push(json!({"id":recipe.nonempty_str("RewardId").or_internal("固定配方缺少奖励")?,"count":recipe.i64_or_zero("RewardCount")}));
    } else {
        let recipe = key_values(table.list("AlchemyData"))
            .map(|(_, r)| r)
            .filter(|r| {
                let Some(list) = r.list("FragmentTypeList") else {
                    return false;
                };
                let mut values = (0..list.len())
                    .filter_map(|i| list.i64(i))
                    .collect::<Vec<_>>();
                values.sort();
                values == kinds && r.i64_or_zero("FragmentSquareSum") <= power
            })
            .max_by_key(|r| r.i64_or_zero("FragmentSquareSum"))
            .or_internal("没有匹配的炼制配方")?;
        let d = resource::detail(s, p)?;
        let rarity = recipe.i64_or_zero("PoolRarity");
        if recipe.f32("RelicProp").unwrap_or_default() > 0.0 {
            let held = resource::held(s);
            let mut pool = key_values(d.list("Items"))
                .filter(|(id, r)| {
                    !held.contains(*id)
                        && r.i64_or_zero("Type") == 9
                        && r.i64_or_zero("Rarity") == rarity
                        && r.i64_or_zero("SubType") == 0
                })
                .map(|(k, _)| k)
                .collect::<Vec<_>>();
            RuleError::internal_if(pool.is_empty(), "炼制候选池为空")?;
            for _ in 0..pool.len().min(2) {
                let i = random::below(s, "reward", &parent, pool.len())?;
                items.push(json!({"id":pool.remove(i),"count":1}));
            }
        } else {
            let field = if recipe.f32("ShieldProp").unwrap_or_default() > 0.0 {
                "ShieldItemId"
            } else {
                "PopulationItemId"
            };
            let id = d
                .table("GameConst")
                .and_then(|v| v.nonempty_str(field))
                .or_internal("炼制缺少资源物品")?;
            items.push(json!({"id":id,"count":1}));
        }
    }
    crate::rlv2::runtime::count(s, "alchemy", 1)?;
    event::insert(
        s,
        Some(&parent),
        event::Kind::AlchemyReward,
        json!({"alchemyReward":{"items":items,"isSSR":fixed.is_some(),"isFail":false}}),
    )?;
    Ok(Vec::new())
}
pub fn alchemy_reward(
    s: &mut PlayerState,
    p: &crate::Context<'_>,
    now: i64,
    index: i64,
) -> RuleResult<Vec<Value>> {
    let (id, content) = event::front(s, event::Kind::AlchemyReward)?;
    let item = content["alchemyReward"]["items"]
        .get(index as usize)
        .or_bad_request("无效炼制奖励")?;
    event::consume(s, &id)?;
    let mut pushes = vec![];
    resource::grant(
        s,
        p,
        now,
        item["id"].str_or_empty(),
        item["count"].i64_or_zero(),
        "alchemy",
        &mut pushes,
    )?;
    Ok(pushes)
}
