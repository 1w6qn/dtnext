use anyhow::{bail, Result};
use serde_json::Value;

const PAGES: [(&str, &str, &str); 5] = [
    (
        "dashboard",
        "控制台",
        "查看今日进度，选择本次运行的账号和任务。",
    ),
    (
        "accounts",
        "账号与编排",
        "管理外部账号、任务开关、执行顺序和资源用量。",
    ),
    (
        "live",
        "实时模式",
        "登录后可连续操作同一账号，空闲时自动关闭会话。",
    ),
    ("runs", "运行记录", "检查每次运行的结果、奖励和失败原因。"),
    ("settings", "定时与通知", "安排每日计划，设置报告接收方式。"),
];

pub(super) fn render(path: &str, data: Value) -> Result<String> {
    let page = path
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default();
    let (title, note) = match page {
        "setup" => (
            "初始化控制台",
            "为这台设备设置管理账号。此密码只用于登录本机控制台。",
        ),
        "login" => ("登录控制台", "使用本机管理账号继续。"),
        _ => match PAGES.iter().find(|(p, _, _)| *p == page) {
            Some((_, title, note)) => (*title, *note),
            None => bail!("页面不存在"),
        },
    };
    let brand =
        r#"<div class="brand"><span class="mark" aria-hidden="true"></span>DoctorateNext</div>"#;
    let body = if matches!(page, "setup" | "login") {
        let setup = page == "setup";
        let confirm = if setup {
            r#"<label>再次输入密码<input required name="repeat" type="password" autocomplete="new-password"></label>"#
        } else {
            ""
        };
        let autocomplete = if setup {
            "new-password"
        } else {
            "current-password"
        };
        let action = if setup {
            "创建管理账号"
        } else {
            "登录"
        };
        format!(
            r#"<main class="entry"><form id="auth" class="box stack">{brand}<div><p class="overline">外部账号自动化</p><h1>{title}</h1><p>{note}</p></div>
            <label>管理用户名<input required name="username" autocomplete="username" value="admin" maxlength="128"></label>
            <label>管理密码<input required name="password" type="password" autocomplete="{autocomplete}" placeholder="至少 8 个字符" minlength="8" autofocus></label>{confirm}
            <button class="primary">{action}</button><span class="subtle">仅本机可访问 · 账号凭据加密保存在本地</span></form></main>"#
        )
    } else {
        let links = PAGES
            .iter()
            .enumerate()
            .map(|(i, (key, text, _))| {
                let active = if *key == page {
                    r#" aria-current="page""#
                } else {
                    ""
                };
                format!(r#"<a href="/{key}"{active}><span class="icon i{i}"></span>{text}</a>"#)
            })
            .collect::<String>();
        let summary = if page == "dashboard" {
            let c = |key: &str| data["counts"][key].as_u64().unwrap_or_default();
            let n = data["runningCount"].as_u64().unwrap_or_default();
            format!(
                r#"<section class="counters" aria-label="今天"><div>已完成<strong id="done">{}</strong></div><div>待执行<strong id="pending">{}</strong></div><div>有失败<strong id="failed">{}</strong></div><div>运行中<strong id="running">{n}</strong></div></section>"#,
                c("done"),
                c("pending"),
                c("failed")
            )
        } else {
            String::new()
        };
        format!(
            r#"<aside>{brand}<p class="nav-label">外部账号自动化</p><nav>{links}</nav><div class="foot"><span class="dot"></span>本机服务在线<button class="quiet" id="logout">退出登录</button></div></aside>
            <main><header><div><h1>{title}</h1><p>{note}</p></div><div id="toolbar" class="row"></div></header>{summary}
            <div id="content" class="stack" aria-live="polite"><p>正在读取…</p></div></main>"#
        )
    };
    Ok(format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
        <title>{title} · DoctorateNext</title><link rel="stylesheet" href="/ui.css"><script defer src="/ui.js"></script></head>
        <body data-page="{page}">{body}<div id="notice" role="status" hidden></div><dialog id="modal"></dialog></body></html>"#
    ))
}
