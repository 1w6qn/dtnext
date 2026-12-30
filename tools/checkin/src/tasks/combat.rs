use super::{battle, growth, Context};
use crate::{data::table, protocol};
use anyhow::{bail, ensure, Context as _, Result};
use serde_json::{json, Value};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    env,
};

fn number(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn entries(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}
fn budget(value: &Value) -> i64 {
    if *value == true {
        i64::MAX
    } else {
        number(value).max(0)
    }
}

fn claim_break(ctx: &mut Context, stage: &str) -> Result<()> {
    let instance = &ctx.data["campaignsV2"]["instances"][stage];
    let max = number(&instance["maxKills"]);
    let indices: Vec<_> = [100, 200, 250, 300, 325, 350, 375, 400]
        .iter()
        .enumerate()
        .filter(|(i, n)| max >= **n && number(&instance["rewardStatus"][*i]) == 0)
        .map(|(i, _)| i)
        .collect();
    if !indices.is_empty() {
        ctx.post(
            "/campaignV2/getBreakReward",
            json!({"stageId":stage,"indexList":indices}),
        )?;
        ctx.detail(format!("{stage} 领取 {} 档剿灭突破奖励", indices.len()));
    }
    Ok(())
}

fn sweepable(c: &Value, stage: &str) -> bool {
    let record = number(&c["sweepMaxKills"][stage]);
    record > 0 && record.max(number(&c["instances"][stage]["maxKills"])) >= 400
}

fn record(ctx: &mut Context, stage: &str, times: i64, items: &[Value]) {
    let mut drops = Vec::new();
    for item in items {
        if let (Some(id), Some(count)) = (item["id"].as_str(), item["count"].as_i64()) {
            if count > 0 {
                drops.push(json!({"stageId":stage,"itemId":id,"count":count}));
            }
        }
    }
    if !ctx.metrics["drops"].is_array() {
        ctx.metrics["drops"] = json!([]);
    }
    ctx.metrics["drops"].as_array_mut().unwrap().extend(drops);
    let n = number(&ctx.metrics["battles"]) + times;
    ctx.metrics["battles"] = json!(n);
    let text = items
        .iter()
        .filter_map(|i| Some(format!("{} × {}", i["id"].as_str()?, i["count"].as_i64()?)))
        .collect::<Vec<_>>()
        .join("、");
    if !text.is_empty() {
        ctx.detail(format!("{stage} 获得 {text}"));
    }
}

pub(crate) fn campaign(ctx: &mut Context) -> Result<String> {
    let c = ctx.data["campaignsV2"].clone();
    if !c.is_object() {
        return Ok("没有剿灭数据".into());
    }
    let rotate = c["open"]["rotate"].as_str().unwrap_or_default();
    let stages = table("stages")?;
    let cost = |id: &str| stages[id][2].as_i64().filter(|n| *n > 0).unwrap_or(25);
    if !rotate.is_empty() {
        claim_break(ctx, rotate)?;
    }
    for (id, state) in entries(&c["missions"]) {
        if *state == 1 {
            ctx.post("/campaignV2/getExMissionReward", json!({"id":id}))?;
            ctx.detail(format!("领取剿灭委托 {id}"));
        }
    }
    if number(&c["campaignCurrentFee"]) >= number(&c["campaignTotalFee"]) {
        return Ok("本周剿灭进度已满".into());
    }
    let mut options = Vec::new();
    if !rotate.is_empty() && sweepable(&c, rotate) {
        options.push(rotate);
    } else {
        if !rotate.is_empty()
            && ctx.config["campaign"]["firstClear"] == true
            && number(&ctx.data["status"]["ap"]) >= cost(rotate)
        {
            if ctx.dry {
                battle::preview(ctx, "campaign", rotate)?;
                return Ok(format!("演练补打轮换剿灭 {rotate}，需有可用录像"));
            }
            match battle::replay(ctx, "campaign", rotate, 1) {
                Ok(r) => {
                    record(ctx, rotate, 1, list(&r["rewards"]));
                    return Ok(format!("已补打 {rotate}"));
                }
                Err(e) if e.to_string().contains("录像") => {
                    ctx.detail(format!("未补打 {rotate}，{e}"))
                }
                Err(e) => return Err(e),
            }
        }
        for id in list(&c["open"]["permanent"])
            .iter()
            .filter_map(Value::as_str)
        {
            if id != rotate && sweepable(&c, id) && !options.contains(&id) {
                options.push(id);
            }
        }
        options.sort_by_key(|&id| {
            (
                ["camp_03", "camp_02", "camp_01"]
                    .iter()
                    .position(|&s| s == id)
                    .unwrap_or(3),
                cost(id),
                id,
            )
        });
    }
    if options.is_empty() {
        return Ok("没有达到 400 杀且有扫荡记录的关卡".into());
    }
    for stage in options {
        if stage != rotate {
            claim_break(ctx, stage)?;
        }
        if number(&ctx.data["status"]["ap"]) < cost(stage) {
            return Ok("理智不足，跳过剿灭扫荡".into());
        }
        let agent = entries(&ctx.data["consumable"]["EXTERMINATION_AGENT"])
            .find(|(_, v)| number(&v["count"]) > 0)
            .and_then(|(id, _)| id.parse::<i64>().ok());
        let Some(inst) = agent else {
            return Ok("没有剿灭代理卡".into());
        };
        if ctx.dry {
            return Ok(format!(
                "演练扫荡 {stage}，预计消耗 {} 理智和 1 张代理卡",
                cost(stage)
            ));
        }
        match ctx.post(
            "/campaignV2/battleSweep",
            json!({"stageId":stage,"itemId":"EXTERMINATION_AGENT","instId":inst}),
        ) {
            Ok(response) => {
                record(
                    ctx,
                    stage,
                    1,
                    list(
                        response
                            .get("diamondMaterialRewards")
                            .unwrap_or(&response["rewards"]),
                    ),
                );
                return Ok(format!("已扫荡 {stage}"));
            }
            Err(e)
                if stage != rotate
                    && (e.to_string().contains("业务失败") || e.to_string().contains("HTTP 4")) =>
            {
                ctx.detail(format!("{stage} 扫荡被拒绝，{e}"));
            }
            Err(e) => return Err(e),
        }
    }
    bail!("常驻剿灭扫荡均被拒绝")
}

struct Potion {
    id: String,
    instance: i64,
    expires: i64,
    count: i64,
    ap: i64,
}

fn potions(ctx: &Context) -> Result<Vec<Potion>> {
    let mut potions = Vec::new();
    for (id, prop) in entries(&table("item_table")?["apSupplies"]) {
        let ap = number(&prop["ap"]);
        for (instance, value) in entries(&ctx.data["consumable"][id]) {
            let ts = number(&value["ts"]);
            let count = number(&value["count"]);
            if count > 0 && ap > 0 && (ts <= 0 || ts > ctx.now()) {
                potions.push(Potion {
                    id: id.clone(),
                    instance: instance.parse()?,
                    expires: if ts > 0 { ts } else { i64::MAX },
                    count,
                    ap,
                });
            }
        }
    }
    potions.sort_by_key(|p| (p.expires, p.ap, p.instance));
    Ok(potions)
}

fn restored_ap(ctx: &mut Context, before: i64, amount: i64) -> Result<i64> {
    if ctx.dry {
        return Ok(before + amount);
    }
    if number(&ctx.data["status"]["ap"]) <= before {
        ctx.sync()?;
    }
    let after = number(&ctx.data["status"]["ap"]);
    ensure!(
        after > before,
        "理智恢复请求后没有确认到理智增加，停止继续使用道具或兑换源石"
    );
    Ok(after)
}

fn drop_ranks(targets: &BTreeMap<String, i64>) -> Result<BTreeMap<String, BTreeMap<String, u8>>> {
    let mut ranks = BTreeMap::new();
    let mut add = |id: &str, item: &str, occ: &Value| {
        let rank = match occ.as_str() {
            Some("ALWAYS") => 5,
            Some("USUAL") => 4,
            Some("ALMOST") => 3,
            Some("OFTEN") => 2,
            Some("SOMETIMES") => 1,
            _ => 0,
        };
        if rank > 0 {
            ranks
                .entry(id.to_owned())
                .or_insert_with(BTreeMap::new)
                .insert(item.to_owned(), rank);
        }
    };
    let items = &table("item_table")?["items"];
    for id in targets.keys() {
        for d in list(&items[id]["stageDropList"]) {
            if let Some(stage) = d["stageId"].as_str() {
                add(stage, id, &d["occPer"]);
            }
        }
    }
    for (stage, items) in entries(table("stage-drops")?) {
        for id in targets.keys() {
            add(stage, id, &items[id]);
        }
    }
    Ok(ranks)
}

pub(crate) fn sanity(ctx: &mut Context) -> Result<String> {
    let plan = ctx.plan.clone();
    let mut targets = BTreeMap::<String, i64>::new();
    for v in list(&plan["stockTarget"]) {
        let item = v["itemId"].as_str().context("库存目标缺少 itemId")?;
        let n = v["count"].as_i64().context("库存目标缺少数量")?;
        let current = targets.entry(item.into()).or_default();
        *current = (*current).max(n);
    }
    let ranks = drop_ranks(&targets)?;
    let table = table("stages")?;
    let cost = |id: &str| number(&table[id][2]);
    let mut stages = Vec::new();
    for stage in list(&plan["stages"]) {
        let id = stage
            .as_str()
            .context("battlePlan.stages 必须是关卡 ID 数组")?;
        if stages.contains(&id) {
            continue;
        }
        if cost(id) > 0 && growth::available(ctx, id)? {
            stages.push(id);
        } else {
            ctx.detail(format!("跳过 {id}，当前未开放、无有效消耗或缺少代理录像"));
        }
    }
    if stages.is_empty() && !targets.is_empty() {
        for id in ranks.keys() {
            if cost(id) > 0 && growth::available(ctx, id)? {
                stages.push(id.as_str());
            }
        }
        stages.sort_by_key(|&id| {
            (
                Reverse(ranks[id].values().copied().max().unwrap_or_default()),
                cost(id),
                id,
            )
        });
        ctx.detail(format!("按库存缺口选择 {} 个可代理关卡", stages.len()));
    }
    if stages.is_empty() {
        return Ok("没有开放且可代理的目标关卡".into());
    }
    let mut ap = number(&ctx.data["status"]["ap"]);
    let reserve = number(&plan["retainAp"]).max(0);
    let limit = plan["maxTimesPerStage"]
        .as_i64()
        .filter(|n| *n > 0)
        .unwrap_or(i64::MAX);
    let mut potion_budget = budget(&plan["useSanityPotion"]);
    let mut stones = budget(&plan["useOriginium"])
        .min(number(&ctx.data["status"]["androidDiamond"]))
        .min(number(&ctx.data["status"]["buyApRemainTimes"]));
    let mut potions = potions(ctx)?;
    let mut used = BTreeMap::<&str, i64>::new();
    let mut failed = BTreeSet::new();
    let (mut battles, mut cost_total, mut drugs, mut purchases) = (0, 0, 0, 0);
    for step in 0..200 {
        ctx.checkpoint()?;
        let pending: Vec<_> = targets
            .iter()
            .filter(|(id, n)| number(&ctx.data["inventory"][*id]) < **n)
            .map(|(id, _)| id)
            .collect();
        if !targets.is_empty() && pending.is_empty() {
            ctx.detail("库存目标已达成");
            break;
        }
        let funds = (ap - reserve).max(0);
        let candidates = stages
            .iter()
            .copied()
            .filter(|id| !failed.contains(id) && used.get(id).copied().unwrap_or(0) < limit);
        let cheapest = candidates.clone().map(cost).min().unwrap_or_default();
        let next = candidates
            .enumerate()
            .map(|(i, id)| {
                let hit = ranks
                    .get(id)
                    .map(|items| {
                        pending
                            .iter()
                            .filter(|target| items.contains_key(**target))
                            .count()
                    })
                    .unwrap_or(0);
                (id, (cost(id) <= funds, hit, Reverse(i)))
            })
            .max_by_key(|(_, rank)| *rank);
        let Some((id, rank)) = next else {
            break;
        };
        let price = cost(id);
        if rank.0 {
            let previous = used.get(id).copied().unwrap_or_default();
            let times = (funds / price).min(10).min(limit - previous);
            if ctx.dry {
                battle::preview(ctx, "quest", id)?;
            } else {
                let response = match battle::replay(ctx, "quest", id, times) {
                    Ok(r) => r,
                    Err(e)
                        if table[id][3] == "DAILY"
                            && (e.to_string().contains("业务失败")
                                || e.to_string().contains("HTTP 4")) =>
                    {
                        failed.insert(id);
                        ctx.detail(format!("资源关 {id} 被拒绝，本轮跳过（{e}）"));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let items: Vec<_> = list(&response["rewards"])
                    .iter()
                    .chain(list(&response["firstRewards"]))
                    .cloned()
                    .collect();
                record(ctx, id, times, &items);
                if plan["uploadDrops"] == true
                    || env::var("CHECKIN_UPLOAD_DROPS").as_deref() == Ok("1")
                {
                    if let Err(e) = upload_drops(
                        ctx,
                        id,
                        times,
                        &items,
                        list(&response["furnitureRewards"]).len(),
                    ) {
                        ctx.detail(format!("掉落上报失败，{e}"));
                    }
                }
            }
            ctx.detail(format!("{id} × {times}，消耗 {} 理智", price * times));
            ap = (ap - price * times).min(if ctx.dry {
                i64::MAX
            } else {
                number(&ctx.data["status"]["ap"])
            });
            cost_total += price * times;
            battles += times;
            used.insert(id, previous + times);
        } else if let Some(p) = potions.iter_mut().find(|p| {
            p.count > 0 && potion_budget > 0 && (ap + p.ap).saturating_sub(reserve) >= cheapest
        }) {
            ctx.post(
                "/user/useItem",
                json!({"itemId":p.id,"cnt":1,"instId":p.instance}),
            )?;
            ctx.detail(format!("使用 {}，预计恢复 {} 理智", p.id, p.ap));
            p.count -= 1;
            potion_budget -= 1;
            drugs += 1;
            ap = restored_ap(ctx, ap, p.ap)?;
        } else if stones > 0 && (ap + 135).saturating_sub(reserve) >= cheapest {
            ctx.post("/user/buyAp", json!({}))?;
            ctx.detail("兑换 1 枚源石补充理智");
            ap = restored_ap(ctx, ap, 135)?;
            purchases += 1;
            stones -= 1;
        } else {
            break;
        }
        if step == 199 {
            ctx.detail("已达到单轮 200 步限制");
        }
    }
    ctx.metrics["apUsed"] = json!(cost_total);
    ctx.metrics["potionsUsed"] = json!(drugs);
    ctx.metrics["stonesUsed"] = json!(purchases);
    ctx.metrics["battles"] = json!(battles);
    Ok(format!(
        "{}作战 {battles} 次，消耗 {cost_total} 理智、{drugs} 份理智药、{purchases} 枚源石",
        if ctx.dry { "预计" } else { "" }
    ))
}

fn upload_drops(
    ctx: &mut Context,
    stage: &str,
    times: i64,
    items: &[Value],
    furniture: usize,
) -> Result<()> {
    if ctx.dry || stage.starts_with("camp_") {
        return Ok(());
    }
    let categories = &table("drops")?[stage];
    let mut drops = Vec::new();
    for item in items {
        let Some(id) = item["id"].as_str() else {
            continue;
        };
        let Some(kind @ ("NORMAL" | "SPECIAL" | "EXTRA")) = categories[id].as_str() else {
            continue;
        };
        if number(&item["count"]) > 0 {
            drops.push(
                json!({"dropType":format!("{kind}_DROP"),"itemId":id,"quantity":item["count"]}),
            );
        }
    }
    if furniture > 0 {
        drops.push(json!({"dropType":"FURNITURE","itemId":"furni","quantity":furniture}));
    }
    if drops.is_empty() {
        return Ok(());
    }
    let server = match ctx.region.as_str() {
        "en" => "US",
        "jp" => "JP",
        "kr" => "KR",
        _ => "CN",
    };
    let version =
        env::var("CHECKIN_REPORT_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into());
    let mut body = json!({"server":server,"stageId":stage,"source":"DoctorateNext","version":version,"drops":drops});
    if times > 1 {
        body["times"] = json!(times);
    }
    let endpoint = env::var("PENGUIN_ENDPOINT")
        .unwrap_or_else(|_| "https://penguin-stats.io/PenguinStats/api/v2/report".into());
    let mut request = protocol::client()?
        .post(endpoint)
        .header("User-Agent", format!("DoctorateNext/{version}"))
        .header(
            "X-Penguin-Idempotency-Key",
            format!("{:032x}", rand::random::<u128>()),
        )
        .json(&body);
    if let Some(id) = ctx.state["penguinId"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| env::var("CHECKIN_PENGUIN_ID").ok())
    {
        request = request.header("Authorization", format!("PenguinID {id}"));
    }
    let response = protocol::send(request, "企鹅物流")?;
    ensure!(
        response.status().is_success(),
        "企鹅物流 HTTP {}",
        response.status()
    );
    if let Some(id) = response.headers().get("x-penguin-set-penguinid") {
        ctx.state["penguinId"] = json!(id.to_str()?);
    }
    ctx.detail(format!("{stage} 的 {} 项掉落已上报企鹅物流", drops.len()));
    Ok(())
}
