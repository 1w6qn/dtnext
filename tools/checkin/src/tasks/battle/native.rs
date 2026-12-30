use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};

use crate::tasks::{simulation, Context};

const DEFAULT_STAGE: &str = "main_01-07";

fn options(config: &Value, stage: &str) -> Result<Value> {
    let experimental = config["experimental"] == true;
    let allowed = config["stages"]
        .as_array()
        .filter(|list| !list.is_empty())
        .map_or(stage == DEFAULT_STAGE, |list| {
            list.iter().any(|entry| entry == stage)
        });
    ensure!(allowed, "{stage} 未列入 battlePlan.native.stages");
    ensure!(
        experimental || stage == DEFAULT_STAGE,
        "关卡 {stage} 需要启用 battlePlan.native.experimental"
    );
    ensure!(
        !experimental || config["dbProfile"].is_null() || config["dbProfile"] == "full",
        "实验模式要求 dbProfile=full"
    );
    let upper = if experimental { 108_000 } else { 18_000 };
    let integer = |key: &str, default: u64, min: u64, max: u64| -> Result<u64> {
        if config[key].is_null() {
            return Ok(default);
        }
        config[key]
            .as_u64()
            .filter(|v| (min..=max).contains(v))
            .with_context(|| format!("battlePlan.native.{key} 必须为 {min} 到 {max} 的整数"))
    };
    let ticks = integer("maxTicks", upper, 4, upper)?;
    let timeout = integer("timeoutSeconds", 90, 2, 120)?;
    Ok(json!({"strictReplay":true, "beginTs":0, "maxTicks":ticks, "timeoutSeconds":timeout}))
}

fn align_operations(journal: &Value, result: &Value) -> Result<usize> {
    ensure!(
        result["pendingActions"] == 0 && result["skippedActions"] == 0,
        "仍有未执行的录像动作"
    );
    let recorded = journal["logs"]
        .as_array()
        .or_else(|| journal["log"].as_array())
        .context("录像缺少操作记录")?;
    let mut expected: Vec<_> = recorded
        .iter()
        .filter_map(|op| {
            let kind = match op["op"].as_i64() {
                Some(0) => "deploy",
                Some(1) => "skill",
                Some(2) => "retreat",
                _ => match op["kind"].as_str()? {
                    kind @ ("deploy" | "skill" | "retreat" | "reset" | "skillusage") => kind,
                    _ => return None,
                },
            };
            let time = op["time"]
                .as_f64()
                .unwrap_or_else(|| op["timestamp"].as_f64().unwrap_or(0.0) / 1000.0);
            Some((time, kind, op))
        })
        .collect();
    expected.sort_by(|a, b| a.0.total_cmp(&b.0));
    let actual = result["ops"].as_array().context("模拟器缺少已执行动作")?;
    ensure!(
        !expected.is_empty() && expected.len() == actual.len(),
        "录像动作数量与执行记录不符"
    );
    for ((time, kind, op), action) in expected.into_iter().zip(actual) {
        ensure!(action["kind"] == kind, "录像动作顺序不符");
        if let Some(id) = op["signiture"]["charId"]
            .as_str()
            .or_else(|| op["charId"].as_str())
            .filter(|s| !s.is_empty())
        {
            ensure!(action["charId"] == id, "录像动作关联干员不符");
        }
        let at = action["time"].as_f64().context("缺少动作执行时间")?;
        ensure!(
            (time - at).abs() <= 0.500_001,
            "动作执行时间偏差超出模拟步长"
        );
        if kind == "deploy" {
            for key in ["row", "col"] {
                let coordinate = op["pos"][key]
                    .as_i64()
                    .or_else(|| op[key].as_i64())
                    .context("缺少部署坐标")?;
                ensure!(action[key] == coordinate, "录像部署坐标不符");
            }
        }
    }
    Ok(actual.len())
}

fn simulate(ctx: &mut Context, stage: &str, log: &Value, opts: &Value) -> Result<Value> {
    let journal = &log["journal"];
    let meta = &journal["metadata"];
    ensure!(meta["stageId"] == stage, "录像关卡不匹配");
    ensure!(
        journal["squad"]
            .as_array()
            .is_some_and(|s| s.iter().any(Value::is_object)),
        "缺少录像编队"
    );
    ensure!(
        journal["logs"]
            .as_array()
            .or_else(|| journal["log"].as_array())
            .is_some_and(|v| !v.is_empty()),
        "缺少录像动作，无法严格重放"
    );
    let elapsed = meta["standardPlayTime"].as_f64().context("缺少录像时长")?;
    let elapsed = if elapsed > 3600.0 {
        elapsed / 1000.0
    } else {
        elapsed
    };
    ensure!(
        elapsed > 0.0 && (elapsed * 30.0).round() <= opts["maxTicks"].as_f64().unwrap_or_default(),
        "录像时长无效或超过 maxTicks 预算"
    );
    let mode = if stage.starts_with("camp_") {
        "campaign"
    } else {
        "quest"
    };
    let mut result = simulation::solve(ctx, mode, stage, log, opts)?;
    let actions = align_operations(journal, &result)?;
    ensure!(result["win"] == true, "未通过模拟关卡");
    ensure!(
        result["killedEnemies"] == meta["killedEnemiesCnt"],
        "击杀数与录像不符"
    );
    ensure!(
        result["missedEnemies"] == meta["missedEnemiesCnt"].as_u64().unwrap_or(0),
        "漏怪数与录像不符"
    );
    ensure!(
        result["remainingLife"] == meta["remainingLifePoint"],
        "剩余生命与录像不符"
    );
    ensure!(
        result["completeTime"].as_f64() == Some(elapsed.ceil()),
        "完成时间与录像不符"
    );
    let origin = result["statsBeginTs"].as_i64().context("缺少统计起点")?;
    let mut stats = result["stats"].take();
    ensure!(
        stats["charStats"].is_array()
            && stats["enemyStats"].is_array()
            && stats["skillTrigStats"].is_array()
            && stats["totalDamage"].is_number()
            && stats["totalHeal"].is_number(),
        "模拟战斗统计不完整"
    );
    if origin != 0 {
        for row in stats["charList"]
            .as_object_mut()
            .context("缺少部署统计")?
            .values_mut()
        {
            let first = row[2][0].as_i64().context("缺少首次部署时刻")?;
            row[2][0] = json!(first - origin);
        }
    }
    ctx.detail(format!(
        "Rust 录像重放已核对 {actions} 个动作，击杀 {}，剩余生命 {}，时长 {elapsed:.3} 秒",
        result["killedEnemies"], result["remainingLife"]
    ));
    Ok(stats)
}

pub(super) fn replay(ctx: &mut Context, stage: &str, log: &Value) -> Result<Option<Value>> {
    let config = &ctx.plan["native"];
    if config["enabled"] != true {
        return Ok(None);
    }
    let fallback = config["fallback"] != false;
    let opts = match options(config, stage) {
        Ok(opts) => opts,
        Err(error) => {
            ctx.detail(format!("跳过严格录像重放（{error}）"));
            return Ok(None);
        }
    };
    ctx.detail("使用 Rust 离线模拟器严格重放录像，时间步长为 0.5 秒，结果可能与 IL2CPP 引擎有差异");
    match simulate(ctx, stage, log, &opts) {
        Ok(stats) => Ok(Some(stats)),
        Err(error) => {
            ctx.checkpoint()?;
            if !fallback {
                return Err(error.context("严格录像重放失败，已关闭回退，停止开战"));
            }
            ctx.detail(format!(
                "严格录像重放失败（{error}），按配置回退至常规战斗处理"
            ));
            Ok(None)
        }
    }
}
