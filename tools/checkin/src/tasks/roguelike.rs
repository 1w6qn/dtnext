use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};

use super::Context;
use crate::data::table;

mod battle;
mod grid;
mod manual;
mod map;
mod plan;
mod run;
mod status;

pub(crate) use grid::preview;
pub(crate) use manual::manual;
use run::{abandon, explore, Run};
use status::{claim_rewards, level, themes, Opening};

const BLACKSTREAM: &str = "rogue_6";
const FORTRESS: &str = "rogue_6_band_9";
const MECHANIST: &str = "char_4230_mcnist";

fn pairs(v: &Value) -> impl Iterator<Item = (&str, &Value)> {
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(key, val)| (key.as_str(), val))
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn ids(v: &Value) -> impl Iterator<Item = &str> {
    rows(v)
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn id_string(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| v.as_i64().map(|n| n.to_string()))
}

fn num(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}

fn numeric(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}

fn bounded(v: &Value, default: i64, min: i64, max: i64) -> i64 {
    v.as_i64().unwrap_or(default).clamp(min, max)
}

fn truthy(v: &Value) -> bool {
    !v.is_null() && v != false && v != 0 && !v.as_str().is_some_and(str::is_empty)
}

fn current(data: &Value) -> &Value {
    &data["rlv2"]["current"]
}

fn active(data: &Value) -> Option<&str> {
    let game = &current(data)["game"];
    game["theme"]
        .as_str()
        .filter(|id| !id.is_empty() && game["mode"] != "NONE")
}

fn outer<'a>(data: &'a Value, theme: &str) -> &'a Value {
    &data["rlv2"]["outer"][theme]
}

fn selected_theme(all: &[&'static Value], configured: &Value) -> Result<&'static Value> {
    if configured.is_null() || configured == "" {
        return all.first().copied().context("缺少集成战略主题数据");
    }
    let id = configured
        .as_str()
        .context("集成战略主题 ID 必须是字符串")?;
    all.iter()
        .copied()
        .find(|t| t["id"] == id)
        .with_context(|| format!("无效的集成战略主题 {id}，未更改对局"))
}

fn invest_target(cfg: &Value, theme: &Value) -> i64 {
    cfg["investTarget"]
        .as_i64()
        .map(|n| n.max(0))
        .unwrap_or_else(|| {
            rows(&theme["bankRewards"])
                .iter()
                .map(|r| num(&r["need"]))
                .max()
                .filter(|n| *n > 0)
                .unwrap_or(500)
        })
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Play {
    Exp,
    Investment,
    Collectible,
    Collapse,
    Monthly,
    Deep,
    FindPlaytime,
}

impl Play {
    fn parse(cfg: &Value) -> Self {
        let key = id_string(&cfg["playMode"])
            .or_else(|| id_string(&cfg["mode"]))
            .unwrap_or_default();
        match key.trim().to_ascii_lowercase().as_str() {
            "1" | "investment" | "gold" | "invest" | "刷源石锭" | "刷投资" | "投资" => {
                Self::Investment
            }
            "4" | "collectible" | "collect" | "start" | "刷开局" | "烧水" => Self::Collectible,
            "5" | "collapse" | "clp_pds" | "刷坍缩" | "刷坍缩范式" => Self::Collapse,
            "6" | "monthly" | "monthlysquad" | "squad" | "month_team" | "月度小队" => {
                Self::Monthly
            }
            "7" | "deep" | "deepexploration" | "exploration" | "challenge" | "深入调查"
            | "深入探索" => Self::Deep,
            "20001" | "findplaytime" | "刷常乐" | "常乐" => Self::FindPlaytime,
            _ => Self::Exp,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Exp => "刷等级",
            Self::Investment => "投资",
            Self::Collectible => "刷开局",
            Self::Collapse => "刷坍缩范式",
            Self::Monthly => "月度小队",
            Self::Deep => "深入调查",
            Self::FindPlaytime => "常乐",
        }
    }

    fn server_mode(self, cfg: &Value) -> &str {
        match self {
            Self::Monthly => "MONTH_TEAM",
            Self::Deep => "CHALLENGE",
            _ => match text(&cfg["mode"]) {
                mode @ ("EASY" | "NORMAL" | "CHALLENGE" | "MONTH_TEAM") => mode,
                _ => "NORMAL",
            },
        }
    }

    fn preset_keys(self) -> Option<(&'static str, &'static str, &'static str)> {
        match self {
            Self::Monthly => Some(("monthTeams", "monthTeam", "monthlySquadAutoIterate")),
            Self::Deep => Some(("challenges", "challenge", "deepExplorationAutoIterate")),
            _ => None,
        }
    }

    fn max_runs(self, cfg: &Value, theme: &Value, free: bool) -> Result<i64> {
        let preset = &cfg["predefinedId"];
        if !preset.is_null() && preset != "" {
            let id = preset.as_str().context("集成战略预设 ID 必须是字符串")?;
            let (key, _, _) = self
                .preset_keys()
                .context("仅月度小队与深入调查可设置预设 ID")?;
            ensure!(
                rows(&theme[key]).iter().any(|item| item["id"] == id),
                "{}没有{}预设 {id}，未更改对局",
                text(&theme["name"]),
                self.name()
            );
        }
        if self == Self::Collectible || (free && self == Self::Investment) {
            return Ok(bounded(&cfg["maxStarts"], 30, 1, 100));
        }
        if let Some((key, _, _)) = self.preset_keys() {
            let presets = rows(&theme[key]);
            ensure!(!presets.is_empty(), "当前主题没有{}数据", self.name());
            if cfg["maxRuns"].is_null() {
                return Ok((presets.len() as i64).min(100));
            }
        }
        let count = cfg["maxRuns"]
            .as_i64()
            .or_else(|| cfg["startCount"].as_i64());
        Ok(count.unwrap_or(1).clamp(1, 100))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goal {
    Shop,
    Exit,
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Stuck,
    Keep,
    BandMissing,
    Prepared,
}

enum Action {
    Send(&'static str, Value),
    BattleFinish,
    Halt(Stop, String),
    GiveUp(String),
}

impl Action {
    fn stuck(reason: impl Into<String>) -> Self {
        Self::Halt(Stop::Stuck, reason.into())
    }

    fn path(&self) -> &'static str {
        match self {
            Self::Send(path, _) => path,
            Self::BattleFinish => "/rlv2/battleFinish",
            Self::Halt(_, _) => "",
            Self::GiveUp(_) => "/rlv2/giveUpGame",
        }
    }

    fn starts_battle(&self) -> bool {
        matches!(
            self.path(),
            "/rlv2/moveAndBattleStart" | "/rlv2/gridZone/moveAndBattleStart"
        )
    }

    fn movement(&self) -> bool {
        self.starts_battle() || matches!(self.path(), "/rlv2/moveTo" | "/rlv2/gridZone/moveTo")
    }

    fn grid_action(&self) -> bool {
        matches!(
            self.path(),
            "/rlv2/gridZone/moveTo" | "/rlv2/gridZone/readStepZero" | "/rlv2/scrap/changeVehicle"
        )
    }

    fn label(&self) -> String {
        match self {
            Self::Send(path, body) => {
                let name = match *path {
                    "/rlv2/createGame" => "开局",
                    "/rlv2/chooseInitialRelic" => "选择分队",
                    "/rlv2/chooseInitialRecruitSet" => "选择职业组",
                    "/rlv2/chooseInitialExploreTool" => "选择支援",
                    "/rlv2/selectChoice" => "选择事件选项",
                    "/rlv2/activeRecruitTicket" => "激活招募券",
                    "/rlv2/recruitChar" => "招募干员",
                    "/rlv2/stashRecruitTicket" => "留存招募券",
                    "/rlv2/finishEvent" => "结束事件",
                    "/rlv2/moveTo" | "/rlv2/gridZone/moveTo" => "移动",
                    "/rlv2/moveAndBattleStart" | "/rlv2/gridZone/moveAndBattleStart" => {
                        "移动并开战"
                    }
                    "/rlv2/chooseBattleReward" => "选择战斗奖励",
                    "/rlv2/finishBattleReward" => "结束战斗奖励",
                    "/rlv2/bankPut" => "银行投资",
                    "/rlv2/shopAction" => "离开商店",
                    "/rlv2/confirmZoneReward" => "确认区域奖励",
                    "/rlv2/confirmTraderReturn" => "确认远征返回",
                    "/rlv2/diceChoice" => "确认骰子",
                    "/rlv2/sacrificeChoice" => "离开献祭",
                    "/rlv2/expeditionChoice" => "离开远征",
                    "/rlv2/confirmPredict" => "确认预言",
                    "/rlv2/alchemy" => "退出炼金",
                    "/rlv2/alchemyReward" => "领取炼金奖励",
                    "/rlv2/copper/confirmDraw" => "确认抽签",
                    "/rlv2/copper/change" => "换签",
                    "/rlv2/useStashedTicket" => "使用储备券",
                    "/rlv2/copper/gild" => "退出鎏金",
                    "/rlv2/gridZone/readStepZero" => "确认行动力耗尽",
                    "/rlv2/scrap/changeVehicle" => "切换载具",
                    "/rlv2/gameSettle" => "结算对局",
                    _ => *path,
                };
                let fields = [
                    "theme",
                    "mode",
                    "modeGrade",
                    "predefinedId",
                    "select",
                    "choice",
                    "id",
                    "ticketIndex",
                    "optionId",
                    "index",
                    "sub",
                    "route",
                    "to",
                    "stageId",
                    "scrapInstId",
                ];
                let parts: Vec<_> = fields
                    .into_iter()
                    .filter_map(|k| {
                        let value = &body[k];
                        if value.is_null() {
                            None
                        } else {
                            Some(id_string(value).unwrap_or_else(|| value.to_string()))
                        }
                    })
                    .collect();
                if parts.is_empty() {
                    name.into()
                } else {
                    format!("{name} {}", parts.join(" / "))
                }
            }
            Self::BattleFinish => "模拟并结算战斗".into(),
            Self::Halt(_, reason) => format!("停止探索，{reason}"),
            Self::GiveUp(reason) => format!("放弃对局，{reason}"),
        }
    }
}

fn config(ctx: &Context) -> Value {
    let mut cfg = ctx.config["roguelike"].clone();
    if !cfg.is_object() {
        cfg = json!({});
    }
    if cfg["battleFreeBankToMax"] == true {
        cfg["theme"] = json!(BLACKSTREAM);
        cfg["playMode"] = json!("investment");
        cfg["battleFree"] = json!(true);
        cfg["battleFreeFallback"] = json!(false);
        cfg["invest"] = json!(true);
        cfg["investTarget"] = json!(999);
        cfg["maxStarts"] = json!(100);
        cfg["stopWhenInvestmentFull"] = json!(true);
        if num(&cfg["startCooldownSeconds"]) <= 0 {
            cfg["startCooldownSeconds"] = json!(60);
        }
    }
    cfg
}

fn passed_two_zones(data: &Value, id: &str) -> bool {
    pairs(&outer(data, id)["record"]["stageCnt"]).any(|(stage, _)| {
        let Some((prefix, suffix)) = stage.split_once('_') else {
            return false;
        };
        prefix
            .strip_prefix("ro")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            && ["n_2_", "e_2_", "b_2", "c_2"]
                .iter()
                .any(|p| suffix.starts_with(*p))
    })
}

fn reached(data: &Value, theme: &Value, cfg: &Value, invested: i64) -> Option<String> {
    let (level, max) = level(data, theme);
    let balance = num(&outer(data, text(&theme["id"]))["bank"]["current"]);
    if cfg["stopAtMaxLevel"] == true && max > 0 && level >= max {
        return Some(format!("主题战令已满级（{level}/{max}）"));
    }
    if cfg["stopWhenInvestmentFull"] == true && balance >= 999 {
        return Some(format!("银行余额已达 {balance}"));
    }
    let invest = cfg["invest"] != false;
    if invest
        && cfg["investCount"]
            .as_i64()
            .is_some_and(|n| invested >= n.max(1))
    {
        return Some(format!("本次投资已达上限 {invested} 次"));
    }
    let target = if invest { invest_target(cfg, theme) } else { 0 };
    let tier = bounded(&cfg["levelTarget"], 0, 0, 999);
    let goals: Vec<_> = [("银行余额", balance, target), ("主题等级", level, tier)]
        .into_iter()
        .filter(|&(_, _, goal)| goal > 0)
        .collect();
    let done = goals.iter().filter(|(_, now, goal)| now >= goal).count();
    if done == 0 || (cfg["stopWhen"] == "all" && done < goals.len()) {
        return None;
    }
    Some(format!(
        "达到停止条件，{}",
        goals
            .into_iter()
            .map(|(name, now, goal)| format!("{name} {now}/{goal}"))
            .collect::<Vec<_>>()
            .join("，")
    ))
}

#[derive(Default)]
struct Totals {
    runs: Vec<run::Stats>,
    invested: i64,
    claimed: usize,
    stop: String,
}

impl Totals {
    fn record(&mut self, ctx: &mut Context, stats: run::Stats, opening: &mut Opening) -> bool {
        self.invested += stats.invested;
        self.claimed += stats.claimed;
        if stats.band_missing && opening.fortress {
            opening.fortress = false;
            ctx.detail("堡垒战术分队尚不可选，后续开局改用开拓者分队");
        }
        let stop = ctx.dry || stats.held || stats.matched || active(&ctx.data).is_some();
        if stop {
            self.stop = if stats.reason.is_empty() && !ctx.dry {
                "保留当前对局".into()
            } else {
                stats.reason.clone()
            };
        }
        self.runs.push(stats);
        stop
    }

    fn report(&self, ctx: &mut Context, theme: &Value, play: Play, opening: &Opening) -> String {
        let runs = self.runs.len();
        let battles: i64 = self.runs.iter().map(|r| r.battles).sum();
        let failed = self.runs.iter().filter(|r| r.failed_battle).count();
        let abandoned = self.runs.iter().filter(|r| r.abandoned).count();
        let (level, max) = level(&ctx.data, theme);
        let bank = &outer(&ctx.data, text(&theme["id"]))["bank"];
        let balance = num(&bank["current"]);
        let total = num(&bank["totalPut"]);
        ctx.metrics["roguelike"] = json!({
            "themeId":theme["id"], "themeName":theme["name"], "playMode":play.name(), "runs":runs,
            "battles":battles,"failedBattles":failed, "abandoned":abandoned, "claimed":self.claimed,
            "invested":self.invested, "bankCurrent":balance, "bankTotalPut":total, "level":level, "maxLevel":max,
            "battleFree":opening.enabled, "initialGold":opening.initial_gold, "portalAppears":opening.portal,
            "loads":self.runs.iter().map(|r| r.loads).sum::<i64>(),
            "jumps":self.runs.iter().map(|r| r.jumps).sum::<i64>(),
            "silentGrid":self.runs.iter().filter(|r| r.silent_grid).count(),
            "steps":self.runs.iter().map(|r| r.steps).sum::<i64>(), "stop":self.stop,
        });
        let mut parts = vec![format!("{} {}", text(&theme["name"]), play.name())];
        if ctx.dry {
            parts.insert(0, "[演练] 未执行对局操作".into());
        } else {
            parts.push(format!(
                "{runs} 局，完成战斗 {battles} 场，放弃 {abandoned} 局"
            ));
            if failed > 0 {
                parts.push(format!("战斗失败 {failed} 场"));
            }
            if self.invested > 0 || play == Play::Investment {
                parts.push(format!(
                    "投资 {} 次，余额 {balance}，累计存入 {total}",
                    self.invested
                ));
            }
            if self.claimed > 0 {
                parts.push(format!("领取 {} 项奖励", self.claimed));
            }
            if max > 0 {
                parts.push(format!("战令 {level}/{max} 级"));
            }
        }
        if !self.stop.is_empty() {
            parts.push(self.stop.clone());
        }
        parts.join("，")
    }
}

fn prepare(
    ctx: &mut Context,
    all: &[&Value],
    theme: &'static Value,
    cfg: &Value,
    opening: &mut Opening,
    totals: &mut Totals,
    only: bool,
) -> Result<()> {
    let attempts = if only || !opening.enabled { 1 } else { 5 };
    let mut prep = cfg.clone();
    prep["investTarget"] = json!(0);
    prep["investReserveGold"] = json!(0);
    prep["invest"] = json!(only || (opening.enabled && cfg["battleFreeBankThenExit"] == true));
    if opening.enabled {
        prep["abandonStuckRun"] = json!(true);
    }
    if only {
        prep["investWithMoreScore"] = json!(true);
        prep["battleFreeBankThenExit"] = json!(true);
    } else {
        prep["modeGrade"] = json!(num(&cfg["collectiblePrepareGrade"]));
    }
    for attempt in 1..=attempts {
        ctx.checkpoint()?;
        let mut run = Run::new(ctx, theme, prep.clone(), Play::Exp, opening, true);
        ctx.detail(format!(
            "第 {attempt}/{attempts} 次准备局，目标为通过前两层"
        ));
        explore(ctx, &mut run, all, None, attempt, attempts)?;
        let prepared = run.stats.prepared;
        let stopped = totals.record(ctx, run.stats, opening);
        if prepared || stopped || passed_two_zones(&ctx.data, text(&theme["id"])) {
            break;
        }
    }
    Ok(())
}

fn post_run_rewards(
    ctx: &mut Context,
    all: &[&Value],
    theme: &'static Value,
    cfg: &Value,
) -> Result<usize> {
    if ctx.dry
        || cfg["claimRewards"] == false
        || cfg["claimAfterRun"] != true
        || active(&ctx.data).is_some()
        || !all
            .iter()
            .any(|theme| !status::claimable(&ctx.data, theme).is_empty())
    {
        return Ok(0);
    }
    ctx.checkpoint()?;
    let run = Run::new(
        ctx,
        theme,
        cfg.clone(),
        Play::Exp,
        &Opening::default(),
        false,
    );
    ctx.detail("按 claimAfterRun 配置创建领奖专用对局");
    run::create(ctx, &run, None, 1)?;
    let claimed = claim_rewards(ctx, all)?;
    abandon(ctx)?;
    ctx.detail("已放弃并结算领奖专用对局");
    Ok(claimed)
}

pub(crate) fn roguelike(ctx: &mut Context) -> Result<String> {
    let cfg = config(ctx);
    let all = themes()?;
    let theme = selected_theme(&all, &cfg["theme"])?;
    status::report(ctx, &all);
    if cfg["autoRun"] != true {
        if cfg["claimRewards"] == false {
            return Ok("自动探索与领奖均已关闭，已检查各主题进度".into());
        }
        let pending: usize = all
            .iter()
            .map(|t| status::claimable(&ctx.data, t).len())
            .sum();
        let claimed = claim_rewards(ctx, &all)?;
        ctx.metrics["roguelike"] = json!({"claimable":pending, "claimed":claimed});
        return Ok(if ctx.dry {
            format!("[演练] 可领 {pending} 项主题等级奖励")
        } else if pending == 0 {
            "没有可领的主题等级奖励".into()
        } else {
            format!("已领取 {claimed}/{pending} 项主题等级奖励")
        });
    }
    let play = Play::parse(&cfg);
    if play == Play::FindPlaytime {
        return Ok("常乐节点需要洞内寻路，原版协议自动探索未提供该玩法，未开局".into());
    }
    ensure!(
        play != Play::Collapse || theme["id"] == "rogue_3",
        "刷坍缩范式只适用于萨米（rogue_3）"
    );
    let mut opening = Opening::choose(ctx, &cfg, theme, play)?;
    let max_runs = play.max_runs(&cfg, theme, opening.enabled)?;
    let mut totals = Totals::default();
    if active(&ctx.data).is_some() {
        if cfg["abandonExisting"] == true {
            if ctx.dry {
                return Ok("[演练] 将按配置放弃并结算已有对局，再开新局".into());
            }
            abandon(ctx)?;
            ctx.detail("已按配置放弃并结算已有对局");
        } else if cfg["continueExisting"] == false {
            return Ok("已有进行中的对局，按 continueExisting=false 跳过".into());
        }
    }
    let existing = active(&ctx.data).map(str::to_owned);
    let id = text(&theme["id"]);
    if opening.enabled && existing.as_deref().is_some_and(|live| live != BLACKSTREAM) {
        return Ok("现有对局不是黑流树海，无战斗策略已保留该局并停止".into());
    }
    ctx.detail(format!(
        "{} {}，模式 {}，最多 {max_runs} 局，每局上限 {} 步",
        text(&theme["name"]),
        play.name(),
        play.server_mode(&cfg),
        bounded(&cfg["maxSteps"], 400, 10, 1000)
    ));
    let only = opening.enabled && cfg["battleFreePrepareOnly"] == true;
    if only || (play == Play::Collectible && existing.is_none() && !passed_two_zones(&ctx.data, id))
    {
        ensure!(
            only || cfg["collectiblePrepare"] != false,
            "行动奖励尚未解锁，需先通过两层后再刷开局"
        );
        prepare(ctx, &all, theme, &cfg, &mut opening, &mut totals, only)?;
        if ctx.dry || active(&ctx.data).is_some() {
            return Ok(totals.report(ctx, theme, play, &opening));
        }
        if only {
            let prep = totals.runs.last().context("没有准备局记录")?;
            ensure!(
                prep.prepared && prep.abandoned,
                "无战斗准备局未到第 3 层，{}",
                prep.reason
            );
            totals.stop = "准备局已到第 3 层并结算".into();
            return Ok(totals.report(ctx, theme, play, &opening));
        }
        ensure!(
            passed_two_zones(&ctx.data, id),
            "准备局尚未解锁行动奖励，未检测到通过两层的记录"
        );
    }
    let (tier, max) = level(&ctx.data, theme);
    if cfg["stopAtMaxLevel"] == true && max > 0 && tier >= max {
        totals.stop = format!("主题战令已满级（{tier}/{max}），不再自动探索");
        return Ok(totals.report(ctx, theme, play, &opening));
    }
    for index in 1..=max_runs {
        ctx.checkpoint()?;
        let live = active(&ctx.data);
        let target_theme = if let Some(id) = live {
            all.iter()
                .copied()
                .find(|t| t["id"] == id)
                .context("当前对局缺少对应的主题数据")?
        } else {
            theme
        };
        if live.is_none() && (index > 1 || cfg["battleFreeBankToMax"] == true) {
            if let Some(reason) = reached(&ctx.data, theme, &cfg, totals.invested) {
                totals.stop = reason;
                break;
            }
        }
        let mut preset = None;
        if let Some((list, key, iterate)) = play.preset_keys() {
            if index > 1 && cfg[iterate] == false {
                totals.stop = format!("已按 {iterate}=false 完成单个预设");
                break;
            }
            if live.is_none() {
                let requested = text(&cfg["predefinedId"]);
                let rewards = &outer(&ctx.data, id)[key]["reward"];
                let item = rows(&theme[list]).iter().find(|t| {
                    if requested.is_empty() {
                        !truthy(&rewards[text(&t["id"])])
                    } else {
                        t["id"] == requested
                    }
                });
                let Some(item) = item else {
                    ensure!(requested.is_empty(), "没有预设 {requested}");
                    totals.stop = format!("{}已全部完成", play.name());
                    break;
                };
                preset = Some(
                    item["id"]
                        .as_str()
                        .filter(|id| !id.is_empty())
                        .context("预设缺少 ID，已停止开局")?,
                );
                ctx.detail(format!(
                    "第 {index} 局{}「{}」",
                    play.name(),
                    text(&item["name"])
                ));
            }
        }
        let mut run_cfg = cfg.clone();
        if let Some(limit) = cfg["investCount"].as_i64() {
            run_cfg["investCount"] = json!((limit - totals.invested).max(1));
        }
        let mut run = Run::new(ctx, target_theme, run_cfg, play, &opening, false);
        explore(ctx, &mut run, &all, preset, index, max_runs)?;
        if totals.record(ctx, run.stats, &mut opening) {
            break;
        }
        if let Some(reason) = reached(&ctx.data, theme, &cfg, totals.invested) {
            totals.stop = reason;
            break;
        }
    }
    match post_run_rewards(ctx, &all, theme, &cfg) {
        Ok(claimed) => totals.claimed += claimed,
        Err(error) => {
            ctx.checkpoint()?;
            ctx.detail(format!("结算后领奖失败（{error}），已完成的对局不受影响"));
        }
    }
    Ok(totals.report(ctx, theme, play, &opening))
}
