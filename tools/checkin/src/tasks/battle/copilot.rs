use crate::{config, data::table, protocol, tasks::Context};
use anyhow::{ensure, Context as ErrorContext, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

mod roster;
mod timeline;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default().trim()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn number(v: &Value, fallback: i64) -> i64 {
    v.as_f64().map_or(fallback, |n| n as i64)
}

fn parse(value: &Value) -> Result<Value> {
    if let Some(text) = value.as_str() {
        Ok(serde_json::from_str(
            text.trim_start_matches('\u{feff}').trim(),
        )?)
    } else {
        Ok(value.clone())
    }
}

fn station(link: &str) -> Result<Value> {
    let id = link.strip_prefix("maa://").unwrap_or(link);
    ensure!(
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()),
        "作业站只接受数字 ID 或 maa://数字"
    );
    let base =
        std::env::var("CHECKIN_COPILOT_STATION").unwrap_or_else(|_| "https://prts.maa.plus".into());
    let url = format!("{}/copilot/get/{id}", base.trim_end_matches('/'));
    let request = protocol::client()?
        .get(url)
        .header("accept", "application/json")
        .header("user-agent", "ark_auto/0.1");
    let body = protocol::request(request, "获取 MAA 作业")?;
    if let Some(code) = body["status_code"].as_i64() {
        ensure!(
            code == 200,
            "作业站状态码 {code}，{}",
            text(&body["message"])
        );
    }
    let data = body.get("data").filter(|v| v.is_object()).unwrap_or(&body);
    let source = data
        .get("content")
        .or_else(|| body.get("content"))
        .unwrap_or(data);
    parse(source)
}

fn load(ctx: &mut Context, source: &Value) -> Result<Value> {
    let file = text(&source["file"]);
    let inline = &source["json"];
    let has_json = inline.is_object() || !text(inline).is_empty();
    let link = text(&source["maaLink"]);
    let count = [!file.is_empty(), has_json, !link.is_empty()]
        .into_iter()
        .filter(|b| *b)
        .count();
    ensure!(count > 0, "未提供 file、json 或 maaLink");
    if count > 1 {
        ctx.detail("MAA 作业来源有多个，按文件、内联 JSON、作业站的顺序取第一项")
    }
    let plan = if !file.is_empty() {
        config::load(Path::new(file))?
    } else if has_json {
        parse(inline)?
    } else {
        ensure!(!ctx.dry && !ctx.offline(), "演练时不访问作业站");
        ctx.checkpoint()?;
        station(link)?
    };
    ensure!(plan.is_object(), "MAA 作业须为 JSON 对象");
    ensure!(!text(&plan["stage_name"]).is_empty(), "作业缺少 stage_name");
    ensure!(plan["actions"].is_array(), "作业缺少 actions 数组");
    Ok(plan)
}

fn resolve(label: &str) -> Result<&str> {
    let table = table("stages")?.as_object().context("关卡表无效")?;
    for key in std::iter::once(label).chain(
        label
            .rsplit_once("level_")
            .map(|(_, id)| id)
            .filter(|id| !id.is_empty()),
    ) {
        if table.contains_key(key) {
            return Ok(key);
        }
        for column in [0usize, 1] {
            if let Some((id, _)) = table
                .iter()
                .filter(|(_, row)| row[column] == key)
                .min_by_key(|(id, _)| id.ends_with("#f#"))
            {
                return Ok(id);
            }
        }
    }
    anyhow::bail!("未收录作业关卡 {label}")
}

#[derive(Default)]
struct Notes(Vec<String>);

impl Notes {
    fn add(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.0.contains(&message) {
            self.0.push(message)
        }
    }

    fn report(self, ctx: &mut Context) {
        let other = self.0.len().saturating_sub(5);
        for note in self.0.into_iter().take(5) {
            ctx.detail(format!("作业提示：{note}"))
        }
        if other > 0 {
            ctx.detail(format!("另有 {other} 条作业提示"))
        }
    }
}

fn build(
    ctx: &mut Context,
    source: &Value,
    stage: &str,
    log: &Value,
    notes: &mut Notes,
) -> Result<Value> {
    let plan = load(ctx, source)?;
    let wanted = text(&plan["stage_name"]);
    let target = resolve(wanted)?;
    ensure!(
        target == stage,
        "作业关卡 {target} 与本次作战 {stage} 不一致"
    );
    let board = &table("stage-battles")?[stage];
    ensure!(board.is_object(), "{stage} 没有战斗数据");
    let mut team = roster::Team::select(ctx, &plan, notes)?;
    let queue = timeline::Queue::build(&plan, board, text(&source["coordinates"]), &team, notes)?;
    if queue.daemon {
        for op in &mut team.squad {
            if number(&op["skillUsage"], 0) == 0 {
                op["skillUsage"] = json!(1);
            }
        }
    }
    let title = text(&plan["doc"]["title"]);
    let title = if title.is_empty() {
        String::new()
    } else {
        format!("「{title}」")
    };
    ctx.detail(format!(
        "使用 MAA 作业{title}，{wanted} 对应 {stage}，编队 {} 人，{}",
        team.squad.len(),
        queue.describe()
    ));
    let journal = &log["journal"];
    Ok(
        json!({"squad":team.squad, "ops":queue.ops, "metadata":journal["metadata"], "randomSeed":journal["randomSeed"]}),
    )
}

pub(super) fn apply(ctx: &mut Context, stage: &str, log: &Value) -> Result<Option<Value>> {
    let source = ctx.plan["copilot"].clone();
    if !source.is_object() {
        return Ok(None);
    }
    let mut notes = Notes::default();
    let result = build(ctx, &source, stage, log, &mut notes);
    notes.report(ctx);
    ctx.checkpoint()?;
    match result {
        Ok(input) => Ok(Some(input)),
        Err(error) => {
            ctx.detail(format!("MAA 作业未套用，{error:#}，沿用录像"));
            Ok(None)
        }
    }
}
