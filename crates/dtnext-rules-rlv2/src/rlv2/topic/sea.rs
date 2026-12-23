use super::*;
use crate::rlv2::{effect, shop};

pub(super) fn enter(ctx: &mut ActionContext<'_, '_>) -> RuleResult {
    if map::floor(ctx.s)? == 1 {
        return Ok(());
    }
    let light = ctx
        .s
        .get_i64_or_zero(&["rlv2", "current", "module", "san", "sanity"]);
    let module = ctx
        .modules()?
        .table("SanCheck")
        .or_internal("缺少灯火数据")?;
    let group = module
        .records("SanRanges")
        .filter(|r| r.i64_or_zero("SanMax") >= light)
        .min_by_key(|r| r.i64_or_zero("SanMax"))
        .and_then(|r| r.nonempty_str("DiceGroupId"))
        .or_internal("灯火未绑定检定组")?;
    let (result, again) = roll(ctx, group, true)?;
    event::insert(
        ctx.s,
        None,
        event::Kind::Dice,
        json!({"dice":{"result":result,"rerollCount":i64::from(again),"_isSancheck":true,"_done":false,"_history":[]}}),
    )?;
    Ok(())
}
fn roll(c: &mut ActionContext<'_, '_>, group: &str, sanity: bool) -> RuleResult<(Value, bool)> {
    let module = c.modules()?.table("Dice").or_internal("缺少骰子定义")?;
    let id =
        c.s.get_str(&["rlv2", "current", "module", "dice", "id"])
            .or_internal("未选择骰子")?;
    let faces = module
        .dict_record("Dice", &id)
        .and_then(|r| r.i64("DiceFaceCount"))
        .filter(|n| *n > 0)
        .or_internal("骰面数量缺失")?;
    let n = random::below(c.s, "dice", group, faces as usize)? as i64 + 1;
    crate::rlv2::scene::mission::roll(c.s, n)?;
    let def = module
        .records("DiceEvents")
        .filter_map(|v| v.table("Value"))
        .filter(|v| v.str("DiceGroupId") == Some(group) && v.i64_or_zero("DicePointMax") >= n)
        .min_by_key(|v| v.i64_or_zero("DicePointMax"))
        .or_internal("骰面缺少对应事件")?;
    let mut result = json!({"diceRoll":n,"diceEventId":def.nonempty_str("DiceEventId").or_internal("缺少骰子事件编号")?,"diceRuleGroupId":group});
    let grade = def.i64_or_zero("DiceResultClass");
    if sanity && grade < 2 {
        let mutations = key_values(c.detail.list("CharBuffData"))
            .map(|(k, _)| k)
            .filter(|k| k.contains("_mutation_"))
            .collect::<Vec<_>>();
        let mut available =
            c.s.object_keys(&["rlv2", "current", "troop", "chars"])
                .unwrap_or_default();
        available.sort();
        let mut chars = Vec::new();
        for _ in 0..(2 - grade) {
            if available.is_empty() {
                break;
            }
            let pick = random::below(c.s, "dice", "mutation/target", available.len())?;
            chars.push(available.remove(pick));
        }
        if !chars.is_empty() {
            let m = mutations[random::below(c.s, "dice", "mutation", mutations.len())?];
            result["mutation"] = json!({"id":m,"chars":chars});
        }
    } else if sanity && grade == 4 {
        let pool = key_values(c.detail.list("SquadBuffData"))
            .map(|(id, _)| id)
            .filter(|id| id.contains("_virtue_"))
            .collect::<Vec<_>>();
        let virtue = pool[random::below(c.s, "dice", "virtue", pool.len())?];
        result["virtue"] = json!([virtue]);
    }
    Ok((result, def.native_bool("CanReroll") == Some(true)))
}
pub fn dice_choice(
    s: &mut PlayerState,
    p: &crate::Context<'_>,
    now: i64,
    choice: &str,
) -> RuleResult<Vec<Value>> {
    let (id, mut content) = event::front(s, event::Kind::Dice)?;
    let dice = &mut content["dice"];
    let result = dice["result"].take();
    let group = result
        .field_str("diceRuleGroupId")
        .or_internal("检定组缺失")?;
    let mut pushes = vec![];
    match choice {
        "REROLL" => {
            let remaining = dice["rerollCount"].i64_or_zero();
            RuleError::reject_if(remaining <= 0, "无法继续重掷")?;
            change(
                s,
                &["rlv2", "current", "module", "dice", "count"],
                -1,
                i64::MAX,
            )?;
            effect::on_dice(s, p, now, &mut pushes)?;
            let mut ctx = ActionContext::new(s, p, now)?;
            let (next, _) = roll(&mut ctx, group, dice["_isSancheck"] == true)?;
            let mut history = dice["_history"].as_array().cloned().unwrap_or_default();
            history.push(result);
            dice["_history"] = json!(history);
            dice["result"] = next;
            dice["rerollCount"] = json!(remaining - 1);
            event::update(s, &id, content)?;
        }
        "LEAVE" => {
            event::consume(s, &id)?;
            for target in result["mutation"]["chars"]
                .array_items()
                .filter_map(Value::as_str)
            {
                let path = ["rlv2", "current", "troop", "chars", target, "charBuff"];
                let mut buffs = s
                    .get(&path)
                    .and_then(|v| v.as_array().cloned())
                    .unwrap_or_default();
                buffs.push(result["mutation"]["id"].clone());
                s.set_value(&path, json!(buffs))?;
            }
            for virtue in result["virtue"].array_items().filter_map(Value::as_str) {
                let path = ["rlv2", "current", "buff", "squadBuff"];
                let mut buffs = s
                    .get(&path)
                    .and_then(|v| v.as_array().cloned())
                    .unwrap_or_default();
                buffs.push(json!(virtue));
                s.set_value(&path, json!(buffs))?;
                effect::acquire(s, p, now, "SquadBuffData", virtue, &mut pushes)?;
            }
            for reward in result["reward"].array_items() {
                let item = reward.field_str("id").or_internal("检定奖励异常")?;
                resource::grant(
                    s,
                    p,
                    now,
                    item,
                    reward["count"].i64_or_zero(),
                    "dice",
                    &mut pushes,
                )?;
            }
            if group == "rogue_2_dicegroup_5" {
                shop::finish_dice_refresh(s, p, result["diceRoll"].i64_or_zero())?;
            }
        }
        _ => return Err(RuleError::bad_request("无效检定操作")),
    }
    Ok(pushes)
}
