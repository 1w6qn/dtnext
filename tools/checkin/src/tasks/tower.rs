use crate::{data::table, tasks::Context};
use anyhow::{ensure, Context as ErrorContext, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
};

mod buffs;
mod expedition;
mod season;
mod squad;
mod strategy;

fn entries(value: &Value) -> impl Iterator<Item = (&str, &Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, row)| (id.as_str(), row))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default().trim()
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    list(value).iter().map(text).filter(|s| !s.is_empty())
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

fn bounded(value: &Value, default: i64, min: i64, max: i64) -> usize {
    value.as_i64().unwrap_or(default).clamp(min, max) as usize
}

fn yes(value: &Value) -> bool {
    value == true || value == 1
}

fn sorted_ids(rows: &Value) -> Vec<&str> {
    let mut ids: Vec<_> = entries(rows).map(|(id, _)| id).collect();
    ids.sort_by_key(|&id| (rows[id]["sortId"].as_i64().unwrap_or(i64::MAX), id));
    ids
}

struct Tower {
    data: &'static Value,
    chars: &'static Value,
    items: &'static Value,
    config: Value,
    plan: Value,
    probe: Option<PathBuf>,
}

impl Tower {
    fn load(ctx: &mut Context) -> Result<Self> {
        let data = table("climb-tower")?;
        ensure!(
            entries(&data["towers"]).next().is_some(),
            "保全派驻数据表为空"
        );
        let config = ctx.config["tower"].clone();
        let probe = std::env::var("CHECKIN_TOWER_PROBE")
            .ok()
            .filter(|p| !p.trim().is_empty())
            .or_else(|| config["probeFile"].as_str().map(str::to_owned))
            .filter(|p| !p.trim().is_empty())
            .map(|p| PathBuf::from(p.trim()));
        let plan = strategy::load_plan(ctx, &config["plan"]);
        Ok(Self {
            data,
            chars: table("character_table")?,
            items: &table("item_table")?["items"],
            config,
            plan,
            probe,
        })
    }

    fn season(&self, now: i64) -> &Value {
        entries(&self.data["seasonInfos"])
            .map(|(_, row)| row)
            .find(|row| {
                row["startTs"]
                    .as_i64()
                    .zip(row["endTs"].as_i64())
                    .is_some_and(|(start, end)| (start..=end).contains(&now))
            })
            .unwrap_or(&Value::Null)
    }

    fn name<'a>(&self, tower: &'a str) -> &'a str {
        self.data["towers"][tower]["name"]
            .as_str()
            .unwrap_or(tower)
            .trim()
    }

    fn item<'a>(&self, item: &'a str) -> &'a str {
        self.items[item]["name"].as_str().unwrap_or(item)
    }

    fn snapshot(&self, ctx: &mut Context, label: &str) {
        let Some(path) = &self.probe else { return };
        if ctx.dry || ctx.data["tower"].is_null() {
            return;
        }
        let write = (|| -> Result<()> {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(parent)?;
            }
            let timestamp =
                chrono::DateTime::from_timestamp(ctx.now(), 0).context("采集时间无效")?;
            let row = json!({
                "ts": timestamp.to_rfc3339(), "label": label, "pushStatus": ctx.data["pushFlags"]["status"],
                "tower": ctx.data["tower"],
            });
            writeln!(
                OpenOptions::new().create(true).append(true).open(path)?,
                "{row}"
            )?;
            Ok(())
        })();
        if let Err(error) = write {
            ctx.detail(format!("保全派驻状态采集失败，{error:#}"));
        }
    }

    fn post(&self, ctx: &mut Context, path: &str, body: Value) -> Result<Value> {
        ctx.checkpoint()?;
        let response = ctx.post(path, body)?;
        self.snapshot(ctx, path);
        Ok(response)
    }

    fn refresh(&self, ctx: &mut Context) -> Result<()> {
        ctx.checkpoint()?;
        if let Err(error) = ctx.sync() {
            ctx.checkpoint()?;
            ctx.detail(format!(
                "同步保全派驻进度失败，继续使用已合并的增量，{error:#}"
            ));
        } else {
            self.snapshot(ctx, "syncData");
        }
        Ok(())
    }
}

pub(crate) fn tower(ctx: &mut Context) -> Result<String> {
    if ctx.config["enableTower"] != true {
        return Ok("保全派驻未开启".into());
    }
    let tower = Tower::load(ctx)?;
    tower.snapshot(ctx, "start");
    let season = season::describe(ctx, &tower);
    let opening = strategy::Opening::resolve(ctx, &tower);
    let mut rewards = season::Rewards::default();
    rewards.claim(ctx, &tower)?;
    let sweep = season::sweep(ctx, &tower, &opening)?;
    let mut parts = vec![format!("保全派驻 {season}")];
    let auto = tower.config["autoBattle"] == true;
    if auto || ctx.dry {
        opening.describe(ctx, &tower);
    }
    let battle = if auto && tower.config["simulateBattle"] == false {
        Some("已关闭战斗模拟，跳过自动作战，不提交空战报".to_owned())
    } else if auto && opening.levels.is_empty() {
        Some("目标塔没有可用关卡，保留当前对局".into())
    } else if auto && opening.missing_battle(ctx)? {
        Some("缺少战斗数据，保留当前对局".into())
    } else if auto && ctx.dry {
        Some(format!(
            "演练计划作战 {} 层，每层先模拟判胜",
            opening.levels.len()
        ))
    } else if auto {
        ctx.detail("逐层模拟采用当前持有的干员和神卡，接力、主动装置按可量化效果估算，未模拟抽卡及调度过程");
        let result = expedition::run(ctx, &tower, &opening, &mut rewards);
        if result.is_err() {
            tower.refresh(ctx)?;
        }
        Some(result?)
    } else {
        None
    };
    if !ctx.dry && (!auto || tower.config["simulateBattle"] == false) {
        tower.refresh(ctx)?;
    }
    parts.push(rewards.summary(&tower, ctx.dry));
    if let Some(message) = sweep {
        parts.push(message)
    }
    if let Some(message) = battle {
        parts.push(message)
    }
    if ctx.dry {
        parts.push("演练 0 请求".into())
    }
    tower.snapshot(ctx, "end");
    Ok(parts.join("，"))
}
