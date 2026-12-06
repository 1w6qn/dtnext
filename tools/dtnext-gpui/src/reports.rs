use crate::{Desktop, backend, pages};
use anyhow::Result;
use serde_json::Value;
use std::{path::Path, process::ExitStatus};

#[derive(Clone, Copy)]
pub(crate) enum Report {
    Preview,
    Solver,
    Planner,
    OnSuccess(fn(&mut Desktop, &Value) -> Result<Vec<String>>),
}

#[derive(Clone, Copy)]
pub(crate) enum Output {
    BuildLog,
    Json(Report),
}

impl Output {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::BuildLog => "build.stdout.log",
            Self::Json(_) => "report.json",
        }
    }

    pub fn finish(self, desktop: &mut Desktop, path: &Path, exit: ExitStatus) {
        let report = match self {
            Self::BuildLog => {
                desktop.tasks.status = if exit.success() {
                    "离线构建完成。".into()
                } else {
                    format!("离线构建失败：{exit}，详情见工具日志。")
                };
                return;
            }
            Self::Json(report) => report,
        };

        let lines = backend::read_json(path, 24 * 1024 * 1024).and_then(|json| match report {
            Report::Solver => {
                let lines = pages::solver::result(&json)?;
                desktop.tasks.visual = crate::visual::Visual::solver(&json);
                Ok(lines)
            }
            Report::Planner if exit.success() => {
                let lines = pages::planner::result(&json)?;
                desktop.tasks.visual = crate::visual::Visual::planner(&json);
                Ok(lines)
            }
            Report::OnSuccess(apply) if exit.success() => apply(desktop, &json),
            _ => Ok(preview(&json, 120)),
        });
        match lines {
            Ok(lines) => {
                desktop.tasks.lines = lines;
                desktop.tasks.status = if matches!(report, Report::Solver) {
                    "原生求解已结束。".into()
                } else if exit.success() {
                    "报告已生成。".into()
                } else {
                    format!("工具退出：{exit}")
                }
            }
            Err(e) => {
                desktop.tasks.status = if !exit.success() {
                    desktop
                        .tasks
                        .lines
                        .iter()
                        .rev()
                        .find(|line| !line.trim().is_empty())
                        .map(|line| format!("执行失败 · {line}"))
                        .unwrap_or_else(|| format!("工具退出 {exit}，{e:#}"))
                } else {
                    format!("无法读取结果：{e:#}")
                };
            }
        }
    }
}

pub(crate) fn preview(v: &serde_json::Value, count: usize) -> Vec<String> {
    serde_json::to_string_pretty(v)
        .unwrap_or_default()
        .lines()
        .take(count)
        .map(str::to_owned)
        .collect()
}
