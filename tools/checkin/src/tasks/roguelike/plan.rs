use std::cmp::Reverse;

use serde_json::{json, Value};

use super::{
    id_string, ids, map, num, numeric, pairs, rows, text, truthy, Action, Play, Run, Stop,
    FORTRESS, MECHANIST,
};
use Action::Send;

pub(super) fn create(run: &Run, preset: Option<&str>) -> Action {
    let mode = run.play.server_mode(&run.cfg);
    let grade = num(&run.cfg["modeGrade"]);
    let mut difficulties: Vec<_> = rows(&run.theme["difficulties"])
        .iter()
        .filter(|item| !text(&item["mode"]).is_empty())
        .collect();
    if difficulties.iter().any(|d| d["mode"] == mode) {
        difficulties.retain(|d| d["mode"] == mode);
    }
    let picked = difficulties.into_iter().min_by_key(|d| {
        let n = num(&d["grade"]);
        (n > grade, n.abs_diff(grade))
    });
    let (mode, grade) = picked.map_or((mode, grade), |r| (text(&r["mode"]), num(&r["grade"])));
    Send(
        "/rlv2/createGame",
        json!({
            "theme": run.theme["id"], "mode": mode, "modeGrade": grade, "predefinedId": preset, "activityId": null,
        }),
    )
}

pub(super) fn finish_event() -> Action {
    Send("/rlv2/finishEvent", json!({}))
}

fn init_relic(content: &Value, run: &Run) -> Action {
    let items = &content["initRelic"]["items"];
    let find = |band: &str| {
        pairs(items)
            .find(|(_, item)| item["id"] == band)
            .map(|(key, _)| key)
    };
    let selected = if run.fortress {
        let Some(id) = find(FORTRESS) else {
            return Action::Halt(
                Stop::BandMissing,
                "开局分队中没有堡垒战术分队，无法按机械师方案开局".into(),
            );
        };
        Some(id)
    } else {
        let preferred = text(&run.cfg["band"]);
        let bands = rows(&run.theme["bands"]);
        let configured = if preferred.is_empty() {
            run.bands
                .iter()
                .filter(|&&id| bands.iter().any(|b| b["id"] == id))
                .find_map(|id| find(id))
        } else if bands.iter().any(|b| b["id"] == preferred) {
            find(preferred)
        } else {
            None
        };
        configured
            .or_else(|| bands.iter().find_map(|item| find(text(&item["id"]))))
            .or_else(|| {
                pairs(items)
                    .filter(|(_, item)| item.is_object())
                    .map(|(key, _)| key)
                    .min_by_key(|k| k.parse::<i64>().unwrap_or(i64::MAX))
            })
    };
    match selected {
        Some(id) => Send("/rlv2/chooseInitialRelic", json!({"select": id})),
        None => Action::stuck("开局分队事件缺少候选分队"),
    }
}

fn init_roles(content: &Value, run: &Run) -> Action {
    let options = &content["initRecruitSet"]["option"];
    if !options.is_array() {
        return Action::stuck("开局职业组事件缺少职业组列表");
    }
    let wanted = if run.fortress {
        "recruit_group_2"
    } else {
        text(&run.cfg["roles"]).trim()
    };
    let groups = rows(&run.theme["recruitGroups"]);
    let matched = groups
        .iter()
        .find(|g| g["id"] == wanted)
        .or_else(|| groups.iter().find(|g| g["name"] == wanted))
        .map(|g| text(&g["id"]));
    let select = matched
        .filter(|&id| ids(options).any(|v| v == id))
        .or_else(|| ids(options).find(|&id| id == wanted))
        .or_else(|| ids(options).next())
        .unwrap_or("");
    Send("/rlv2/chooseInitialRecruitSet", json!({"select": select}))
}

fn award_matches(keyword: &str, id: &str, description: &str) -> bool {
    match keyword {
        "scrap" => description.contains("加工品"),
        "hot_water" => description.contains("热水壶"),
        "hope" => description.contains("希望"),
        "shield" => description.contains("护盾"),
        "ingot" | "gold" => description.contains("源石锭"),
        "random" => {
            description.contains("问号")
                || description
                    .split_once("随机")
                    .is_some_and(|(_, s)| s.contains("收藏品"))
        }
        "relic" => description.contains("收藏品"),
        "key" => description.contains("钥匙"),
        "dice" => description.contains("掷骰") || description.contains("骰子"),
        "idea" => description.contains("构想") || description.contains("思绪"),
        "ticket" => description.contains("票券") || description.contains("招募券"),
        "life" => description.contains("目标生命"),
        _ => keyword == id,
    }
}

fn available(choices: &Value) -> impl Iterator<Item = &str> {
    pairs(choices)
        .filter(|(_, value)| truthy(value))
        .map(|(key, _)| key)
}

fn support(content: &Value, multi: bool, run: &mut Run) -> Action {
    let mut desired = Vec::new();
    if run.goal.is_some() {
        desired.push("scrap");
    }
    if run.goal.is_some() || run.play == Play::Collectible {
        if rows(&run.cfg["startAwards"]).is_empty() {
            desired.extend(["hot_water", "hope", "idea"]);
        } else {
            desired.extend(ids(&run.cfg["startAwards"]));
        }
    }
    let mut options = Vec::new();
    let default = &content["scene"]["choices"];
    let single = &content["initSupport"]["scene"]["choices"];
    let multiple = &content["initSupportMulti"]["scene"]["choices"];
    for choices in if multi {
        [multiple, default, single]
    } else {
        [default, single, multiple]
    } {
        options.extend(available(choices));
        if !options.is_empty() {
            break;
        }
    }
    let rewards = rows(&run.theme["startRewards"]);
    let selected = if desired.is_empty() {
        options.iter().copied().min()
    } else {
        desired.into_iter().find_map(|key| {
            let keyword = key.trim().to_lowercase();
            options.iter().copied().find(|&id| {
                let desc = rewards
                    .iter()
                    .find(|r| r["id"] == id)
                    .map(|r| format!("{} {}", text(&r["title"]), text(&r["description"])))
                    .unwrap_or_default();
                award_matches(&keyword, id, &desc)
            })
        })
    };
    let choice = if let Some(id) = selected {
        id
    } else if run.play == Play::Collectible {
        return Action::GiveUp("本次开局没有期望的行动奖励".into());
    } else if let Some(id) = options.into_iter().min_by_key(|&id| {
        let suffix = id.trim_start_matches(|c: char| !c.is_ascii_digit());
        let tail = suffix
            .rsplit(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap_or_default();
        (tail.parse::<i64>().unwrap_or(0), id)
    }) {
        run.notes
            .push(format!("开局行动奖励没有期望项，选择可用项 {id}"));
        id
    } else {
        return Action::stuck("开局行动奖励缺少可选项");
    };
    if let Some(reward) = rewards.iter().find(|r| r["id"] == choice) {
        run.notes.push(format!(
            "开局行动奖励选择 {}（{choice}）",
            text(&reward["title"])
        ));
    }
    Send("/rlv2/selectChoice", json!({"choice": choice}))
}

fn recruit(current: &Value, content: &Value, fortress: bool) -> Action {
    let tickets = &current["inventory"]["recruit"];
    let initial: Vec<_> = ids(&content["initRecruit"]["tickets"])
        .chain(
            rows(&current["player"]["pending"])
                .iter()
                .filter(|event| event["type"] == "GAME_INIT_RECRUIT")
                .flat_map(|event| ids(&event["content"]["initRecruit"]["tickets"])),
        )
        .collect();
    let key = if !initial.is_empty() {
        let id = initial.iter().copied().find(|&id| {
            tickets[id].is_null() || matches!(tickets[id]["state"].as_i64(), Some(0 | 1))
        });
        let Some(id) = id else { return finish_event() };
        id
    } else {
        let raw = if content["recruit"]["ticket"].is_null() {
            &content["tickets"]
        } else {
            &content["recruit"]["ticket"]
        };
        let id = raw
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| ids(raw).next())
            .or_else(|| {
                [1, 0].into_iter().find_map(|state| {
                    pairs(tickets)
                        .find(|(_, t)| t["state"] == state)
                        .map(|(id, _)| id)
                })
            });
        let Some(id) = id else {
            return Action::stuck("招募事件缺少招募券 ID");
        };
        id
    };
    let ticket = &tickets[key];
    if ticket["state"] == 0 || (ticket.is_null() && !initial.is_empty()) {
        return Send("/rlv2/activeRecruitTicket", json!({"id": key}));
    }
    if ticket["state"] != 1 {
        return Action::stuck(format!("招募券 {key} 缺失或已处理，无法继续"));
    }
    let candidates: Vec<_> = rows(&ticket["list"])
        .iter()
        .filter(|item| !item["instId"].is_null())
        .collect();
    let hope = &current["player"]["property"]["population"];
    let budget = match (numeric(&hope["max"]), numeric(&hope["cost"])) {
        (Some(max), Some(cost)) => (max - cost).max(0),
        _ => i64::MAX,
    };
    let pick = candidates
        .iter()
        .copied()
        .find(|c| {
            !initial.is_empty()
                && fortress
                && (c["charId"] == MECHANIST || c["instId"] == MECHANIST)
                && num(&c["population"]) <= budget
        })
        .or_else(|| {
            candidates
                .iter()
                .copied()
                .find(|c| num(&c["population"]) == 0)
        })
        .or_else(|| {
            candidates
                .into_iter()
                .find(|c| num(&c["population"]) <= budget)
        });
    match pick.and_then(|c| id_string(&c["instId"])) {
        Some(id) => Send(
            "/rlv2/recruitChar",
            json!({"ticketIndex": key, "optionId": id}),
        ),
        None => Send("/rlv2/stashRecruitTicket", json!({"index": key})),
    }
}

fn scene(content: &Value, run: &Run) -> Action {
    let scene = &content["scene"];
    let mut choices: Vec<_> = available(&scene["choices"]).collect();
    if choices.is_empty() {
        return finish_event();
    }
    choices.sort_unstable();
    let fast = run.cfg["strategy"] == "fast" || run.goal.is_some();
    let mut choice = if fast && choices.contains(&"choice_leave") {
        "choice_leave"
    } else {
        choices[0]
    };
    if run.play == Play::Collapse {
        if let Some((_, id)) = choices
            .iter()
            .copied()
            .filter_map(|id| {
                let meta = rows(&run.theme["collapseChoices"])
                    .iter()
                    .find(|m| m["id"] == id)?;
                let delta = num(&meta["delta"]);
                (delta > 0).then_some((Reverse(delta), id))
            })
            .min()
        {
            choice = id;
        }
    }
    if let Some(tried) = run
        .tried
        .get(text(&scene["id"]))
        .filter(|tried| tried.contains(choice))
    {
        if let Some(untried) = choices
            .into_iter()
            .filter(|&id| !tried.contains(id))
            .min_by_key(|&id| id != "choice_leave")
        {
            choice = untried;
        }
    }
    Send("/rlv2/selectChoice", json!({"choice": choice}))
}

fn battle_reward(content: &Value) -> Action {
    for group in rows(&content["battleReward"]["rewards"]) {
        if group["done"] == 1 {
            continue;
        }
        for item in rows(&group["items"]) {
            if text(&item["id"]).contains("_ticket_") {
                continue;
            }
            if let Some(sub) = numeric(&item["sub"]) {
                return Send(
                    "/rlv2/chooseBattleReward",
                    json!({"index": numeric(&group["index"]).unwrap_or(0), "sub": sub}),
                );
            }
        }
    }
    Send("/rlv2/finishBattleReward", json!({}))
}

fn shop(current: &Value, content: &Value, run: &Run) -> Action {
    let shop = content
        .get("battleShop")
        .filter(|s| !s.is_null())
        .or_else(|| content.get("shop").filter(|s| !s.is_null()))
        .unwrap_or(content);
    let bank = &shop["bank"];
    let gold = num(&current["player"]["property"]["gold"]);
    let reserve = num(&run.cfg["investReserveGold"]).max(0);
    if run.wants_bank()
        && current["game"]["mode"] != "MONTH_TEAM"
        && bank.is_object()
        && bank["open"] != false
        && bank["canPut"] != false
        && gold > reserve
    {
        Send("/rlv2/bankPut", json!({}))
    } else {
        Send(
            "/rlv2/shopAction",
            json!({"buy": [], "recycle": [], "leave": 1}),
        )
    }
}

pub(super) fn next(current: &Value, run: &mut Run) -> Action {
    let player = &current["player"];
    let pending = rows(&player["pending"]);
    if player["state"] == "END" || pending.iter().any(|event| event["type"] == "GAME_SETTLE") {
        return Send("/rlv2/gameSettle", json!({}));
    }
    let Some(event) = pending.first() else {
        return map::next(current, run);
    };
    let kind = text(&event["type"]);
    let content = &event["content"];
    if run.goal.is_some() && matches!(kind, "BATTLE" | "BATTLE_REWARD") {
        return Action::GiveUp(format!("无战斗模式出现强制战斗待办 {kind}"));
    }
    match kind {
        "GAME_INIT_RELIC" => init_relic(content, run),
        "GAME_INIT_RECRUIT_SET" => init_roles(content, run),
        "GAME_INIT_EXPLORE_TOOL" => {
            let item = available(&content["initExploreTool"]["items"])
                .min_by_key(|&key| (key.parse::<i64>().unwrap_or(i64::MAX), key));
            match item {
                Some(select) => Send("/rlv2/chooseInitialExploreTool", json!({"select": select})),
                None => Action::stuck("初始支援事件缺少候选项"),
            }
        }
        "GAME_INIT_SUPPORT" | "GAME_INIT_SUPPORT_MULTI" => {
            support(content, kind.ends_with("_MULTI"), run)
        }
        "GAME_INIT_RECRUIT" if rows(&content["initRecruit"]["tickets"]).is_empty() => {
            finish_event()
        }
        "GAME_INIT_RECRUIT" | "RECRUIT" => recruit(current, content, run.fortress),
        "GAME_INIT_GIFT" | "GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM" | "GAME_INIT_END" => {
            finish_event()
        }
        "SCENE" => scene(content, run),
        "BATTLE" => Action::BattleFinish,
        "BATTLE_REWARD" => battle_reward(content),
        "BATTLE_SHOP" | "SHOP" => shop(current, content, run),
        "EXPEDITION_RETURN" => Send("/rlv2/confirmTraderReturn", json!({})),
        "ZONE_REWARD" => Send("/rlv2/confirmZoneReward", json!({})),
        "DICE" => Send("/rlv2/diceChoice", json!({"choice": 1})),
        "SACRIFICE" => Send("/rlv2/sacrificeChoice", json!({"choice": "", "leave": 1})),
        "EXPEDITION" => Send("/rlv2/expeditionChoice", json!({"choice": "", "leave": 1})),
        "PREDICT" => Send("/rlv2/confirmPredict", json!({})),
        "ALCHEMY" => Send("/rlv2/alchemy", json!({"fragmentIndex": [], "leave": 1})),
        "ALCHEMY_REWARD" => Send("/rlv2/alchemyReward", json!({"index": 0})),
        "DRAW_COPPER" => Send("/rlv2/copper/confirmDraw", json!({})),
        "CHANGE_COPPER" => {
            let key = pairs(&current["module"]["copper"]["bag"])
                .map(|(key, _)| key)
                .min_by_key(|key| {
                    key.chars()
                        .filter(char::is_ascii_digit)
                        .collect::<String>()
                        .parse::<i64>()
                        .unwrap_or(0)
                });
            match key {
                Some(index) => Send("/rlv2/copper/change", json!({"index": index})),
                None => Action::stuck("换签待办缺少铜钱袋数据"),
            }
        }
        "USE_STASHED_TICKET" => {
            let ticket = rows(&current["inventory"]["stashRecruit"])
                .iter()
                .find_map(|v| {
                    v.as_str()
                        .or_else(|| v["id"].as_str())
                        .filter(|id| !id.is_empty())
                });
            match ticket {
                Some(id) => Send("/rlv2/useStashedTicket", json!({"id": id})),
                None => Action::stuck("留存储备券待办缺少可用券"),
            }
        }
        "GILD_COPPER" => Send("/rlv2/copper/gild", json!({"choice": "", "leave": 1})),
        _ => Action::stuck(format!("暂不支持集成战略事件 {kind}")),
    }
}
