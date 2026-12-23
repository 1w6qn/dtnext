use super::*;
const BAG: &[&str] = &["rlv2", "current", "module", "copper", "bag"];
pub enum CopperCommand {
    Redraw { freeze_indexes: Vec<String> },
    ConfirmDraw,
    Change { index: String },
    Gild { choice: Option<String>, leave: bool },
}
#[derive(Default)]
pub struct CopperResult {
    pub copper: Vec<String>,
    pub divine_event_id: String,
    pub hit_reason: Map<String, Value>,
    pub exchange_info: Vec<Value>,
}
impl CopperResult {
    fn event(&self) -> Value {
        json!({"drawCopper":{"copper":self.copper,"divineEventId":self.divine_event_id,"hitReason":self.hit_reason,"exchangeInfo":self.exchange_info}})
    }
}
fn entry(id: &str, now: i64) -> Value {
    json!({"id":id,"isDrawn":false,"layer":0,"countDown":0,"ts":now})
}
pub(super) fn add(c: &mut ActionContext<'_, '_>, id: &str) -> RuleResult {
    let module = c.modules()?.table("Copper").or_internal("缺少通宝模块")?;
    let coin = module
        .records("ChangeCopperMap")
        .find(|v| v.str("Key") == Some(id))
        .and_then(|v| v.str("Value"))
        .unwrap_or(id);
    module
        .dict_record("CopperData", coin)
        .or_internal("缺少通宝定义")?;
    let key = resource::next_instance(c.s, "c")?;
    resource::record_item(c.s, "copperList", coin)?;
    c.s.set_value(
        &["rlv2", "current", "module", "copper", "bag", &key],
        entry(coin, c.now),
    )?;
    Ok(())
}
fn draw(c: &mut ActionContext<'_, '_>, frozen: &[String]) -> RuleResult<CopperResult> {
    let m = c.modules()?.table("Copper").or_internal("缺少通宝模块")?;
    let constants = m.table("ModuleConsts").or_internal("缺少通宝常量")?;
    let mut bag = c.s.get(BAG).or_internal("钱盒缺失")?;
    let mut keys = bag
        .object_entries()
        .map(|(k, _)| k.clone())
        .collect::<Vec<_>>();
    keys.sort();
    let count = (3 + ext::ext_get_i64(c.s, &["rlv2", "run", "drawExtra"]).unwrap_or(0)).clamp(
        constants.i64_or_zero("CopperDrawMinNum"),
        constants.i64_or_zero("CopperDrawMaxNum"),
    ) as usize;
    let mut result = CopperResult::default();
    for key in frozen {
        let i = keys
            .iter()
            .position(|k| k == key && bag[k]["isDrawn"] == true)
            .or_bad_request("留钱目标无效")?;
        result.copper.push(keys.remove(i));
        result.hit_reason.insert(key.clone(), json!(2));
    }
    for k in &keys {
        bag[k]["isDrawn"] = json!(false);
    }
    while result.copper.len() < count && !keys.is_empty() {
        let ix = random::below(c.s, "mechanism", "copper/draw", keys.len())?;
        let key = keys.remove(ix);
        bag[&key]["isDrawn"] = json!(true);
        let next = bag[&key]["layer"].i64_or_zero() + 1;
        bag[&key]["layer"] = json!(next);
        result.hit_reason.insert(
            key.clone(),
            json!(if result.copper.len() >= 3 { 1 } else { 0 }),
        );
        result.copper.push(key);
    }
    let levels = result
        .copper
        .iter()
        .filter_map(|k| {
            m.dict_record("CopperData", bag[k]["id"].str_or_empty())
                .map(|v| v.i64_or_zero("LuckyLevel"))
        })
        .collect::<Vec<_>>();
    let kind = if levels.len() >= 3 && levels.iter().all(|v| *v == levels[0]) {
        levels[0]
    } else {
        0
    };
    let row = key_values(m.list("CopperDivineData")).find(|(_, r)| {
        r.str("GroupId") == Some("rogue_5_nextlevel_1") && r.i64_or_zero("ResultType") == kind
    });
    if let Some((id, _)) = row {
        result.divine_event_id = id.to_owned();
    }
    c.s.set_value(BAG, bag)?;
    crate::rlv2::runtime::count(c.s, "freezeCopper", frozen.len() as i64)?;
    let path = ["rlv2", "run", "copperDraws"];
    let old = ext::ext_get_i64(c.s, &path).unwrap_or(0);
    ext::ext_set_i64(c.s, &path, old + 1)?;
    Ok(result)
}
pub(super) fn enter(c: &mut ActionContext<'_, '_>) -> RuleResult {
    if c.s.object_len(BAG).unwrap_or_default() == 0 {
        return Ok(());
    }
    let drawn = draw(c, &[])?;
    event::insert(c.s, None, event::Kind::DrawCopper, drawn.event())?;
    Ok(())
}
pub fn copper_command(
    s: &mut PlayerState,
    p: &crate::Context<'_>,
    now: i64,
    op: &CopperCommand,
) -> RuleResult<CopperResult> {
    let mut c = ActionContext::new(s, p, now)?;
    let m = c
        .modules()?
        .table("Copper")
        .or_bad_request("当前主题没有通宝")?;
    match op {
        CopperCommand::ConfirmDraw => {
            let (id, _) = event::front(s, event::Kind::DrawCopper)?;
            event::consume(s, &id)?;
        }
        CopperCommand::Redraw { freeze_indexes } => {
            let (id, _) = event::front(c.s, event::Kind::DrawCopper)?;
            if !freeze_indexes.is_empty() {
                let constants = m.table("ModuleConsts").or_internal("缺少留钱配置")?;
                let cost = constants
                    .list("CopperDrawFreezeCostCount")
                    .and_then(|v| v.i64(freeze_indexes.len() - 1))
                    .or_bad_request("留钱数量超限")?;
                resource::pay(
                    c.s,
                    p,
                    constants
                        .str("CopperDrawFreezeCostItemId")
                        .or_internal("缺少留钱货币")?,
                    cost,
                )?;
            }
            let cost =
                c.s.get_i64_or_zero(&["rlv2", "current", "module", "copper", "redrawCost"]);
            if cost > 0 {
                let kit = c
                    .detail
                    .table("GameConst")
                    .and_then(|r| r.str("DivinationKitItemId"))
                    .or_internal("缺少投钱消耗")?;
                resource::pay(c.s, p, kit, cost)?;
            }
            let result = draw(&mut c, freeze_indexes)?;
            event::update(c.s, &id, result.event())?;
            return Ok(result);
        }
        CopperCommand::Change { index } => {
            let (id, offer) = event::front(s, event::Kind::ChangeCopper)?;
            if !index.is_empty() {
                let path = ["rlv2", "current", "module", "copper", "bag", index];
                s.get(&path).or_bad_request("被替换通宝不存在")?;
                let next = offer["changeCopper"]
                    .field_str("newCopper")
                    .or_internal("新通宝缺失")?;
                s.set_value(&path, entry(next, now))?;
            }
            event::consume(s, &id)?;
        }
        CopperCommand::Gild { choice, leave } => {
            let (id, offer) = event::front(s, event::Kind::GildCopper)?;
            if !*leave {
                let k = choice.as_deref().or_bad_request("缺少镀金目标")?;
                let path = ["rlv2", "current", "module", "copper", "bag", k, "id"];
                let old = s.get_str(&path).or_bad_request("未持有此通宝")?;
                let group = m
                    .dict_record("CopperData", &old)
                    .and_then(|r| r.nonempty_str("GroupId"))
                    .or_internal("通宝缺少组")?;
                let candidates = key_values(m.list("CopperData"))
                    .filter(|(_, r)| {
                        r.str("GroupId") == Some(group) && r.nonempty_str("GildTypeId").is_some()
                    })
                    .map(|(id, _)| id)
                    .collect::<Vec<_>>();
                let row = &offer["gildCopper"];
                if let Some(item) = row.field_str("priceId") {
                    resource::pay(s, p, item, row["cost"].i64_or_zero())?;
                }
                let new =
                    candidates[random::below(s, "mechanism", "copper/gild", candidates.len())?];
                s.set_value(&path, json!(new))?;
            }
            event::consume(s, &id)?;
        }
    }
    Ok(CopperResult::default())
}
