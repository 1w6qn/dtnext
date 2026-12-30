use super::{
    store::{self, items, string},
    App,
};
use crate::{
    config::{self, Account, StateFile},
    run::{Batch, Job, Results},
    tasks::Control,
};
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
    thread,
    time::{Duration, Instant},
};

pub(super) type Controls = BTreeMap<String, Arc<Control>>;
pub(super) struct Prepared {
    pub controls: Controls,
    pub run: Box<dyn FnOnce() -> Results + Send>,
}

struct Active {
    controls: Controls,
    until: Instant,
}

pub(super) struct Jobs {
    path: PathBuf,
    history: VecDeque<Value>,
    running: BTreeMap<String, Active>,
    pub(super) profiles: BTreeMap<String, Value>,
}

fn summary(run: &Value) -> Value {
    let mut out = json!({});
    for k in [
        "id",
        "mode",
        "trigger",
        "status",
        "startedAt",
        "finishedAt",
        "accountIds",
        "tasks",
        "planId",
        "error",
        "notifications",
    ] {
        if let Some(value) = run.get(k) {
            out[k] = value.clone();
        }
    }
    let mut accounts = Vec::new();
    for report in items(run, "reports") {
        let count = |s: &str| {
            items(report, "steps")
                .iter()
                .filter(|v| v["status"] == s)
                .count()
        };
        accounts.push(json!({"id":report["accountId"],"label":report["account"],
            "okCount":count("ok"),"skipCount":count("skipped"),"failedCount":count("failed")}));
    }
    out["accounts"] = json!(accounts);
    out
}

fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Jobs {
    pub(super) fn open(dir: &Path) -> Result<Self> {
        let path = dir.join("runs");
        fs::create_dir_all(&path)?;
        let mut history = VecDeque::new();
        for file in fs::read_dir(&path)? {
            let file = file?.path();
            if file.extension().is_none_or(|ext| ext != "json")
                || !file
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(valid_id)
            {
                continue;
            }
            let mut run = config::load(&file)?;
            ensure!(
                file.file_stem().and_then(|s| s.to_str()) == run["id"].as_str(),
                "历史记录 ID 不一致"
            );
            if run["status"] == "running" {
                run["status"] = json!("interrupted");
                run["finishedAt"] = json!(Utc::now().to_rfc3339());
                run["error"] = json!("服务退出时任务尚未完成，请同步账号确认实际结果。");
                config::save(&file, &run)?;
            }
            history.push_back(summary(&run));
        }
        history
            .make_contiguous()
            .sort_by(|a, b| string(b, "startedAt").cmp(string(a, "startedAt")));
        Ok(Self {
            path,
            history,
            running: BTreeMap::new(),
            profiles: BTreeMap::new(),
        })
    }

    fn save(&mut self, run: &Value, limit: usize) -> Result<()> {
        let id = string(run, "id");
        let path = self.path.join(format!("{id}.json"));
        let written = config::save(&path, run);
        let mut info = summary(run);
        if written.is_err() {
            info["error"] = json!("保存运行详情失败，请检查磁盘");
        }
        if let Some(entry) = self.history.iter_mut().find(|v| v["id"] == id) {
            *entry = info;
        } else {
            self.history.push_front(info);
        }
        written?;
        while self.history.len() > limit {
            let Some(i) = self.history.iter().rposition(|v| v["status"] != "running") else {
                break;
            };
            let id = string(&self.history[i], "id");
            fs::remove_file(self.path.join(format!("{id}.json")))?;
            self.history.remove(i);
        }
        Ok(())
    }

    pub(super) fn list(&self) -> Value {
        json!({"runs":self.history})
    }
    pub(super) fn busy(&self, id: &str) -> bool {
        self.running
            .values()
            .any(|job| job.controls.contains_key(id))
    }
    pub(super) fn count(&self) -> usize {
        self.running.len()
    }
    pub(super) fn cancel_all(&self) {
        for job in self.running.values() {
            for c in job.controls.values() {
                c.cancel();
            }
        }
    }
    pub(super) fn cancel(&self, id: &str) -> Result<()> {
        let active = self.running.get(id).context("该任务已结束")?;
        for c in active.controls.values() {
            c.cancel();
        }
        Ok(())
    }
    pub(super) fn answer(&self, id: &str, body: &Value) -> Result<()> {
        let job = self.running.get(id).context("任务已结束")?;
        let c = job
            .controls
            .get(string(body, "accountId"))
            .context("任务不含该账号")?;
        c.answer(
            string(body, "id"),
            body["approve"].as_bool().context("需要明确的审批决定")?,
        )
    }

    pub(super) fn detail(&self, id: &str) -> Result<Value> {
        ensure!(
            valid_id(id) && self.history.iter().any(|r| r["id"] == id),
            "没有找到运行记录"
        );
        let mut record = config::load(&self.path.join(format!("{id}.json")))?;
        if let Some(job) = self.running.get(id) {
            let mut live = json!({});
            for (id, c) in &job.controls {
                live[id] =
                    json!({"logs":c.lines(),"approval":c.approval(),"cancelled":c.cancelled()});
            }
            record["live"] = live;
        }
        Ok(record)
    }

    fn statuses(&self, doc: &Value, accounts: &[Value]) -> (Value, Value) {
        let tz = string(&doc["schedule"], "timezone")
            .parse::<chrono_tz::Tz>()
            .unwrap_or(chrono_tz::Asia::Shanghai);
        let date = Utc::now().with_timezone(&tz).date_naive();
        let (mut done, mut failed, mut pending) = (0, 0, 0);
        let mut statuses = json!({});
        for account in accounts {
            let id = string(account, "id");
            let mut s = json!({"status":"not_run","okCount":0,"skipCount":0,"failedCount":0});
            if self.busy(id) {
                s["status"] = json!("running");
            } else if let Some(r) = self.history.iter().find(|r| {
                r["mode"] == "full"
                    && items(r, "accountIds").iter().any(|a| a == id)
                    && DateTime::parse_from_rfc3339(string(r, "startedAt"))
                        .is_ok_and(|t| t.with_timezone(&tz).date_naive() == date)
            }) {
                if let Some(row) = items(r, "accounts").iter().find(|a| a["id"] == id) {
                    for key in ["okCount", "skipCount", "failedCount"] {
                        s[key] = row[key].clone();
                    }
                    s["status"] = json!(if row["failedCount"] == 0
                        && !matches!(string(r, "status"), "cancelled" | "interrupted")
                    {
                        "success"
                    } else {
                        "failed"
                    });
                } else {
                    s["status"] = json!("failed");
                }
                s["runId"] = r["id"].clone();
            }
            if account["enabled"] == true {
                match string(&s, "status") {
                    "success" => done += 1,
                    "failed" => failed += 1,
                    _ => pending += 1,
                }
            }
            statuses[id] = s;
        }
        (
            statuses,
            json!({"done":done,"failed":failed,"pending":pending}),
        )
    }
}

fn ids(request: &Value, key: &str) -> Result<Vec<String>> {
    let array = request
        .get(key)
        .map(|v| v.as_array().context("账号与任务范围应为数组"))
        .transpose()?;
    let mut out = Vec::new();
    for value in array.into_iter().flatten() {
        let id = value
            .as_str()
            .filter(|s| !s.is_empty())
            .context("账号与任务 ID 不能为空")?;
        if !out.iter().any(|v| v == id) {
            out.push(id.to_owned());
        }
    }
    Ok(out)
}

impl App {
    pub(super) fn dashboard(&self) -> Value {
        let doc = self.store.read();
        let accounts = items(&doc, "accounts");
        let schedule = self.schedule_view(&doc);
        let jobs = self.jobs.lock().unwrap();
        let (status, counts) = jobs.statuses(&doc, accounts);
        let rows:Vec<_>=accounts.iter().map(|a|json!({"id":a["id"],"label":a["label"],"enabled":a["enabled"],
            "config":{"region":a["config"]["region"]},"phoneMasked":store::public(a)["phoneMasked"]})).collect();
        json!({"accounts":rows,"counts":counts,"runningCount":jobs.count(),"accountStatus":status,
            "schedule":schedule,"runs":jobs.history.iter().take(6).collect::<Vec<_>>()})
    }

    fn batch(&self, doc: &Value, request: &Value, scheduled: bool) -> Result<Prepared> {
        let mode = string(request, "mode");
        let selected = ids(request, "accountIds")?;
        let tasks = ids(request, "tasks")?;
        ensure!(scheduled || !selected.is_empty(), "请先选择账号");
        ensure!(
            scheduled || mode == "test" || !tasks.is_empty() || request["all"] == true,
            "请选择任务"
        );
        let mut jobs = Vec::new();
        let mut controls = Controls::new();
        for (i, a) in items(doc, "accounts").iter().enumerate() {
            if !selected.is_empty() && !selected.iter().any(|s| s == string(a, "id")) {
                continue;
            }
            if a["enabled"] != true && mode != "test" {
                if scheduled {
                    continue;
                }
                bail!("所选账号已停用");
            }
            let account = Account::resolve(doc, a, i + 1)?;
            let guard = account.acquire(&self.dir)?;
            let control = Arc::new(Control::default());
            controls.insert(account.id.clone(), control.clone());
            jobs.push(Job {
                account: Arc::new(account),
                control,
                guard: Some(guard),
            });
        }
        if !scheduled {
            ensure!(jobs.len() == selected.len(), "账号不存在");
        }
        let batch = Batch {
            dir: self.dir.clone(),
            jobs,
            tasks,
            dry: mode != "full",
            test: mode == "test",
            notify: Some(doc["notify"].clone()),
            state: StateFile(self.dir.join("state.json")),
            snapshot: None,
            now: None,
        };
        batch.validate()?;
        Ok(Prepared {
            controls,
            run: Box::new(move || batch.run()),
        })
    }

    pub(super) fn launch(self: &Arc<Self>, request: &Value, trigger: &str) -> Result<String> {
        ensure!(request["confirm"] == true, "操作需要确认");
        ensure!(
            matches!(string(request, "mode"), "dry" | "full" | "test"),
            "未知运行模式"
        );
        let doc = self.store.read();
        let prepared = if trigger == "live" {
            self.live.prepare(&doc, request)?
        } else {
            self.batch(&doc, request, trigger == "schedule")?
        };
        let limit = doc["retentionRuns"].as_u64().unwrap_or(60) as usize;
        let goals: BTreeMap<_, _> = items(&doc, "accounts")
            .iter()
            .filter_map(|row| {
                let id = string(row, "id");
                let goals = &row["config"]["battlePlan"]["growth"]["goals"];
                (prepared.controls.contains_key(id) && goals.is_array())
                    .then(|| (id.to_owned(), goals.clone()))
            })
            .collect();
        let timeout = doc["runTimeoutMinutes"].as_u64().unwrap_or(120) * 60;
        let id = store::random_id();
        let mut record = json!({"id":id,"trigger":trigger,"mode":request["mode"],"startedAt":Utc::now().to_rfc3339(),
            "status":"running","planId":request["planId"],"accountIds":prepared.controls.keys().collect::<Vec<_>>(),
            "tasks":request["tasks"],"action":request["action"]});
        let mut jobs = self.jobs.lock().unwrap();
        ensure!(!self.shutdown.load(Ordering::Acquire), "服务正在停止");
        jobs.save(&record, limit)?;
        jobs.running.insert(
            id.clone(),
            Active {
                controls: prepared.controls,
                until: Instant::now() + Duration::from_secs(timeout),
            },
        );
        let app = self.clone();
        let key = id.clone();
        let handle = thread::Builder::new()
            .name("checkin-run".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(prepared.run));
                let mut jobs = app.jobs.lock().unwrap();
                let active = jobs.running.remove(&key).unwrap();
                let cancelled = active.controls.values().any(|c| c.cancelled());
                match outcome {
                    Ok(mut results) => {
                        for report in &mut results.reports {
                            if report.profile.is_object() {
                                jobs.profiles
                                    .insert(report.account_id.clone(), report.profile.take());
                            }
                        }
                        if !cancelled {
                            for report in &mut results.reports {
                                if report.failed() || report.completed_goals.is_empty() {
                                    continue;
                                }
                                let Some(original) = goals.get(&report.account_id) else {
                                    continue;
                                };
                                match app.store.prune(
                                    &report.account_id,
                                    original,
                                    &report.completed_goals,
                                ) {
                                    Ok(0) => {}
                                    Ok(n) => report
                                        .highlights
                                        .push(format!("已移除 {n} 个已完成的养成目标")),
                                    Err(e) => {
                                        report.highlights.push(format!("更新养成目标失败，{e}"))
                                    }
                                }
                            }
                        }
                        record["status"] = json!(if cancelled {
                            "cancelled"
                        } else if results.failed() {
                            "failed"
                        } else {
                            "success"
                        });
                        record["reports"] = json!(results.reports);
                        record["notifications"] = json!(results.notifications);
                    }
                    Err(_) => {
                        record["status"] = json!("failed");
                        record["error"] = json!("运行意外中断，请检查本次配置");
                    }
                }
                record["finishedAt"] = json!(Utc::now().to_rfc3339());
                if let Err(e) = jobs.save(&record, limit) {
                    eprintln!("保存任务结果失败，{e}");
                }
            });
        if let Err(e) = handle {
            jobs.running.remove(&id);
            let mut failed = jobs.detail(&id)?;
            failed["status"] = json!("failed");
            failed["error"] = json!("启动执行线程失败");
            jobs.save(&failed, limit)?;
            return Err(e.into());
        }
        Ok(id)
    }

    pub(super) fn expire(&self) {
        let jobs = self.jobs.lock().unwrap();
        for active in jobs.running.values() {
            if Instant::now() >= active.until {
                for c in active.controls.values() {
                    c.cancel();
                }
            }
        }
    }
}
