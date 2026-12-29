use super::*;

impl Action {
    pub(in crate::window) fn confirmation(&self, p: Palette) -> (&'static str, Div, &'static str) {
        let body = col().gap(px(12.)).text_color(p.text);
        match self {
            Self::Start(dir) => (
                tr("启动账号自动化"),
                body.child(dir.clone()).child(tr("将运行此目录里的 checkin。原有计划会立即检查，可能补跑错过的任务。关闭启动器后仍会定时运行。")),
                tr("启动服务"),
            ),
            Self::Stop(_) => (
                tr("停止账号自动化"),
                body.child(tr("将同时关闭实时会话、中断正在执行的任务并暂停定时计划。再次启动后恢复调度。")),
                tr("停止服务"),
            ),
            Self::Run { dry, accounts, tasks } => {
                let labels = |items: &[(String, String)]| {
                    items.iter().map(|v| v.1.as_str()).collect::<Vec<_>>().join("、")
                };
                let warning = if *dry {
                    tr("演练仍会登录外部账号并同步档案，可能影响其他设备的登录状态。")
                } else {
                    tr("将真实登录并按账号配置执行所选任务，可能消耗游戏资源或导致账号受限。请确认已获得账号授权。")
                };
                (
                    if *dry { tr("确认演练") } else { tr("确认正式运行") },
                    body.child(bold(tr("外部账号"), 16., p.muted)).child(labels(accounts))
                        .child(bold(tr("任务范围"), 16., p.muted)).child(labels(tasks))
                        .child(div().text_color(p.warning).child(warning)),
                    if *dry { tr("开始演练") } else { tr("正式运行") },
                )
            }
        }
    }
}

fn mark(selected: bool, p: Palette) -> Div {
    row()
        .justify_center()
        .size(px(19.))
        .flex_shrink_0()
        .rounded(px(5.))
        .border_1()
        .border_color(if selected { p.primary } else { p.border })
        .when(selected, |d| {
            d.bg(p.primary).child(icon("check", 14., p.on_primary))
        })
}

fn select(set: &mut HashSet<String>, id: &str) {
    if !set.remove(id) {
        set.insert(id.to_owned());
    }
}

impl Desktop {
    pub(in crate::window) fn checkin_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let state = &self.checkin;
        let host = state.host.as_ref();
        let running = host.is_some_and(|h| h.pid != 0);
        let title = heading(tr("账号自动化"), p)
            .when(!running, |d| {
                d.child(click(
                    "checkin-dir",
                    ghost("folder", tr("更改目录"), p.accent),
                    cx,
                    Self::checkin_folder,
                ))
            })
            .child(click(
                "checkin-refresh",
                ghost("refresh", tr("刷新状态"), p.accent),
                cx,
                |app, _, cx| {
                    if !app.jobs.busy() {
                        app.checkin_refresh(cx);
                    }
                },
            ));
        let mut page = col().w_full().child(title);
        let mut service = panel(p).p(px(18.)).gap(px(12.));
        let path = host.map(|h| h.root.clone()).unwrap_or_else(|| self.checkin_dir());
        let mut summary = col().flex_1().min_w_0().gap(px(5.));
        if let Some(h) = host {
            let name = if running {
                format!("checkin {}   ·   127.0.0.1:{}", h.version, h.port)
            } else {
                format!("checkin {}", h.version)
            };
            summary = summary.child(
                row()
                    .gap(px(14.))
                    .child(bold(name, 17., p.text).truncate())
                    .child(if running {
                        status(tr("运行中"), p.good)
                    } else {
                        status(tr("已停止"), p.muted)
                    }),
            );
        } else {
            summary = summary.child(bold("checkin", 18., p.text));
        }
        let mut top = row()
            .gap(px(14.))
            .when(!compact, |d| d.child(tile("pulse", 52., p)))
            .child(summary.child(label(path, 14., p.muted).truncate()));
        if let Some(h) = host {
            let request = if let Some(id) = &h.id {
                Action::Stop(id.clone())
            } else {
                Action::Start(h.root.clone())
            };
            top = top.child(click(
                "checkin-switch",
                if running {
                    secondary("stop", tr("停止服务"), p)
                } else {
                    primary("play", tr("启动服务"), p)
                },
                cx,
                move |app, _, _| app.dialog.show(Dialog::Checkin(request.clone())),
            ));
        }
        service = service.child(top);
        if let Some(error) = &state.error {
            service = service.child(div().text_color(p.danger).child(error.clone()));
        }
        if !running {
            return page.child(service)
                .child(section(tr("外部账号"), p))
                .child(panel(p).p(px(20.)).gap(px(10.))
                    .child(tr("支持官服、B 服、国际服、日服、韩服和森空岛。账号、排班、养成目标、任务编排和通知均沿用 checkin 配置。"))
                    .child(div().text_color(p.muted).child(tr("请选择已安装依赖的 checkin 目录，需 Node.js 22 或更高版本。启动时会检查已有定时计划。"))));
        }
        let mut links = row().flex_wrap().gap(px(9.));
        for (route, key, title) in [
            ("dashboard", "external", "控制台"),
            ("accounts", "users", "账号与编排"),
            ("live", "pulse", "实时模式"),
            ("runs", "layers", "运行记录"),
            ("settings", "settings", "定时与通知"),
        ] {
            links = links.child(click(
                route,
                ghost(key, tr(title), p.accent),
                cx,
                move |app, _, cx| app.checkin_open(route, cx),
            ));
        }
        page = page.child(service.child(links));
        let Some(panel_data) = &state.panel else {
            if host.is_some_and(|h| h.setup_required) {
                return page.child(section(tr("首次使用"), p)).child(
                    panel(p)
                        .p(px(20.))
                        .gap(px(14.))
                        .child(tr(
                            "在浏览器中创建 checkin 管理员、添加外部账号并设置计划。完成后回到此页登录。",
                        ))
                        .child(row().child(click(
                            "setup",
                            primary("external", tr("打开初始化向导"), p),
                            cx,
                            |app, _, cx| app.checkin_open("dashboard", cx),
                        ))),
                );
            }
            return page.child(section(tr("登录 checkin"), p)).child(
                panel(p)
                    .p(px(20.))
                    .gap(px(12.))
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(tr("使用 checkin 控制台账号。游戏账号和密码只在原版控制台管理。")),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(div().flex_1().min_w(px(140.)).child(Input::new(&state.account)))
                            .child(div().flex_1().min_w(px(165.)).child(Input::new(&state.password)))
                            .child(click(
                                "checkin-login",
                                primary("", tr("登录"), p),
                                cx,
                                Self::checkin_login,
                            )),
                    ),
            );
        };
        let data = &panel_data.dashboard;
        let counts = &data.counts;
        let next = data
            .schedule
            .next_run_at
            .as_deref()
            .map(|ts| {
                chrono::DateTime::parse_from_rfc3339(ts)
                    .map(|v| v.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string())
                    .unwrap_or_else(|_| ts.to_owned())
            })
            .unwrap_or_else(|| tr("未启用").into());
        page.child(section(tr("今日进度"), p).child(click(
            "checkin-logout",
            ghost("exit", tr("退出登录"), p.muted),
            cx,
            Self::checkin_logout,
        )))
        .child(
            panel(p)
                .px(px(18.))
                .py(px(14.))
                .gap(px(6.))
                .child(div().text_color(p.text).child(tr_format!(
                    "完成 {}    失败 {}    待运行 {}    运行中 {} 批",
                    "{} done    {} failed    {} pending    {} active runs",
                    counts.done,
                    counts.failed,
                    counts.pending,
                    data.running_count
                )))
                .child(
                    row()
                        .justify_between()
                        .flex_wrap()
                        .child(label(
                            tr_format!("下次计划（本机时间）  {next}", "Next run (local time)  {next}"),
                            14.,
                            p.muted,
                        ))
                        .when_some(panel_data.last_run.clone(), |d, id| {
                            d.child(click(
                                "last-run",
                                ghost("external", tr("本次运行"), p.accent),
                                cx,
                                move |app, _, cx| {
                                    app.checkin_open(&format!("runs/{id}"), cx);
                                },
                            ))
                        }),
                ),
        )
        .child(self.account_choices(panel_data, cx))
        .child(self.task_choices(panel_data, compact, cx))
    }

    fn account_choices(&self, data: &Panel, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let accounts = &data.dashboard.accounts;
        let all = data.accounts.len() == accounts.iter().filter(|a| a.enabled).count();
        let title = section(tr("外部账号"), p).child(click(
            "all-accounts",
            ghost("", if all { tr("清空") } else { tr("全选") }, p.accent),
            cx,
            move |app, _, _| {
                if let Some(panel) = &mut app.checkin.panel {
                    panel.accounts = panel
                        .dashboard
                        .accounts
                        .iter()
                        .filter(|a| !all && a.enabled)
                        .map(|a| a.id.clone())
                        .collect();
                }
            },
        ));
        let mut list = panel(p).py(px(6.));
        if accounts.is_empty() {
            list = list.child(hint(tr("请先到「账号与编排」添加并启用账号。"), p));
        }
        for (i, a) in accounts.iter().enumerate() {
            let id = a.id.clone();
            let mut item = row()
                .w_full()
                .gap(px(12.))
                .px(px(18.))
                .py(px(10.))
                .child(mark(data.accounts.contains(&id), p))
                .child(bold(a.label.clone(), 16., p.text).flex_1().min_w_0().truncate())
                .child(label(a.region.to_uppercase(), 14., p.muted));
            if !a.enabled {
                list = list.child(item.child(label(tr("未启用"), 14., p.muted)).opacity(0.6));
                continue;
            }
            if let Some(s) = data.dashboard.account_status.get(&id) {
                let (value, color) = match s.status.as_str() {
                    "running" => (tr("运行中").to_owned(), p.accent),
                    "success" | "failed" => (
                        tr_format!(
                            "{} 完成 · {} 跳过 · {} 失败",
                            "{} done · {} skipped · {} failed",
                            s.ok_count,
                            s.skip_count,
                            s.failed_count
                        ),
                        if s.status == "failed" { p.danger } else { p.good },
                    ),
                    _ => (tr("未运行").to_owned(), p.muted),
                };
                item = item.child(label(value, 14., color));
            }
            list = list.child(click(("checkin-account", i), item, cx, move |app, _, _| {
                if let Some(panel) = &mut app.checkin.panel {
                    select(&mut panel.accounts, &id);
                }
            }));
        }
        col().child(title).child(list)
    }

    fn task_choices(&self, data: &Panel, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let all = data.selected.len() == data.tasks.len();
        let title = section(tr("任务范围"), p).child(click(
            "all-tasks",
            ghost("", if all { tr("清空") } else { tr("全选") }, p.accent),
            cx,
            move |app, _, _| {
                if let Some(panel) = &mut app.checkin.panel {
                    panel.selected = panel
                        .tasks
                        .iter()
                        .filter(|_| !all)
                        .map(|t| t.id.clone())
                        .collect();
                }
            },
        ));
        let mut grid = row().flex_wrap().w_full();
        for (i, task) in data.tasks.iter().enumerate() {
            let id = task.id.clone();
            let desc = task.description.clone();
            let on = data.selected.contains(&id);
            let item = row()
                .w(relative(if compact { 0.5 } else { 1. / 3. }))
                .gap(px(10.))
                .py(px(10.))
                .px(px(6.))
                .child(mark(on, p))
                .child(label(task.label.clone(), 15., if on { p.text } else { p.muted }).truncate());
            grid = grid.child(
                click(("checkin-task", i), item, cx, move |app, _, _| {
                    if let Some(panel) = &mut app.checkin.panel {
                        select(&mut panel.selected, &id);
                    }
                })
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(desc.clone())
                        .max_w(px(420.))
                        .build(w, cx)
                }),
            );
        }
        let footer = row()
            .gap(px(10.))
            .flex_wrap()
            .justify_end()
            .child(label(
                tr_format!(
                    "已选 {} 个账号 · {} 项任务",
                    "{} accounts · {} tasks selected",
                    data.accounts.len(),
                    data.selected.len()
                ),
                14.,
                p.muted,
            ))
            .child(click(
                "checkin-dry",
                secondary("", tr("演练"), p),
                cx,
                |a, _, c| a.checkin_review(true, c),
            ))
            .child(click(
                "checkin-run",
                primary("play", tr("正式运行"), p),
                cx,
                |a, _, c| a.checkin_review(false, c),
            ));
        col().child(title).child(
            panel(p)
                .p(px(16.))
                .gap(px(12.))
                .child(
                    div()
                        .text_color(p.muted)
                        .child(tr("仅筛选本次任务，仍遵循各账号的开关、顺序和执行条件。")),
                )
                .child(grid)
                .child(footer),
        )
    }
}
