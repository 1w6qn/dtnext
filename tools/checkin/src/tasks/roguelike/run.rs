use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use anyhow::{bail, ensure, Context as _, Result};
use serde_json::{json, Value};

use super::{
    active, battle, bounded, claim_rewards, current, grid, invest_target, map, num, outer, pairs,
    plan, rows, text, Action, Context, Goal, Opening, Play, Stop, BLACKSTREAM,
};

#[derive(Default)]
pub(super) struct Stats {
    pub steps: i64,
    pub battles: i64,
    pub invested: i64,
    pub claimed: usize,
    pub abandoned: bool,
    pub matched: bool,
    pub prepared: bool,
    pub band_missing: bool,
    pub held: bool,
    pub failed_battle: bool,
    pub loads: i64,
    pub jumps: i64,
    pub silent_grid: bool,
    pub reason: String,
}

pub(super) struct Run {
    pub cfg: Value,
    pub theme: &'static Value,
    pub play: Play,
    pub prep: bool,
    pub goal: Option<Goal>,
    pub fortress: bool,
    pub bands: Vec<&'static str>,
    pub balance: i64,
    pub total_put: i64,
    pub target: i64,
    pub last_node: Option<i64>,
    pub remaining_counts: Option<bool>,
    pub hint_misses: BTreeSet<(i64, i64)>,
    pub reported: BTreeSet<i64>,
    pub tried: BTreeMap<String, BTreeSet<String>>,
    pub notes: Vec<String>,
    pub battle: battle::Battle,
    pub stats: Stats,
}

impl Run {
    pub(super) fn new(
        ctx: &Context,
        theme: &'static Value,
        cfg: Value,
        play: Play,
        opening: &Opening,
        prep: bool,
    ) -> Self {
        let free = opening.enabled && theme["id"] == BLACKSTREAM;
        let goal = if !free {
            None
        } else if prep && cfg["battleFreeBankThenExit"] != true {
            Some(Goal::Exit)
        } else if play == Play::Investment || prep {
            Some(Goal::Shop)
        } else {
            Some(Goal::Quit)
        };
        let bank = &outer(&ctx.data, text(&theme["id"]))["bank"];
        Self {
            target: invest_target(&cfg, theme),
            cfg,
            theme,
            play,
            prep,
            goal,
            fortress: free && opening.fortress,
            bands: if free {
                opening.bands.clone()
            } else {
                Vec::new()
            },
            balance: num(&bank["current"]),
            total_put: num(&bank["totalPut"]),
            last_node: None,
            remaining_counts: None,
            hint_misses: BTreeSet::new(),
            reported: BTreeSet::new(),
            tried: BTreeMap::new(),
            notes: Vec::new(),
            battle: battle::Battle::default(),
            stats: Stats::default(),
        }
    }

    pub(super) fn wants_bank(&self) -> bool {
        self.cfg["invest"] != false
            && (self.target <= 0 || self.balance < self.target)
            && self.cfg["investCount"]
                .as_i64()
                .map_or(true, |n| self.stats.invested < n.max(1))
    }

    fn abandon_stuck(&self) -> bool {
        self.goal.is_some()
            || self.cfg["abandonStuckRun"].as_bool().unwrap_or_else(|| {
                self.cfg["invest"] != false
                    || matches!(self.play, Play::Collectible | Play::Investment)
            })
    }

    fn end(&mut self, ctx: &mut Context, reason: impl Into<String>, give_up: bool) -> Result<()> {
        self.stats.reason = reason.into();
        ctx.detail(self.stats.reason.clone());
        if give_up && !ctx.dry && active(&ctx.data).is_some() {
            abandon(ctx)?;
            self.stats.abandoned = true;
        } else {
            self.stats.held = true;
        }
        Ok(())
    }

    pub(super) fn flush_notes(&mut self, ctx: &mut Context) {
        for note in self.notes.drain(..) {
            ctx.detail(note);
        }
    }
}

fn rejected(error: &anyhow::Error) -> bool {
    let msg = error.to_string();
    ["HTTP 400", "HTTP 404", "HTTP 405", "HTTP 422"]
        .iter()
        .any(|code| msg.contains(code))
}

pub(super) fn post(ctx: &mut Context, path: &str, body: Value) -> Result<Value> {
    let tolerant = matches!(
        path,
        "/rlv2/diceChoice"
            | "/rlv2/sacrificeChoice"
            | "/rlv2/expeditionChoice"
            | "/rlv2/copper/confirmDraw"
            | "/rlv2/copper/change"
            | "/rlv2/useStashedTicket"
            | "/rlv2/copper/gild"
    );
    let result = match ctx.raw(path, body.clone()) {
        Ok(value) => value,
        Err(error) if rejected(&error) => {
            let (legacy, payload) = match path {
                "/rlv2/shopAction" => ("/rlv2/leaveShop", json!({})),
                "/rlv2/battlePass/getReward" => ("/rlv2/battlePass_getReward", body),
                "/rlv2/diceChoice"
                | "/rlv2/sacrificeChoice"
                | "/rlv2/expeditionChoice"
                | "/rlv2/copper/gild"
                | "/rlv2/alchemy" => (path, json!({"leave": 1})),
                _ => return Err(error),
            };
            ctx.raw(legacy, payload)?
        }
        Err(error) => return Err(error),
    };
    if !tolerant {
        ensure!(
            num(&result["result"]) == 0,
            "{path} 业务失败（result={}）",
            result["result"]
        );
    }
    Ok(result)
}

pub(super) fn abandon(ctx: &mut Context) -> Result<()> {
    if ctx.dry {
        return Ok(());
    }
    ctx.post("/rlv2/giveUpGame", json!({}))
        .context("放弃当前对局失败")?;
    ctx.post("/rlv2/gameSettle", json!({}))
        .context("已申请放弃，结算失败")?;
    ctx.sync().context("放弃后刷新玩家数据失败")?;
    ensure!(
        active(&ctx.data).is_none(),
        "结算后仍有进行中的对局，未开新局"
    );
    Ok(())
}

pub(super) fn create(ctx: &mut Context, run: &Run, preset: Option<&str>, index: i64) -> Result<()> {
    let action = plan::create(run, preset);
    let label = action.label();
    if ctx.dry {
        ctx.detail(format!("[演练] {label}"));
        return Ok(());
    }
    let Action::Send(path, body) = action else {
        bail!("无法创建对局")
    };
    let cooldown = bounded(&run.cfg["startCooldownSeconds"], 65, 0, 300) as u64;
    if index > 1 && cooldown > 0 && run.cfg["startCooldownSeconds"].is_number() {
        ctx.detail(format!("第 {index} 局等待 {cooldown} 秒开局冷却"));
        ctx.wait(cooldown)?;
    }
    for attempt in 0..=3 {
        match ctx.post(path, body.clone()) {
            Ok(_) => break,
            Err(error) => {
                let message = format!("{error:#}").to_ascii_lowercase();
                if attempt >= 3
                    || cooldown == 0
                    || !message.contains("5525")
                    || !message.contains("refresh not enough")
                {
                    return Err(error);
                }
                ctx.detail(format!(
                    "开局冷却，等待 {cooldown} 秒后重试（{}/3）",
                    attempt + 1
                ));
                ctx.wait(cooldown)?;
            }
        }
    }
    ensure!(
        active(&ctx.data) == Some(text(&run.theme["id"])),
        "创建后未确认对应主题的对局"
    );
    ctx.detail(format!("第 {index} 局{label}"));
    Ok(())
}

pub(super) fn snapshot(data: &Value) -> String {
    let now = current(data);
    let player = &now["player"];
    let pending = rows(&player["pending"])
        .iter()
        .map(|event| text(&event["type"]))
        .collect::<Vec<_>>()
        .join("/");
    format!(
        "状态 {}，第 {} 层，位置 {}，待办 [{}]，源石锭 {}",
        text(&player["state"]),
        map::layer(now),
        player["cursor"]["position"],
        pending,
        num(&player["property"]["gold"])
    )
}

pub(super) fn perform(
    ctx: &mut Context,
    run: &mut Run,
    action: &Action,
    index: i64,
    max_runs: i64,
) -> Result<bool> {
    ctx.checkpoint()?;
    if ctx.dry {
        ctx.detail(format!("[演练] {}", action.label()));
        return Ok(true);
    }
    match action {
        Action::Send(path, body) if action.starts_battle() => {
            let stage = text(&body["stageId"]);
            ensure!(!stage.is_empty(), "缺少战斗关卡 ID，停止开战");
            if run.cfg["simulateBattle"] == false {
                ctx.detail("未启用战斗模拟，已在开战前停止并保留对局");
                return Ok(false);
            }
            if !battle::approve(ctx, run, stage, index, max_runs)? {
                ctx.detail("用户未批准战斗，已停止并保留对局");
                return Ok(false);
            }
            ctx.post(path, body.clone())?;
            run.battle = battle::Battle::capture(ctx, stage);
        }
        Action::BattleFinish => {
            if run.cfg["simulateBattle"] == false {
                ctx.detail("未启用战斗模拟，保留战斗待办");
                return Ok(false);
            }
            run.battle.finish(ctx)?;
            run.stats.battles += 1;
        }
        Action::Send(path, body) => {
            post(ctx, path, body.clone())?;
        }
        Action::Halt(_, _) | Action::GiveUp(_) => bail!("停止操作不可作为对局请求发送"),
    }
    run.stats.steps += 1;
    Ok(true)
}

fn signature(data: &Value) -> Value {
    let game = current(data);
    let player = &game["player"];
    let grid = &game["module"]["gridZone"];
    let bank = &outer(data, text(&game["game"]["theme"]))["bank"];
    let pending: Vec<_> = rows(&player["pending"])
        .iter()
        .take(3)
        .map(|event| {
            let content = &event["content"];
            let done: Vec<_> = rows(&content["battleReward"]["rewards"])
                .iter()
                .map(|r| &r["done"])
                .collect();
            json!([
                event["index"],
                event["type"],
                done,
                content["scene"]["id"],
                content["scene"]["choices"]
            ])
        })
        .collect();
    let tickets: Vec<_> = pairs(&game["inventory"]["recruit"])
        .map(|(id, item)| json!([id, item["state"], rows(&item["list"]).len()]))
        .collect();
    json!([
        game["game"]["theme"],
        game["game"]["mode"],
        player["state"],
        player["cursor"],
        pending,
        player["property"]["gold"],
        bank["current"],
        bank["totalPut"],
        grid["stepRemain"],
        grid["needConfirmStepZero"],
        grid["portal"]["active"],
        game["module"]["scrap"]["activeVehicle"],
        tickets
    ])
}

fn progress(data: &Value, visited: usize) -> Value {
    let game = current(data);
    let bank = &outer(data, text(&game["game"]["theme"]))["bank"];
    json!([
        game["player"]["cursor"]["zone"],
        game["player"]["property"]["gold"],
        bank["current"],
        bank["totalPut"],
        game["module"]["scrap"]["activeVehicle"]["instId"],
        visited
    ])
}

struct Guard {
    last: Value,
    stale: i64,
    progress: Value,
    stalled: i64,
    longest: i64,
    visited: BTreeSet<(i64, map::Pos)>,
    scenes: BTreeMap<String, i64>,
    actions: BTreeMap<&'static str, i64>,
}

impl Guard {
    fn new(data: &Value) -> Self {
        Self {
            last: signature(data),
            stale: 0,
            progress: progress(data, 0),
            stalled: 0,
            longest: 0,
            visited: BTreeSet::new(),
            scenes: BTreeMap::new(),
            actions: BTreeMap::new(),
        }
    }

    fn after(&mut self, ctx: &mut Context, run: &mut Run, action: &Action) -> Option<String> {
        let free = run.goal.is_some();
        if free {
            *self.actions.entry(action.path()).or_default() += 1;
            let now = current(&ctx.data);
            if let Some(pos) = map::Pos::parse(&now["player"]["cursor"]["position"]) {
                self.visited.insert((map::layer(now), pos));
            }
            let key = progress(&ctx.data, self.visited.len());
            if self.progress == key {
                self.stalled += 1;
                self.longest = self.longest.max(self.stalled);
            } else {
                self.progress = key;
                self.stalled = 0;
            }
            let scene = text(&now["player"]["pending"][0]["content"]["scene"]["id"]);
            if !scene.is_empty() {
                let seen = self.scenes.entry(scene.to_owned()).or_default();
                *seen += 1;
                if *seen >= 40 {
                    return Some(format!("事件 {scene} 重复 {seen} 次仍未结束"));
                }
                if *seen == 4 {
                    ctx.detail(format!("事件 {scene} 反复出现，优先尝试其他可选项"));
                }
            }
            if self.stalled >= 60 {
                return Some(format!("连续 {} 个动作没有探索进展", self.stalled));
            }
        }
        let state = signature(&ctx.data);
        if state == self.last {
            if free && action.grid_action() {
                run.stats.silent_grid = true;
                return Some(format!("{} 后网格状态未变化", action.label()));
            }
            self.stale += 1;
            if self.stale >= 2 {
                return Some(format!(
                    "连续多个动作未推进状态，最后动作是{}",
                    action.label()
                ));
            }
        } else {
            self.stale = 0;
            self.last = state;
        }
        None
    }

    fn report(&self, ctx: &mut Context, run: &Run) {
        if run.goal.is_none() {
            return;
        }
        let mut counts: Vec<_> = self.actions.iter().collect();
        counts.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
        let top = counts
            .into_iter()
            .take(6)
            .map(|(path, count)| format!("{}×{count}", path.trim_start_matches("/rlv2/")))
            .collect::<Vec<_>>()
            .join("、");
        if !top.is_empty() {
            ctx.detail(format!("无战斗动作分布 {top}"));
        }
        if self.longest >= 20 {
            ctx.detail(format!("最长连续无进展动作 {} 次", self.longest));
        }
        if !run.hint_misses.is_empty() {
            ctx.detail(format!(
                "{} 处构造推测的行商位置缺少银行，已继续寻路",
                run.hint_misses.len()
            ));
        }
    }
}

impl Run {
    fn record_investment(&mut self, ctx: &mut Context, gold_before: Option<i64>) {
        self.stats.invested += 1;
        let bank = &mut ctx.data["rlv2"]["outer"][text(&self.theme["id"])]["bank"];
        self.balance = num(&bank["current"]).max(self.balance + 1);
        self.total_put = num(&bank["totalPut"]).max(self.total_put + 1);
        // 部分成功响应不带银行或金锭增量，同一局后续决策仍须扣除这笔已确认存款。
        bank["current"] = json!(self.balance);
        bank["totalPut"] = json!(self.total_put);
        bank["record"] = json!(num(&bank["record"]).max(self.balance));
        if let Some(gold) = gold_before {
            let current_gold = &mut ctx.data["rlv2"]["current"]["player"]["property"]["gold"];
            if current_gold
                .as_i64()
                .is_some_and(|remaining| remaining >= gold)
            {
                *current_gold = json!((gold - 1).max(0));
            }
        }
    }

    fn on_error(
        &mut self,
        ctx: &mut Context,
        action: &Action,
        pending: &str,
        error: anyhow::Error,
    ) -> Result<bool> {
        ctx.checkpoint()?;
        let message = format!("{error:#}");
        if self.goal.is_some() && action.grid_action() {
            self.end(ctx, format!("{} 失败（{message}）", action.label()), true)?;
            return Ok(false);
        }
        if action.path() == "/rlv2/finishEvent" && message.contains("5525") {
            if matches!(
                pending,
                "GAME_INIT_GIFT" | "GAME_INIT_MODE_RELIC" | "GAME_INIT_TEAM" | "GAME_INIT_END"
            ) {
                ctx.sync()?;
                let events = &mut ctx.data["rlv2"]["current"]["player"]["pending"];
                if events[0]["type"] == pending {
                    if let Some(events) = events.as_array_mut() {
                        events.remove(0);
                    }
                    ctx.detail(format!(
                        "同步后开局确认 {pending} 仍拒绝结束，跳过该残留待办"
                    ));
                }
                return Ok(true);
            }
            self.end(ctx, format!("服务端拒绝结束事件（{message}）"), true)?;
            return Ok(false);
        }
        if action.starts_battle() || matches!(action, Action::BattleFinish) {
            self.stats.failed_battle = true;
            if self.cfg["allowBattleFailure"] != false {
                self.end(ctx, format!("战斗失败（{message}）"), true)?;
                return Ok(false);
            }
        }
        Err(error)
    }
}

pub(super) fn explore(
    ctx: &mut Context,
    run: &mut Run,
    themes: &[&Value],
    preset: Option<&str>,
    index: i64,
    max_runs: i64,
) -> Result<()> {
    let max_steps = bounded(&run.cfg["maxSteps"], 400, 10, 1000);
    if active(&ctx.data).is_none() {
        create(ctx, run, preset, index)?;
        if ctx.dry {
            return Ok(());
        }
    }
    if run.play == Play::Collectible && current(&ctx.data)["game"]["outer"]["support"] == false {
        run.end(ctx, "行动奖励未解锁（support=false），停止刷开局", true)?;
        run.stats.held = true;
        return Ok(());
    }
    if run.cfg["claimRewards"] != false {
        run.stats.claimed += claim_rewards(ctx, themes)?;
    }
    if run.goal.is_some() {
        let gold = num(&current(&ctx.data)["player"]["property"]["gold"]);
        ctx.detail(format!(
            "第 {index} 局无战斗探索，初始源石锭 {gold}，银行余额 {}",
            run.balance
        ));
    }
    let mut guard = Guard::new(&ctx.data);
    let mut map_refreshes = 0;
    let mut scrap_layer = None;
    let mut stale_events = 0;
    while run.stats.steps < max_steps {
        ctx.checkpoint()?;
        if active(&ctx.data).is_none() {
            break;
        }
        let game = current(&ctx.data);
        let layer = map::layer(game);
        let waiting = game["player"]["state"] == "WAIT_MOVE";
        let free = run.goal.is_some();
        if !ctx.dry
            && waiting
            && free
            && scrap_layer != Some(layer)
            && !grid::has_vehicle(game)
            && map_refreshes < 40
        {
            scrap_layer = Some(layer);
            map_refreshes += 1;
            ctx.sync()?;
            continue;
        }
        if !ctx.dry && run.prep && free && layer >= 3 {
            run.stats.prepared = true;
            run.end(ctx, format!("准备局已到第 {layer} 层，放弃并结算"), true)?;
            break;
        }
        if !ctx.dry && waiting && pairs(map::nodes(game)).next().is_none() {
            if map_refreshes < 20 {
                map_refreshes += 1;
                ctx.sync()?;
                continue;
            }
            run.end(ctx, "同步后仍没有当前层地图，保留对局", false)?;
            break;
        }
        let action = plan::next(game, run);
        let pending = &game["player"]["pending"][0];
        let pending_type = text(&pending["type"]).to_owned();
        let scene = text(&pending["content"]["scene"]["id"]);
        if free && pending_type == "SCENE" && !scene.is_empty() {
            if let Action::Send("/rlv2/selectChoice", body) = &action {
                run.tried
                    .entry(scene.to_owned())
                    .or_default()
                    .insert(text(&body["choice"]).into());
            }
        }
        let riding = grid::riding(game);
        let gold = game["player"]["property"]["gold"].as_i64();
        let ending = text(&game["player"]["toEnding"]).to_owned();
        run.flush_notes(ctx);
        if ctx.dry {
            ctx.detail(format!("[演练] 下一步 {}", action.label()));
            break;
        }
        match &action {
            Action::Halt(code, reason) => {
                run.stats.band_missing = *code == Stop::BandMissing;
                run.stats.prepared = *code == Stop::Prepared;
                let give_up =
                    *code == Stop::Prepared || (*code != Stop::Keep && run.abandon_stuck());
                ctx.detail(snapshot(&ctx.data));
                run.end(ctx, reason, give_up)?;
                break;
            }
            Action::GiveUp(reason) => {
                run.end(ctx, reason, true)?;
                break;
            }
            _ if free && (action.starts_battle() || matches!(action, Action::BattleFinish)) => {
                run.end(ctx, "无战斗策略遇到强制战斗，放弃本局", true)?;
                break;
            }
            _ => {}
        }
        match perform(ctx, run, &action, index, max_runs) {
            Ok(true) => {}
            Ok(false) => {
                run.end(ctx, "未开战或未结算，保留当前对局", false)?;
                break;
            }
            Err(error) => {
                if !run.on_error(ctx, &action, &pending_type, error)? {
                    break;
                }
                stale_events += 1;
                if stale_events >= max_steps {
                    run.end(ctx, "残留开局事件未消失，已保留对局", false)?;
                    break;
                }
                continue;
            }
        }
        match &action {
            Action::Send("/rlv2/gridZone/moveTo", body) if free => {
                run.last_node = super::numeric(&body["route"][0]);
                if riding {
                    run.stats.jumps += 1;
                    ctx.detail(format!("载具跳格到 {}", text(&body["route"][0])));
                }
            }
            Action::Send("/rlv2/scrap/changeVehicle", body) => {
                if !text(&body["scrapInstId"]).is_empty() {
                    run.stats.loads += 1;
                }
                ctx.detail(action.label());
            }
            Action::Send("/rlv2/bankPut", _) => run.record_investment(ctx, gold),
            Action::Send("/rlv2/selectChoice", _)
                if run.play == Play::Collectible
                    && matches!(
                        pending_type.as_str(),
                        "GAME_INIT_SUPPORT" | "GAME_INIT_SUPPORT_MULTI"
                    )
                    && run.cfg["collectibleStopAfterStart"] != false =>
            {
                run.stats.matched = true;
                run.end(ctx, "已刷到期望开局行动奖励，保留当前对局", false)?;
                break;
            }
            Action::Send("/rlv2/shopAction", _) if run.prep && run.goal == Some(Goal::Shop) => {
                run.goal = Some(Goal::Exit);
                ctx.detail("商店存取完成，切换目标为险路尽头");
            }
            Action::Send("/rlv2/shopAction", _)
                if !free
                    && run.play == Play::Investment
                    && run.cfg["investWithMoreScore"] != true =>
            {
                run.end(ctx, "当前商店投资完成，按投资策略放弃并结算", true)?;
                break;
            }
            _ => {}
        }
        if action.path() == "/rlv2/gameSettle" || active(&ctx.data).is_none() {
            if !ending.is_empty() {
                let name = rows(&run.theme["endings"])
                    .iter()
                    .find(|e| e["id"] == ending)
                    .map(|e| text(&e["name"]))
                    .unwrap_or(&ending);
                ctx.detail(format!("第 {index} 局达成结局「{name}」"));
            }
            if action.path() != "/rlv2/gameSettle" {
                if let Err(error) = ctx.post("/rlv2/gameSettle", json!({})) {
                    ctx.detail(format!("对局已结束，收尾结算未确认（{error}）"));
                }
            }
            ctx.sync()?;
            break;
        }
        if let Some(reason) = guard.after(ctx, run, &action) {
            run.end(ctx, reason, free)?;
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    if run.stats.steps >= max_steps && run.stats.reason.is_empty() && active(&ctx.data).is_some() {
        run.end(
            ctx,
            format!("达到单局动作上限 {max_steps}，保留对局"),
            false,
        )?;
    }
    guard.report(ctx, run);
    Ok(())
}
