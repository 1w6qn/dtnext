use super::{season::Rewards, strategy::Opening, *};
use crate::tasks::{battle, simulation};
use anyhow::bail;

fn state(ctx: &Context) -> &str {
    match text(&ctx.data["tower"]["current"]["status"]["state"]) {
        "" => "NONE",
        value => value,
    }
}

struct Layer {
    id: String,
    label: String,
    retries: usize,
}

fn next(ctx: &Context, tower: &Tower) -> Option<Layer> {
    let current = &ctx.data["tower"]["current"];
    let layers = list(&current["layer"]);
    let coord = current["status"]["coord"].as_u64().map(|n| n as usize);
    // 服务端以最后一层为结束条件，作业重排时仍需最后攻打。
    let (i, row) = layers
        .iter()
        .enumerate()
        .filter(|(_, row)| !yes(&row["pass"]))
        .min_by_key(|(i, row)| {
            let rank = tower
                .stage(text(&row["id"]))
                .map_or(usize::MAX, |(rank, _)| rank);
            (i + 1 == layers.len(), rank, Some(*i) != coord, *i)
        })?;
    let id = text(&row["id"]);
    if id.is_empty() {
        return None;
    }
    let name = tower.data["levels"][id]["name"].as_str().unwrap_or(id);
    let retries = bounded(&tower.config["retryTimes"], 0, 0, 3).max(
        tower
            .stage(id)
            .map_or(0, |(_, stage)| bounded(&stage["retry_times"], 0, 0, 3)),
    );
    Some(Layer {
        id: id.into(),
        label: format!("第 {}/{} 层 {name}", i + 1, layers.len()),
        retries,
    })
}

struct Expedition<'a> {
    tower: &'a Tower,
    opening: &'a Opening,
    rewards: &'a mut Rewards,
    remaining: usize,
    cleared: usize,
    failures: usize,
    tries: BTreeMap<String, usize>,
}

impl Expedition<'_> {
    fn action(&mut self, ctx: &mut Context, path: &str, body: Value) -> Result<Value> {
        ensure!(self.remaining > 0, "保全派驻动作数已达上限");
        self.remaining -= 1;
        self.tower.post(ctx, path, body)
    }

    fn settle(&mut self, ctx: &mut Context) -> Result<()> {
        self.action(ctx, "/tower/settleGame", json!({}))?;
        self.tower.refresh(ctx)?;
        self.rewards.claim(ctx, self.tower)
    }

    fn progress(&self) -> String {
        format!("通关 {}/{} 层", self.cleared, self.opening.levels.len())
    }

    fn leave(&self, ctx: &mut Context, reason: &str) -> Result<String> {
        self.tower.refresh(ctx)?;
        Ok(format!("{}，{reason}，已停止自动作战", self.progress()))
    }

    fn close(&mut self, ctx: &mut Context, reason: &str) -> Result<String> {
        if self.remaining == 0 {
            return self.leave(ctx, "动作数已达上限，对局保留");
        }
        self.settle(ctx)?;
        Ok(format!("{}，{reason}，已按进度结算", self.progress()))
    }

    fn submit(&mut self, ctx: &mut Context, id: &str, simulated: &Value) -> Result<()> {
        let begin = ctx.now();
        let start = self.action(ctx, "/tower/battleStart", json!({"stageId":id}))?;
        let body = battle::finish(ctx, "tower", simulated, text(&start["battleId"]), begin)?;
        self.action(ctx, "/tower/battleFinish", body)?;
        Ok(())
    }

    fn fight(&mut self, ctx: &mut Context, layer: Layer) -> Result<Option<String>> {
        let Layer { id, label, retries } = layer;
        let squad = squad::members(&ctx.data, self.tower, &self.opening.slots, true);
        let buffs = buffs::for_layer(ctx, self.tower, self.opening, &id, &squad);
        let simulated = match simulation::solve(ctx, "tower", &id, &squad, &buffs) {
            Ok(result) if result["win"] == true => result,
            Ok(_) => return self.close(ctx, &format!("{label} 模拟判负")).map(Some),
            Err(error) => {
                ctx.checkpoint()?;
                ctx.detail(format!("{label} 无法模拟，{error:#}"));
                return self
                    .leave(ctx, &format!("{label} 缺少可用模拟结果，对局保留"))
                    .map(Some);
            }
        };
        if let Err(error) = self.submit(ctx, &id, &simulated) {
            ctx.checkpoint()?;
            ctx.detail(format!("{label} 战斗请求失败，先同步确认进度，{error:#}"));
            ctx.sync().context("无法确认战斗是否已生效，保留当前对局")?;
        }
        let passed = list(&ctx.data["tower"]["current"]["layer"])
            .iter()
            .any(|row| row["id"] == id && yes(&row["pass"]));
        let after = state(ctx);
        if passed || after != "STANDBY" {
            self.failures = 0;
            self.tries.remove(&id);
            self.cleared += usize::from(passed);
            let result = if passed {
                "已通过"
            } else {
                "状态已推进"
            };
            ctx.detail(format!(
                "{label} {result}（{after}），累计{}",
                self.progress()
            ));
            return Ok(None);
        }
        self.failures += 1;
        let tries = self.tries.entry(id).or_default();
        *tries += 1;
        if self.failures >= 3 {
            let result = self.close(ctx, "连续三次战斗结算未通过")?;
            bail!("{result}")
        }
        if *tries > retries {
            return self
                .close(ctx, &format!("{label} 未通过，已用完 {retries} 次重试"))
                .map(Some);
        }
        ctx.detail(format!("{label} 结算未通过，重试 {tries}/{retries}"));
        Ok(None)
    }

    fn play(&mut self, ctx: &mut Context) -> Result<String> {
        let opening = self.opening;
        if state(ctx) != "NONE" {
            ctx.detail(format!(
                "发现未结束的保全对局（{}），先结算并补领",
                state(ctx)
            ));
            self.settle(ctx)
                .context("已有对局结算或补领失败，未开新局")?;
            ensure!(state(ctx) == "NONE", "结算后仍有对局，未开新局");
        }
        self.action(
            ctx,
            "/tower/createGame",
            json!({"tower":opening.id, "isHard": i64::from(opening.hard)}),
        )?;
        while self.remaining > 0 {
            ctx.checkpoint()?;
            let before = state(ctx).to_owned();
            let (path, body) = match before.as_str() {
                "NONE" => return self.leave(ctx, "对局已被重置，不重复建局"),
                "INIT_GOD_CARD" => ("/tower/initGodCard", json!({"godCardId":opening.main})),
                "INIT_BUFF" => (
                    "/tower/initGame",
                    json!({"strategy":"OPTIMIZE", "tactical":opening.tactical}),
                ),
                "INIT_CARD" => ("/tower/initCard", json!({"slots":opening.slots})),
                "STANDBY" => {
                    if self.remaining < 2 {
                        break;
                    }
                    let Some(layer) = next(ctx, self.tower) else {
                        return self.leave(ctx, "待战状态没有可打层，对局保留");
                    };
                    if let Some(message) = self.fight(ctx, layer)? {
                        return Ok(message);
                    }
                    continue;
                }
                "RECRUIT" => {
                    let halftime = ctx.data["tower"]["current"]["halftime"].clone();
                    let (body, detail) = squad::recruit(self.tower, &halftime)?;
                    self.action(ctx, "/tower/recruit", body)?;
                    ctx.detail(detail);
                    if state(ctx) == "RECRUIT"
                        && ctx.data["tower"]["current"]["halftime"] == halftime
                    {
                        return self.leave(ctx, "增调轮次与候选未变化，对局保留");
                    }
                    continue;
                }
                "SUB_GOD_CARD_RECRUIT" => {
                    if opening.sub.is_empty() {
                        return self.close(ctx, "没有可用副神卡");
                    }
                    (
                        "/tower/chooseSubGodCard",
                        json!({"subGodCardId":opening.sub}),
                    )
                }
                "END" => return self.close(ctx, "本局结束"),
                _ => return self.leave(ctx, &format!("未知状态 {before}，对局保留")),
            };
            self.action(ctx, path, body)?;
            if state(ctx) == before {
                return self.leave(ctx, &format!("{before} 状态未推进，对局保留"));
            }
        }
        self.leave(ctx, "剩余动作不足，对局保留")
    }
}

pub(super) fn run(
    ctx: &mut Context,
    tower: &Tower,
    opening: &Opening,
    rewards: &mut Rewards,
) -> Result<String> {
    let skip = if opening.id.is_empty() {
        "没有可用目标塔"
    } else if opening.main.is_empty() {
        "没有可用主神卡"
    } else if opening.slots.is_empty() {
        "没有可用干员"
    } else if list(&squad::members(&ctx.data, tower, &opening.slots, false)).is_empty() {
        "编队缺少模拟所需属性"
    } else {
        ""
    };
    if !skip.is_empty() {
        tower.refresh(ctx)?;
        return Ok(format!("{skip}，跳过自动作战"));
    }
    Expedition {
        tower,
        opening,
        rewards,
        remaining: bounded(&tower.config["maxActions"], 120, 10, 1000),
        cleared: 0,
        failures: 0,
        tries: BTreeMap::new(),
    }
    .play(ctx)
}
