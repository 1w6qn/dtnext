use super::*;
const TOTEMS: &[&str] = &["rlv2", "current", "module", "totem", "totemPiece"];
const FORECAST: &[&str] = &["rlv2", "current", "module", "totem", "predictTotemId"];
const CHAOS: &[&str] = &["rlv2", "current", "module", "chaos"];
fn thresholds(m: Record<'_>, grade: i64) -> RuleResult<Vec<i64>> {
    let rule = if grade == 0 { "rule_1" } else { "rule_2" };
    let rows = m
        .table("Chaos")
        .and_then(|v| v.list("LevelInfoDict"))
        .and_then(|l| l.records().find(|e| e.str("Key") == Some(rule)))
        .and_then(|r| r.list("Value"))
        .or_internal("坍缩阈值缺失")?;
    let mut levels = rows
        .records()
        .filter_map(|e| e.table("Value")?.i64("ChaosLevelBeginNum"))
        .collect::<Vec<_>>();
    levels.sort_unstable();
    RuleError::internal_if(levels.is_empty(), "坍缩阈值为空")?;
    Ok(levels)
}
pub(super) fn init(m: Record<'_>, grade: i64) -> RuleResult<Value> {
    let max = thresholds(m, grade)?[0];
    Ok(
        json!({"chaos":{"level":0,"value":0,"curMaxValue":max,"chaosList":[],"deltaChaos":{"preLevel":0,"afterLevel":0,"dValue":0,"dChaos":[]},"lastBattleGain":0},"totem":{"totemPiece":[]},"vision":{"value":0,"isMax":false}}),
    )
}
pub(super) fn add(c: &mut ActionContext<'_, '_>, id: &str) -> RuleResult {
    let index = resource::next_instance(c.s, "t")?;
    let mut list = c.s.get(TOTEMS).or_internal("缺少密文板")?;
    list.as_array_mut()
        .or_internal("密文板列表错误")?
        .push(json!({"index":index,"id":id,"ts":c.now,"used":false}));
    c.s.set_value(TOTEMS, list)?;
    Ok(())
}
fn next_chaos<'p>(
    s: &mut PlayerState,
    table: Record<'p>,
    list: &[Value],
) -> RuleResult<(&'p str, Record<'p>)> {
    let limit = table
        .table("ModuleConsts")
        .and_then(|r| r.i64("MaxChaosSlot"))
        .or_internal("范式槽上限缺失")? as usize;
    let choices: Vec<_> = key_values(table.list("ChaosDatas"))
        .filter(|(id, row)| {
            !list.iter().any(|v| v == id)
                && match row.nonempty_str("PrevChaosId") {
                    Some(prior) => list.iter().any(|x| x == prior),
                    None => {
                        row.nonempty_str("NextChaosId")
                            .is_none_or(|next| !list.iter().any(|x| x == next))
                            && list.len() < limit
                    }
                }
        })
        .collect();
    Ok(choices[random::below(s, "mechanism", "chaos", choices.len())?])
}
pub(super) fn predict(c: &mut ActionContext<'_, '_>) -> RuleResult {
    if let Some(id) = c.s.get_str(FORECAST) {
        add(c, &id)?;
        c.s.remove_value_with_delta(FORECAST)?;
    }
    let m = c.modules()?;
    let table = m.table("Chaos").or_internal("缺少坍缩模块")?;
    let chaos = c.s.get(CHAOS).or_internal("缺少坍缩状态")?;
    let current = chaos["level"].i64_or_zero();
    let cap = table
        .table("ModuleConsts")
        .and_then(|v| v.i64("MaxChaosLevel"))
        .or_internal("缺少最高坍缩等级")?;
    if current >= cap {
        return Ok(());
    }
    if current >= 3 {
        if chaos.field_str("predict").is_none() {
            let (id, _) = next_chaos(
                c.s,
                table,
                chaos["chaosList"].as_array().or_internal("缺少范式列表")?,
            )?;
            c.s.set_value(
                &["rlv2", "current", "module", "chaos", "predict"],
                json!(id),
            )?;
        }
        event::insert(c.s, None, event::Kind::Predict, json!({"predict":{}}))?;
        return Ok(());
    }
    let pieces = m.table("TotemBuff").or_internal("缺少密文板定义")?;
    let candidates = key_values(pieces.list("TotemBuffDatas"))
        .filter(|(_, r)| r.str("CombineGroupName") == Some("normal"))
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    let id = candidates[random::below(c.s, "mechanism", "totem/predict", candidates.len())?];
    c.s.set_value(FORECAST, json!(id))?;
    c.s.remove_value_with_delta(&["rlv2", "current", "module", "chaos", "predict"])?;
    event::insert(c.s, None, event::Kind::Predict, json!({"predict":{}}))?;
    Ok(())
}
pub fn confirm_predict(s: &mut PlayerState) -> RuleResult<bool> {
    let (id, _) = event::front(s, event::Kind::Predict)?;
    event::consume(s, &id)?;
    Ok(true)
}
pub(super) fn chaos(c: &mut ActionContext<'_, '_>, kind: &str, n: i64) -> RuleResult {
    let m = c.modules()?;
    let grade =
        c.s.get_i64_or_zero(&["rlv2", "current", "game", "modeGrade"]);
    let levels = thresholds(m, grade)?;
    let mut module = c.s.get(CHAOS).or_internal("缺少坍缩模块")?;
    let old = module["value"].i64_or_zero();
    let prev = module["level"].i64_or_zero() as usize;
    let value = match kind {
        "CHAOS_LEVEL" => {
            let i = (prev as i64 + n).clamp(0, levels.len() as i64) as usize;
            if i == 0 {
                0
            } else {
                levels[i - 1]
            }
        }
        "CHAOS_PURIFY" => (old - n).max(0),
        _ => (old + n).max(0),
    };
    let level = levels.partition_point(|min| *min <= value);
    let table = m.table("Chaos").or_internal("缺少坍缩定义")?;
    let mut forecast = module.field_str("predict").map(str::to_owned);
    let list = module["chaosList"]
        .as_array_mut()
        .or_internal("缺少范式列表")?;
    let mut changes = vec![];
    for _ in prev..level {
        let previous = forecast.take();
        let (id, row) = if let Some(id) = previous.as_deref() {
            (
                id,
                table
                    .dict_record("ChaosDatas", id)
                    .or_internal("预见的坍缩范式缺少定义")?,
            )
        } else {
            next_chaos(c.s, table, list)?
        };
        if let Some(pos) = row
            .nonempty_str("PrevChaosId")
            .and_then(|v| list.iter().position(|i| i == v))
        {
            list[pos] = json!(id)
        } else {
            list.push(json!(id))
        }
        changes.push(id.to_owned());
    }
    for _ in level..prev {
        if let Some(id) = list.pop().and_then(|v| v.as_str().map(str::to_owned)) {
            if let Some(prior) = table
                .dict_record("ChaosDatas", &id)
                .and_then(|r| r.nonempty_str("PrevChaosId"))
            {
                list.push(json!(prior));
            }
            if forecast
                .as_deref()
                .and_then(|f| table.dict_record("ChaosDatas", f))
                .and_then(|r| r.nonempty_str("PrevChaosId"))
                == Some(id.as_str())
            {
                forecast = Some(id.clone());
            }
            changes.push(id);
        }
    }
    if let Some(id) = forecast {
        module["predict"] = json!(id)
    } else if module.get("predict").is_some() {
        module
            .as_object_mut()
            .or_internal("坍缩状态异常")?
            .remove("predict");
        c.s.remove_value_with_delta(&["rlv2", "current", "module", "chaos", "predict"])?;
    }
    module["value"] = json!(value);
    module["level"] = json!(level);
    module["curMaxValue"] = json!(levels.get(level).copied().unwrap_or(value));
    module["deltaChaos"] =
        json!({"preLevel":prev,"afterLevel":level,"dValue":value-old,"dChaos":changes});
    c.s.set_value(CHAOS, module)?;
    Ok(())
}

pub struct UseTotemOutcome {
    pub targets: Vec<String>,
    pub pushes: Vec<Value>,
}
pub fn use_totem(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    indices: &[String],
    nodes: &[String],
) -> RuleResult<UseTotemOutcome> {
    let ctx = ActionContext::new(s, p, now)?;
    let defs = ctx
        .modules()?
        .table("TotemBuff")
        .or_internal("缺少密文板模块")?;
    let mut pieces = s.get(TOTEMS).or_internal("未持有密文板")?;
    let mut parts = [None, None];
    for index in indices {
        let piece = pieces
            .as_array_mut()
            .or_internal("密文板列表无效")?
            .iter_mut()
            .find(|v| v["index"] == *index && v["used"] != true)
            .or_bad_request("密文板不可用")?;
        let row = defs
            .dict_record("TotemBuffDatas", piece["id"].str_or_empty())
            .or_internal("缺少密文板定义")?;
        let pos = row.i64_or_zero("Pos") as usize;
        let slot = parts.get_mut(pos).or_internal("未知密文位置")?;
        RuleError::reject_if(slot.is_some(), "密文位置重复")?;
        *slot = Some(row);
        if piece["affix"] == "rogue_3_totem_enchant_1" {
            piece["affix"] = Value::Null;
        } else {
            piece["used"] = json!(true);
        }
    }
    let [Some(loc), Some(eff)] = parts else {
        return Err(RuleError::bad_request("密文组合不完整"));
    };
    RuleError::reject_if(
        loc.str("CombineGroupName") != eff.str("CombineGroupName"),
        "密文组合不匹配",
    )?;
    let zone = s
        .get_i64(&["rlv2", "current", "player", "cursor", "zone"])
        .or_internal("区域缺失")?
        .to_string();
    let list = s
        .get(&["rlv2", "current", "map", "zones", &zone, "nodes"])
        .or_internal("区域节点缺失")?;
    let mut targets = nodes.to_vec();
    let current = s
        .get_i64(&["rlv2", "current", "player", "cursor", "position", "x"])
        .unwrap_or(-1);
    if targets.is_empty() && loc.native_bool("IsManual") != Some(true) {
        let types = loc
            .table("LinkedNodeTypeData")
            .and_then(|v| v.list("EffectiveNodeTypes"));
        for (k, node) in list.object_entries() {
            let d = node["pos"]["x"].i64_or_zero() - current;
            if (loc.i64_or_zero("DistanceMin")..=loc.i64_or_zero("DistanceMax")).contains(&d)
                && types.is_some_and(|v| (0..v.len()).any(|i| v.i64(i) == node.field_i64("type")))
            {
                targets.push(k.clone());
            }
        }
    }
    RuleError::reject_if(targets.is_empty(), "没有有效的宣告目标")?;
    let resonance = loc.i64("Color") == eff.i64("Color");
    let code = eff
        .str("TotemId")
        .and_then(|id| id.strip_prefix("rogue_3_totem_"))
        .or_internal("密文缺少效果标识")?;
    let mark = format!("node_effect_{code}_{}", if resonance { "a" } else { "b" });
    let mut pushes = vec![];
    for key in &targets {
        let mut node = list.get(key).cloned().or_bad_request("目标节点不存在")?;
        let mut marks = node["attach"].as_array().cloned().unwrap_or_default();
        marks.push(json!(mark));
        node["attach"] = json!(marks);
        let new_type = match code {
            "G_E2" => Some(4096),
            "G_E4" => Some(1024),
            "G_E6" => Some(32),
            "B_E3" => Some(2),
            "B_E5" => Some(2048),
            "B_E7" => Some(16),
            _ => None,
        };
        if let Some(ty) = new_type {
            node["type"] = json!(ty);
            node["visibility"] = json!(0);
            if ty != 2 {
                node.as_object_mut()
                    .or_internal("地图节点缺少数据")?
                    .remove("stage");
            }
            ext::ext_set(
                s,
                &["rlv2", "run", "nodes", &zone, key],
                json!({"type":ty,"stage":node["stage"]}),
            )?;
        }
        s.set_value(
            &["rlv2", "current", "map", "zones", &zone, "nodes", key],
            node,
        )?;
        match code {
            "G_E7" => resource::grant(s, p, now, "rogue_3_gold", 4, "totem", &mut pushes)?,
            "R_E7" => resource::grant(s, p, now, "rogue_3_hp", 2, "totem", &mut pushes)?,
            _ => {}
        }
    }
    if resonance {
        let path = ["rlv2", "run", "totemResonance"];
        let n = ext::ext_get_i64(s, &path).unwrap_or(0);
        ext::ext_set_i64(s, &path, n + 1)?;
    }
    s.set_value(TOTEMS, pieces)?;
    crate::rlv2::runtime::count(s, "totemUses", 1)?;
    Ok(UseTotemOutcome { targets, pushes })
}
