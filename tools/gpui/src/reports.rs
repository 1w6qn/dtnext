use crate::{Desktop, backend, pages};
use anyhow::Result;
use serde_json::Value;
use std::{io::Write, path::Path, process::ExitStatus};

pub(crate) const REPORT_READY: &str = "报告已生成。";

#[derive(Clone, Copy)]
pub(crate) enum Report {
    Preview,
    Planner,
    OnSuccess(fn(&mut Desktop, &Value) -> Result<Vec<String>>),
    OnResult(fn(&mut Desktop, &Value, bool) -> Result<Vec<String>>),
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

    pub fn load(self, path: &Path) -> Option<Result<Value>> {
        match self {
            Self::BuildLog => None,
            Self::Json(_) => Some(backend::read_json(path, 24 * 1024 * 1024)),
        }
    }

    pub fn finish(self, desktop: &mut Desktop, json: Option<Result<Value>>, exit: ExitStatus) {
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

        let lines = json.unwrap_or_else(|| Err(anyhow::anyhow!("工具没有返回报告"))).and_then(|json| match report {
            Report::Planner if exit.success() => {
                let lines = pages::planner::result(&json)?;
                desktop.tasks.visual = crate::visual::Visual::planner(&json);
                Ok(lines)
            }
            Report::OnSuccess(apply) if exit.success() => apply(desktop, &json),
            Report::OnResult(apply) => apply(desktop, &json, exit.success()),
            _ => Ok(preview(&json, 120)),
        });
        match lines {
            Ok(lines) => {
                desktop.tasks.lines = lines;
                desktop.tasks.status = if exit.success() {
                    REPORT_READY.into()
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

/// Serialize directly into a bounded preview rather than formatting the whole report.
pub(crate) fn preview(v: &Value, count: usize) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    let mut writer = PreviewWriter {
        bytes: Vec::new(),
        lines: 1,
        line_bytes: 0,
        max_lines: count.saturating_sub(1).max(1),
        truncated: false,
    };
    let _ = serde_json::to_writer_pretty(&mut writer, v);
    let mut lines: Vec<_> = String::from_utf8_lossy(&writer.bytes)
        .lines().map(str::to_owned).collect();
    if writer.truncated {
        if lines.len() >= count {
            lines.truncate(count - 1);
        }
        lines.push("…预览已截断，完整内容见报告文件。".into());
    }
    lines
}

struct PreviewWriter {
    bytes: Vec<u8>,
    lines: usize,
    line_bytes: usize,
    max_lines: usize,
    truncated: bool,
}

impl Write for PreviewWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        for byte in buf {
            if self.bytes.len() >= 16 * 1024
                || (*byte == b'\n' && self.lines >= self.max_lines)
                || (*byte != b'\n' && self.line_bytes >= 512)
            {
                self.truncated = true;
                return Err(std::io::Error::other("preview limit reached"));
            }
            self.bytes.push(*byte);
            if *byte == b'\n' {
                self.lines += 1;
                self.line_bytes = 0;
            } else {
                self.line_bytes += 1;
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}