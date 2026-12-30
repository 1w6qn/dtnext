use super::{array, number, present, rows, server_error, text, Context};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::HashSet;

const MAX_CLUE_SENDS: usize = 10;

fn meeting(ctx: &Context) -> &Value {
    rows(&ctx.data["building"]["rooms"]["MEETING"])
        .next()
        .map_or(&Value::Null, |(_, room)| room)
}

fn stock(room: &Value) -> impl Iterator<Item = &Value> {
    array(&room["ownStock"])
        .iter()
        .chain(array(&room["receiveStock"]))
}

fn on_board(room: &Value) -> HashSet<&str> {
    rows(&room["board"])
        .filter_map(|(_, id)| id.as_str())
        .collect()
}

fn receive(ctx: &mut Context) -> Result<()> {
    // receiveStock 是已经入库的线索，只有线索盒中的条目可以收取。
    let response = match ctx.post("/building/getClueBox", json!({})) {
        Ok(response) => response,
        Err(e) => {
            ctx.detail(format!("读取线索盒失败，跳过收取（{e}）"));
            return Ok(());
        }
    };
    let pending: Vec<_> = array(&response["box"])
        .iter()
        .filter_map(|c| c["id"].as_str())
        .filter(|id| !id.is_empty())
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let path = "/building/receiveClueToStock";
    let mut received = 0;
    let mut expired = 0;
    if ctx.post(path, json!({"clues": pending})).is_ok() {
        received = pending.len();
    } else {
        for id in pending {
            match ctx.post(path, json!({"clues": [id]})) {
                Ok(_) => received += 1,
                Err(e) if server_error(&e, "5751", "clue not found") => expired += 1,
                Err(e) => return Err(e),
            }
        }
    }
    if received > 0 {
        ctx.detail(format!("收取 {received} 条好友线索"));
    }
    if expired > 0 {
        ctx.detail(format!("跳过 {expired} 条已失效的好友线索"));
    }
    Ok(())
}

fn place(ctx: &mut Context) -> Result<()> {
    let room = meeting(ctx);
    let mut seen = on_board(room);
    let before = rows(&room["board"]).count();
    let waiting: Vec<_> = stock(room)
        .filter_map(|clue| {
            let id = clue["id"].as_str()?;
            let kind = clue["type"].as_str()?;
            if id.is_empty()
                || kind.is_empty()
                || room["board"].get(kind).is_some()
                || !seen.insert(id)
            {
                return None;
            }
            Some((kind.to_owned(), id.to_owned()))
        })
        .collect();
    if waiting.is_empty() {
        return Ok(());
    }
    if let Err(e) = ctx.post("/building/putClueToTheBoardAuto", json!({})) {
        ctx.detail(format!("快捷置入失败，改为逐条上板（{e}）"));
        let mut placed: HashSet<_> = rows(&meeting(ctx)["board"])
            .map(|(kind, _)| kind.to_owned())
            .collect();
        for (kind, id) in waiting {
            if placed.contains(&kind) {
                continue;
            }
            match ctx.post("/building/putClueToTheBoard", json!({"clueId": id})) {
                Ok(_) => {
                    placed.insert(kind);
                }
                Err(e) if server_error(&e, "5751", "clue not found") => {
                    ctx.detail("线索已失效，跳过上板");
                }
                Err(e) => return Err(e),
            }
        }
    }
    let added = rows(&meeting(ctx)["board"]).count().saturating_sub(before);
    if added > 0 {
        ctx.detail(format!("放置 {added} 条线索上板"));
    }
    Ok(())
}

fn ready(room: &Value, now: i64) -> bool {
    rows(&room["board"]).count() == 7
        && on_board(room).len() == 7
        && rows(&room["board"]).all(|(kind, id)| {
            !text(id).is_empty()
                && stock(room).any(|clue| {
                    clue["id"] == *id
                        && clue["type"] == kind
                        && clue["inUse"] == 1
                        && (clue.get("ts").is_none() || number(&clue["ts"]) > now)
                })
        })
}

fn settle_share(ctx: &mut Context) -> bool {
    let before = number(&ctx.data["status"]["socialPoint"]);
    match ctx.post("/building/getInfoShareReward", json!({})) {
        Ok(_) => {
            let gained = number(&ctx.data["status"]["socialPoint"]) - before;
            if gained > 0 {
                ctx.detail(format!("情报分享 +{gained} 信用"));
            }
            true
        }
        Err(e) => {
            if !server_error(&e, "5614", "no info share reward") {
                ctx.detail(format!("领取情报分享奖励失败（{e}）"));
            }
            false
        }
    }
}

fn share(ctx: &mut Context) -> Result<()> {
    let previous = &meeting(ctx)["infoShare"];
    let end = number(&previous["ts"]);
    if end > ctx.now() {
        settle_share(ctx);
        return Ok(());
    }
    if number(&previous["reward"]) > 0
        && (end <= 0 || !settle_share(ctx) || meeting(ctx)["infoShare"]["reward"] != 0)
    {
        ctx.detail("上一轮交流尚未确认结算，暂缓开启");
        return Ok(());
    }
    let now = ctx.now();
    let room = meeting(ctx);
    if number(&room["infoShare"]["ts"]) <= now && ready(room, now) {
        ctx.post("/building/startInfoShare", json!({}))?;
        if number(&meeting(ctx)["infoShare"]["ts"]) > now {
            ctx.detail("开启线索交流");
            settle_share(ctx);
        } else {
            ctx.detail("未确认线索交流已开启，本轮不重复尝试");
        }
    }
    Ok(())
}

fn send_surplus(ctx: &mut Context, friends: &[&str]) {
    let room = meeting(ctx);
    let mut kept = HashSet::new();
    let mut seen = on_board(room);
    let surplus: Vec<_> = array(&room["ownStock"])
        .iter()
        .filter_map(|clue| {
            let id = clue["id"].as_str()?;
            let kind = clue["type"].as_str()?;
            if id.is_empty() || kind.is_empty() || !seen.insert(id) || kept.insert(kind) {
                return None;
            }
            Some(id.to_owned())
        })
        .collect();
    if surplus.is_empty() {
        return;
    }
    // 快捷接口不接受数量参数，超过单轮限额时只能逐条赠送。
    if surplus.len() <= MAX_CLUE_SENDS {
        match ctx.post("/building/sendClueAuto", json!({})) {
            Ok(response) => {
                let count = number(&response["count"]);
                let credit = number(&response["soptAdd"]);
                if count > 0 {
                    ctx.detail(format!("赠送 {count} 条重复线索，获得 {credit} 信用"));
                }
                return;
            }
            Err(e) => ctx.detail(format!("快捷传递失败，改为逐条赠送（{e}）")),
        }
    }
    let mut sent = 0;
    for id in surplus {
        if sent >= MAX_CLUE_SENDS || friends.is_empty() {
            break;
        }
        let body = json!({"clueId": id, "friendId": friends[sent % friends.len()]});
        match ctx.post("/building/sendClue", body) {
            Ok(_) => sent += 1,
            Err(e) if server_error(&e, "5751", "clue not found") => continue,
            Err(e) => {
                ctx.detail(format!("赠送线索失败，停止赠送（{e}）"));
                break;
            }
        }
    }
    if sent > 0 {
        ctx.detail(format!("赠送 {sent} 条重复线索"));
    }
}

pub(crate) fn social(ctx: &mut Context) -> Result<String> {
    if ctx.config["enableSocial"] == false {
        return Ok("社交与线索已关闭".into());
    }
    let room = meeting(ctx);
    if room.is_null() {
        return Ok("没有会客室数据，跳过".into());
    }
    if ctx.dry {
        return Ok("[演练] 未执行社交请求".into());
    }
    let before = number(&ctx.data["status"]["socialPoint"]);
    let board_sp = number(&room["messageLeave"]["sp"]["lastWeek"]);
    let daily = present(&room["socialReward"]["daily"]);
    let search = present(&room["socialReward"]["search"]);
    if present(&room["dailyReward"]) {
        ctx.post("/building/getDailyClue", json!({}))?;
        ctx.detail("领取每日线索");
    }
    for (available, kind, name) in [(daily, 0, "交流"), (search, 1, "搜寻")] {
        if available {
            ctx.post("/building/getMeetingroomReward", json!({"type": [kind]}))?;
            ctx.detail(format!("领取会客室{name}奖励"));
        }
    }
    receive(ctx)?;
    place(ctx)?;
    share(ctx)?;
    let response = ctx.post("/building/getClueFriendList", json!({}))?;
    let friends: Vec<_> = array(&response["result"])
        .iter()
        .filter_map(|friend| friend["uid"].as_str())
        .filter(|uid| !uid.is_empty())
        .collect();
    send_surplus(ctx, &friends);
    let limit = ctx.config["social"]["visitFriends"].as_i64().unwrap_or(10);
    let mut visited = 0;
    for uid in friends {
        if visited >= limit {
            break;
        }
        match ctx.post("/building/visitBuilding", json!({"friendId": uid})) {
            Ok(_) => visited += 1,
            Err(e) => ctx.detail(format!("访问好友失败，继续下一位（{e}）")),
        }
    }
    if board_sp > 0 {
        match ctx.post("/building/confirmMessageBoardReward", json!({})) {
            Ok(_) => ctx.detail(format!("领取上周留言板信用 {board_sp}")),
            Err(e) => ctx.detail(format!("领取留言板信用失败（{e}）")),
        }
    }
    if present(&ctx.data["social"]["yesterdayReward"]["canReceive"]) {
        ctx.post("/social/receiveSocialPoint", json!({}))?;
        ctx.detail("领取昨日信用点");
    }
    let gained = number(&ctx.data["status"]["socialPoint"]) - before;
    Ok(format!("访问 {visited} 位好友，获得 {gained} 信用"))
}
