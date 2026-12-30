use anyhow::{bail, ensure, Result};
use serde_json::{json, Value};

use super::{
    active, current, map, pairs, plan, rows, run, selected_theme, text, themes, Action, Context,
    Opening, Play, Run,
};

fn resolve_pending(ctx: &mut Context, run: &mut Run, limit: i64) -> Result<()> {
    let initial = run.stats.steps;
    let mut refreshes = 0;
    while run.stats.steps - initial < limit {
        ctx.checkpoint()?;
        if active(&ctx.data).is_none() {
            return Ok(());
        }
        let game = current(&ctx.data);
        if game["player"]["state"] == "WAIT_MOVE" && rows(&game["player"]["pending"]).is_empty() {
            if !ctx.dry && pairs(map::nodes(game)).next().is_none() && refreshes < 5 {
                refreshes += 1;
                ctx.sync()?;
                continue;
            }
            return Ok(());
        }
        let action = plan::next(game, run);
        run.flush_notes(ctx);
        if action.movement() {
            return Ok(());
        }
        if let Action::Halt(_, reason) | Action::GiveUp(reason) = &action {
            ctx.detail(format!("{reason}，手动模式保留对局"));
            return Ok(());
        }
        if !run::perform(ctx, run, &action, 1, 1)? || ctx.dry {
            return Ok(());
        }
        ctx.detail(format!("已处理{}", action.label()));
    }
    ctx.detail(format!("连续处理待办达到 {limit} 步，已停止"));
    Ok(())
}

pub(crate) fn manual(ctx: &mut Context, request: &Value) -> Result<String> {
    ctx.checkpoint()?;
    let action = text(&request["action"]);
    let existing = active(&ctx.data);
    match action {
        "start" => ensure!(
            existing.is_none(),
            "已有进行中的对局，请先结算或明确选择放弃"
        ),
        "move" | "advance" | "abandon" => ensure!(existing.is_some(), "当前没有进行中的对局"),
        _ => bail!("不支持的手动探索动作 {action}"),
    }
    let mut cfg = ctx.config["roguelike"].clone();
    if !cfg.is_object() {
        cfg = json!({});
    }
    cfg["invest"] = json!(false);
    if action == "start" {
        ensure!(
            request["predefinedId"].is_null() || request["predefinedId"] == "",
            "手动开局使用常规模式，不能指定小队或调查预设"
        );
        cfg["mode"] = json!("NORMAL");
        cfg["strategy"] = json!("battle");
        for key in ["theme", "band", "modeGrade"] {
            if !request[key].is_null() {
                cfg[key] = request[key].clone();
            }
        }
    }
    let all = themes()?;
    if action == "abandon" {
        let id = text(&current(&ctx.data)["game"]["theme"]);
        let name = all
            .iter()
            .find(|t| t["id"] == id)
            .map_or(id, |t| text(&t["name"]))
            .to_owned();
        ctx.metrics["roguelike"] = json!({"themeId":id, "themeName":name});
        run::abandon(ctx)?;
        return Ok(if ctx.dry {
            format!("[演练] 将放弃并结算{name}")
        } else {
            format!("已放弃并结算{name}")
        });
    }
    let id = if existing.is_some() {
        &current(&ctx.data)["game"]["theme"]
    } else {
        &cfg["theme"]
    };
    let theme = selected_theme(&all, id)?;
    let name = text(&theme["name"]);
    ctx.metrics["roguelike"] = json!({"themeId":theme["id"], "themeName":name});
    let mut run = Run::new(ctx, theme, cfg, Play::Exp, &Opening::default(), false);
    if action == "start" {
        run::create(ctx, &run, None, 1)?;
        if ctx.dry {
            return Ok(format!("[演练] 将手动开启{name}"));
        }
    } else if action == "move" {
        let step = map::manual(current(&ctx.data), &request["to"])?;
        ensure!(step.movement(), "{}", step.label());
        if !run::perform(ctx, &mut run, &step, 1, 1)? {
            return Ok("未获得开战许可或未启用模拟，保留当前对局".into());
        }
        if ctx.dry {
            return Ok(format!("[演练] 将{}", step.label()));
        }
        ctx.detail(format!("已{}", step.label()));
        if step.starts_battle() {
            ensure!(
                run::perform(ctx, &mut run, &Action::BattleFinish, 1, 1)?,
                "尚未结算战斗"
            );
            ctx.detail("已按本场模拟结果完成战斗结算");
        }
    }
    resolve_pending(ctx, &mut run, if action == "move" { 30 } else { 40 })?;
    if ctx.dry {
        return Ok("[演练] 已检查当前待办事件".into());
    }
    let state = if active(&ctx.data).is_some() {
        run::snapshot(&ctx.data)
    } else {
        "对局已结束".into()
    };
    ctx.metrics["roguelike"]["steps"] = json!(run.stats.steps);
    ctx.metrics["roguelike"]["battles"] = json!(run.stats.battles);
    Ok(format!(
        "{name} 手动探索已处理 {} 步，{state}",
        run.stats.steps
    ))
}
