//! Keep one baseline and at most one editable challenger for a stage.
//! Changing a square submits the existing plan, never a new random search.
use super::*;

#[derive(Clone)]
pub(super) struct Change {
    file: PathBuf,
    kind: &'static str,
    index: usize,
    args: Vec<String>,
}

impl Change {
    pub(super) fn apply(&self, cmd: &mut Command) {
        cmd.arg("adjust")
            .arg("--plan")
            .arg(path_text(&self.file))
            .arg(self.kind)
            .arg(self.index.to_string())
            .args(&self.args);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Criterion {
    #[default]
    Manual,
    Operators,
    Training,
}

impl Criterion {
    fn label(self) -> &'static str {
        match self {
            Self::Manual => "更易手操",
            Self::Operators => "更少干员",
            Self::Training => "更低练度",
        }
    }
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn members(report: &Value) -> &[Value] {
    if report["review"]["members"].is_array() {
        array(&report["review"]["members"])
    } else {
        array(&report["guide"])
    }
}

pub(super) fn source_line(request: &Request, v: &Value) -> String {
    if request.pool != Pool::Max {
        return format!("阵容：{}", request.source);
    }
    let Some(owned) = &request.owned else {
        return "满配试算 · 尚无存档快照，无法判断缺员".to_owned();
    };
    let missing: Vec<_> = members(v)
        .iter()
        .filter(|entry| entry["id"].as_str().is_some_and(|id| !owned.contains(id)))
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    if missing.is_empty() {
        "满配试算 · 档内有这些干员，练度仍按试算值".to_owned()
    } else {
        format!("满配试算 · 未持有：{}", missing.join("、"))
    }
}

impl Run {
    fn rank(&self) -> u8 {
        match self.outcome["end"].as_str() {
            Some("perfect") => 2,
            Some("cleared") => 1,
            _ => 0,
        }
    }

    fn events(&self) -> Vec<&Value> {
        let plan = &self.raw["plan"];
        let mut rows: Vec<_> = [
            "actions",
            "skills",
            "observation/committed",
            "observation/skills",
        ]
        .into_iter()
        .filter_map(|k| plan.pointer(&format!("/{k}")))
        .flat_map(array)
        .collect();
        rows.sort_by_key(|r| r["tick"].as_u64().unwrap_or_default());
        rows
    }

    fn scores(&self, criterion: Criterion) -> (usize, usize) {
        let events = self.events();
        let count = events.iter().filter(|ev| ev["row"].is_number()).count();
        let collisions = events
            .windows(2)
            .filter(|pair| {
                pair[1]["tick"]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_sub(pair[0]["tick"].as_u64().unwrap_or(0))
                    < self.raw["frames_per_second"].as_u64().unwrap_or(30)
            })
            .count();
        match criterion {
            Criterion::Manual => (collisions, events.len()),
            Criterion::Operators => (count, events.len()),
            Criterion::Training => {
                let guide = members(&self.raw);
                (
                    guide
                        .iter()
                        .map(|row| row["phase"].as_u64().unwrap_or(0) as usize)
                        .sum(),
                    guide
                        .iter()
                        .map(|row| row["level"].as_u64().unwrap_or(0) as usize)
                        .sum(),
                )
            }
        }
    }

    fn comparison(&self, other: &Run, by: Criterion) -> String {
        let (before, after) = (self.events(), other.events());
        let change = (0..before.len().max(after.len())).find(|&i| before.get(i) != after.get(i));
        let tick = |row: Option<&&Value>| {
            row.and_then(|r| r["tick"].as_u64())
                .map_or_else(|| "无".into(), |n| n.to_string())
        };
        let steps = change.map_or_else(
            || "动作相同".to_string(),
            |i| {
                let a = before.get(i);
                let b = after.get(i);
                let detail = |run: &Run, op: Option<&&Value>| {
                    op.map_or_else(
                        || "无".to_string(),
                        |op| {
                            let id = op["operator"].as_str().unwrap_or("?");
                            let actor = members(&run.raw).iter().find(|m| m["id"] == id);
                            let id = actor.and_then(|m| m["name"].as_str()).unwrap_or(id);
                            let location = if op["row"].is_number() {
                                let dir = match op["facing"].as_str() {
                                    Some("right") => "→",
                                    Some("up") => "↑",
                                    Some("left") => "←",
                                    Some("down") => "↓",
                                    _ => "?",
                                };
                                let cost = actor
                                    .and_then(|m| m["cost"].as_u64())
                                    .map_or_else(String::new, |n| format!(" · {n}费"));
                                format!("({},{}) {dir}{cost}", op["row"], op["col"])
                            } else {
                                "开技".to_owned()
                            };
                            format!("{id} {location}")
                        },
                    )
                };
                format!(
                    "第 {} 步 · 帧 {}→{} · {} → {}",
                    i + 1,
                    tick(a),
                    tick(b),
                    detail(self, a),
                    detail(other, b)
                )
            },
        );
        let (a, b) = (self.scores(by), other.scores(by));
        let heading = match by {
            Criterion::Manual => "不足 1 秒的连按 / 总操作",
            Criterion::Operators => "干员 / 总操作",
            Criterion::Training => "精英阶段合计 / 等级合计",
        };
        let recommendation = if self.rank() == 0 && other.rank() == 0 {
            "两份均未通过，仅供诊断"
        } else if self.rank() != other.rank() {
            if self.rank() > other.rank() {
                "主解战果更好"
            } else {
                "改稿战果更好"
            }
        } else if self.outcome["leaked"] != other.outcome["leaked"] {
            if self.outcome["leaked"].as_u64() < other.outcome["leaked"].as_u64() {
                "主解漏敌更少"
            } else {
                "改稿漏敌更少"
            }
        } else if a == b {
            "本项相同"
        } else if a < b {
            "建议保留主解"
        } else {
            "建议采用改稿"
        };
        format!(
            "{steps}\n终局费用 {}→{} · 漏敌 {}→{} · {heading} {} / {} → {} / {} · {recommendation}",
            self.outcome["dp"],
            other.outcome["dp"],
            self.outcome["leaked"],
            other.outcome["leaked"],
            a.0,
            a.1,
            b.0,
            b.1
        )
    }
}

impl Ui {
    pub(super) fn current(&self) -> Option<&Run> {
        self.draft.as_ref().or(self.last.as_ref())
    }

    pub(super) fn accept_run(&mut self, mut run: Run) {
        self.issue = None;
        self.step = if run.request.edit.is_some() {
            self.step.min(run.sheet.len().saturating_sub(1))
        } else {
            0
        };
        if let Some(last) = &self.last
            && last.identity == run.identity
            && last.request.pool == run.request.pool
        {
            if last.fingerprint == run.fingerprint {
                self.issue = Some("与主解相同，未新增副本。".into());
                self.draft = None;
                self.last = Some(run);
            } else {
                run.sheet.diff = Some(last.comparison(&run, self.comparison));
                self.draft = Some(run);
            }
        } else {
            self.draft = None;
            self.last = Some(run);
        }
    }
}

impl Desktop {
    pub(crate) fn reject_plan_edit(&mut self, msg: &str, cx: &mut Context<Self>) {
        if self.page == Page::Solve
            && let Some(Visual::Battle(sheet)) = self
                .tasks
                .results
                .get_mut(&Page::Solve)
                .and_then(|result| result.visual.as_mut())
        {
            sheet.edit_error = Some(msg.to_string());
            cx.notify();
        }
    }

    pub(super) fn show_current(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let Some(run) = self.battle.current() else {
            return;
        };
        self.workspace.report = None;
        self.tasks.origin = Some(Page::Solve);
        self.tasks.status = if self.battle.draft.is_some() {
            "对比改稿"
        } else {
            "当前主解"
        }
        .to_owned();
        self.tasks.directory = run.file.parent().map(ToOwned::to_owned);
        self.tasks.visual = Some(Visual::Battle(run.sheet.clone()));
        self.tasks.lines = run.lines.clone();
        self.remember_result();
        cx.notify();
    }

    pub(crate) fn choose_plan(&mut self, use_edit: bool, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        if let Some(mut draft) = self.battle.draft.take()
            && use_edit
        {
            draft.sheet.diff = None;
            self.battle.last = Some(draft);
        }
        self.battle.issue = None;
        self.show_current(cx);
    }

    fn change_criterion(&mut self, criterion: Criterion, cx: &mut Context<Self>) {
        self.battle.comparison = criterion;
        if let (Some(main), Some(draft)) = (&self.battle.last, &mut self.battle.draft) {
            draft.sheet.diff = Some(main.comparison(draft, criterion));
            self.show_current(cx);
        }
        cx.notify();
    }

    fn run_again(&mut self, change: Option<Change>, lock: Option<u32>, cx: &mut Context<Self>) {
        if self.page != Page::Solve || self.tasks.busy() {
            return;
        }
        let job = (|| -> Result<TaskCommand> {
            let run = self.battle.current().context("请先打开已有方案")?;
            let mut request = run.request.clone();
            ensure!(
                request.release == self.release()?.id,
                "资源已切换，请重新生成方案。"
            );
            ensure!(
                self.value(Field::Stage, cx)
                    .eq_ignore_ascii_case(&request.stage),
                "已切换关卡，请重新生成方案。"
            );
            ensure!(
                self.battle.roster == request.pool && self.battle.rogue == request.rogue,
                "已切换阵容或玩法，请重新生成方案。"
            );
            if let Some(bytes) = &request.snapshot {
                let (name, current) = self
                    .local_planning_roster()
                    .context("先打开所选存档并刷新")?;
                ensure!(
                    name == request.source
                        && bytes.as_slice() == serde_json::to_vec(&current)?.as_slice(),
                    "所选档或阵容已变化，请重新生成方案。"
                );
            }
            if change.is_none() {
                request.round = request.round.wrapping_add(1);
                request.budget = self.battle.budget;
                request.lock = lock.map(|tick| (run.file.clone(), tick));
                request.resume = lock.is_none().then(|| run.file.clone());
            }
            request.edit = change;
            let repo = self.repo.clone();
            let dir = backend::report_dir(&repo, "battle-plan")?;
            request.pause_file = dir.join("pause.request");
            self.battle.issue = None;
            self.battle.pending = Some(request.clone());
            Ok(TaskCommand::deferred_json(
                move || request.command(&repo, None),
                dir,
                Report::OnSuccess(Self::receive_battle_plan),
            )
            .with_read_timeout(Duration::from_secs(600)))
        })();
        self.start_task(job, cx);
    }

    pub(crate) fn move_plan_step(&mut self, frame: u64, args: Vec<String>, cx: &mut Context<Self>) {
        if self.page != Page::Solve || self.tasks.busy() {
            return;
        }
        let Some(run) = self.battle.current() else {
            return;
        };
        let plan = &run.raw["plan"];
        let Some((kind, index)) = [("actions", "--deploy"), ("skills", "--skill")]
            .into_iter()
            .find_map(|(key, flag)| {
                array(&plan[key])
                    .iter()
                    .position(|row| row["tick"] == frame)
                    .map(|index| (flag, index + 1))
            })
        else {
            return;
        };
        let change = Change {
            file: run.file.clone(),
            kind,
            index,
            args,
        };
        self.run_again(Some(change), None, cx);
    }

    pub(crate) fn lock_plan_prefix(&mut self, tick: u64, cx: &mut Context<Self>) {
        if let Ok(frame) = u32::try_from(tick) {
            self.run_again(None, Some(frame), cx);
        }
    }

    pub(super) fn plan_workshop(&self, cx: &Context<Self>) -> Div {
        let mut pane = div().flex().flex_col().gap_2().min_w_0();
        let p = self.appearance.palette();
        let ui = &self.battle;
        let ready = !self.tasks.busy();
        if self.tasks.origin == Some(Page::Solve)
            && self.tasks.can_cancel()
            && ui.pending.as_ref().is_some_and(|job| {
                job.edit.is_none() && job.pause_file.parent() == self.tasks.directory.as_deref()
            })
        {
            pane = pane.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button("plan-pause", "暂停此轮", false, true)
                            .small()
                            .outline()
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if ui.tasks.origin == Some(Page::Solve)
                                    && ui.tasks.can_cancel()
                                    && let Some(job) = ui.battle.pending.as_ref()
                                    && job.pause_file.parent() == ui.tasks.directory.as_deref()
                                {
                                    let msg = match std::fs::File::create_new(&job.pause_file) {
                                        Ok(_) => {
                                            "已请求暂停，当前候选结束后会保留已复验的最好结果。"
                                                .into()
                                        }
                                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                                            "正在暂停…".into()
                                        }
                                        Err(e) => format!("暂停请求未写入：{e}"),
                                    };
                                    ui.battle.issue = Some(msg);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child("在候选边界暂停。续算会复验已有结果，不重写开局。"),
                    ),
            );
        }
        let Some(run) = ui.current() else { return pane };
        let comparing = ui.draft.is_some();
        let mut tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                button(
                    "workshop-open",
                    if comparing {
                        "打开改稿"
                    } else {
                        "打开主解"
                    },
                    false,
                    ready,
                )
                .small()
                .outline()
                .on_click(cx.listener(|ui, _, _, cx| ui.show_current(cx))),
            )
            .child(
                button("workshop-continue", "继续搜索", false, ready)
                    .small()
                    .outline()
                    .on_click(cx.listener(|ui, _, _, cx| ui.run_again(None, None, cx))),
            )
            .child(
                button("plan-recheck", if comparing { "复验改稿" } else { "复验主解" }, false, ready)
                    .small()
                    .on_click(cx.listener(|ui, _, _, cx| ui.start_battle_plan(true, cx))),
            )
            .when(comparing, |tools| tools.child(secondary_menu(
                "workshop-sort",
                ui.comparison.label(),
                [Criterion::Manual, Criterion::Operators, Criterion::Training]
                    .into_iter()
                    .map(|c| (c, c.label().into(), ready))
                    .collect(),
                Some(ui.comparison),
                cx,
                |ui, criterion, _, cx| ui.change_criterion(criterion, cx),
            )));
        if comparing {
            tools = tools
                .child(
                    button("workshop-adopt", "改稿设为主解", true, ready)
                        .small()
                        .on_click(cx.listener(|ui, _, _, cx| ui.choose_plan(true, cx))),
                )
                .child(
                    button("workshop-undo", "回到主解", false, ready)
                        .small()
                        .ghost()
                        .on_click(cx.listener(|ui, _, _, cx| ui.choose_plan(false, cx))),
                );
        }
        pane.child(div().text_sm().text_color(p.muted).child(format!(
            "{} · {} · {}",
            run.request.stage,
            run.request.source,
            if comparing {
                "改稿待选"
            } else {
                "当前主解"
            }
        )))
        .child(tools)
        .when_some(run.sheet.diff.clone(), |d, text| {
            d.child(div().text_sm().text_color(p.text).child(text))
        })
    }
}
