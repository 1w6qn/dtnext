use std::{
    ffi::OsString,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use dtnext_data::{Package, resources::OpenedRelease};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Args, StageInfo, constraints::Constraints, feedback::Feedback, input};

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn now_ns() -> Result<u128> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos())
}

pub fn write(dir: &Path, name: &str, value: &Value) -> Result<String> {
    let bytes = serde_json::to_vec_pretty(value)?;
    let mut file = File::create_new(dir.join(name))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    Ok(digest(&bytes))
}

#[cfg(windows)]
fn process_resources() -> Value {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{GetCurrentProcess, GetProcessTimes},
        },
    };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let [mut created, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // 仅查询当前进程的伪句柄。两个调用同步写入上述结构，失败的指标留空。
    unsafe {
        let process = GetCurrentProcess();
        let cpu = GetProcessTimes(process, &mut created, &mut exit, &mut kernel, &mut user);
        let memory = GetProcessMemoryInfo(
            process,
            &mut counters,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        );
        json!({"cpuMs":(cpu!=0).then(||(ticks(kernel)+ticks(user))/10000),
            "peakWorkingSetBytes":(memory!=0).then_some(counters.PeakWorkingSetSize)})
    }
}

#[cfg(not(windows))]
fn process_resources() -> Value {
    Value::Null
}

pub fn current() -> Result<OpenedRelease> {
    OpenedRelease::current_if_present(Path::new("data/resources"))?
        .context("请先选定本机完整资源发布")
}

pub struct Run {
    dir: PathBuf,
    start: Instant,
}

pub(super) fn solve(args: Args, worker: Option<&crate::Worker>) -> Result<ExitCode> {
    let Some(dir) = &args.run_dir else {
        return crate::solve(&args, None, worker);
    };
    let start = Instant::now();
    fs::create_dir(dir).with_context(|| format!("需要新的记录目录 {}", dir.display()))?;
    let run = Run {
        dir: dir.clone(),
        start,
    };
    write(
        dir,
        "request.json",
        &json!({
            "stage":args.stage,"goal":args.goal,"estimateFragments":args.estimate_fragments,
            "feedback":args.feedback,
            "seed":args.seed,"searchSeed":args.search_seed,"draftIndex":args.draft_index,"nativeTrial":args.native_trial,
            "matrixScore":args.matrix_score,"matrixSelection":args.matrix_selection,
            "maxEvaluations":args.max_evaluations,"refineEvaluations":args.refine_evaluations,"maxSquad":args.max_squad,
            "maxActions":args.max_actions,"maxSeconds":args.max_seconds,"windowTicks":args.window_ticks
        }),
    )?;
    let result = crate::solve(&args, Some(&run), worker);
    if let Err(error) = &result {
        write(
            dir,
            "error.json",
            &json!({"elapsedMs":start.elapsed().as_millis(),"solverProcess":process_resources(),"error":format!("{error:#}")}),
        )?;
    }
    result
}

fn trial_report(report: &Value) -> bool {
    report["status"] == "candidate"
        && report["prediction"]["finished"] == true
        && report["actions"].as_array().is_some_and(|a| !a.is_empty())
        && (report["trialReason"] == "simulationMiss"
            || (report["trialReason"] == "unmodeledMechanics"
                && report["trialMechanics"].as_array().is_some_and(|v| !v.is_empty()))
            || (report["trialReason"] == "unmodeledDevices"
                && report["trialDevices"].as_array().is_some_and(|v| !v.is_empty())))
}

impl Run {
    pub fn inputs(
        &self,
        args: &Args,
        info: &StageInfo,
        pkg: &Package,
        level: &str,
        roster: &str,
        constraints: &Constraints,
    ) -> Result<Feedback> {
        let request = fs::read(self.dir.join("request.json"))?;
        let mut problem = json!({
            "stageId":info.id,"difficulty":info.difficulty,"levelId":info.level_id,"levels":args.levels,
            "levelSha256":level,"rosterSha256":roster,"constraints":constraints,
            "contentHash":pkg.content_hash,"requestSha256":digest(&request)
        });
        let feedback = Feedback::load(&args.feedback, &problem, &serde_json::from_slice(&request)?)?;
        if !args.feedback.is_empty() {
            problem["feedbackSha256"] = json!(digest(&serde_json::to_vec(&feedback.failures)?));
        }
        write(&self.dir, "input.json", &problem)?;
        Ok(feedback)
    }

    pub fn result(&self, args: &Args, pkg: &Package, report: &Value, account: bool, cached: Option<&OpenedRelease>) -> Result<()> {
        let elapsed = self.start.elapsed().as_millis();
        let report_id = write(&self.dir, "report.json", report)?;
        let mut summary = json!({"status":report["status"],"searchFinishedMs":elapsed,
            "searchFinishedNs":now_ns()?.to_string(),
            "reportSha256":report_id,"evaluations":report["evaluations"]});
        match self.seal(args, pkg, report, account, cached) {
            Ok(id) => summary["planId"] = json!(id),
            Err(error) => {
                eprintln!("未生成可执行方案：{error:#}");
                summary["unavailable"] = json!(format!("{error:#}"));
            }
        }
        summary["elapsedMs"] = json!(self.start.elapsed().as_millis());
        summary[if cached.is_some() { "workerCumulative" } else { "solverProcess" }] = process_resources();
        write(&self.dir, "solution.json", &summary)?;
        Ok(())
    }

    fn seal(&self, args: &Args, pkg: &Package, report: &Value, account: bool, cached: Option<&OpenedRelease>) -> Result<String> {
        ensure!(
            report["status"] == "predicted"
                || (args.native_trial && trial_report(report)),
            "仅封存轻量预测或显式选择的原生试跑方案"
        );
        ensure!(
            account && args.custom_content.is_none(),
            "须使用真实账号名单及原始发布"
        );
        let standalone;
        let release = if let Some(release) = cached {
            release
        } else {
            standalone = current()?;
            &standalone
        };
        ensure!(
            release
                .package
                .as_ref()
                .is_some_and(|p| p.content_hash == pkg.content_hash),
            "内容包与当前发布不匹配"
        );
        let stage = pkg
            .record(
                "stage_table",
                "Stages",
                report["stageId"].as_str().context("缺少关卡")?,
            )
            .context("关卡不存在")?;
        let difficulty = stage.i64("Difficulty").context("缺少关卡难度")?;
        ensure!(
            stage.bool("CanPractice") == Some(true)
                && matches!(difficulty, 1 | 2)
                && stage.bool("IsPredefined") != Some(true)
                && !(difficulty == 2 && stage.bool("IsHardPredefined") == Some(true)),
            "需要可演习且难度为 1 或 2 的自有编队关卡"
        );
        ensure!(
            report["actions"].as_array().is_some_and(|a| a.len() <= 128),
            "方案超过原生操作上限 128"
        );
        let mut squad = report["squad"].as_array().context("缺少编队")?.clone();
        ensure!((1..=12).contains(&squad.len()), "需要 1 到 12 名自有干员");
        for member in &mut squad {
            member
                .as_object_mut()
                .context("无效成员")?
                .retain(|_, v| !v.is_null());
        }
        let manifest = &release.release.manifest;
        let plan = json!({
            "format":"dtnext-practice-v1","inputId":digest(&fs::read(self.dir.join("input.json"))?),
            "releaseId":release.release.id,"contentHash":pkg.content_hash,
            "clientVersion":manifest.client_version.as_ref().context("发布缺客户端版本")?,
            "resVersion":manifest.res_version.as_ref().context("发布缺资源版本")?,
            "stageId":report["stageId"],"levelId":report["levelId"],"difficulty":difficulty,
            "goal":report["goal"],"maxLife":report["prediction"]["maxLife"],
            "squad":squad,"actions":report["actions"],"windowTicks":args.window_ticks,
            "estimateFragments":args.estimate_fragments
        });
        write(&self.dir, "plan.json", &plan)
    }
}

#[derive(Parser)]
#[command(
    name = "battle-solver practice",
    about = "在本机演习编队页应用指定队伍，手动进入演习后执行封存方案并独立复验"
)]
struct Practice {
    #[arg(long)]
    run_dir: PathBuf,
    #[arg(long)]
    bridge: PathBuf,
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    expected_pid: u32,
    /// 会改写游戏内指定队伍。若只需检查当前队伍，使用 --check-only。
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=4))]
    team: u8,
    /// 只检查当前编队，既不改队也不布置演习。
    #[arg(long)]
    check_only: bool,
    #[arg(long,default_value="4",value_parser=["2","4","8","16","32"])]
    speed: String,
    #[arg(long,default_value_t=9000,value_parser=clap::value_parser!(u32).range(60..=18000))]
    ticks: u32,
    #[arg(long)]
    skip_story: bool,
}

struct Attempt {
    args: Practice,
    dir: PathBuf,
    raw: Vec<u8>,
    plan_id: String,
    id: String,
    start: Instant,
}

pub struct Sealed {
    pub raw: Vec<u8>,
    pub plan: Value,
    pub plan_id: String,
    pub problem: Value,
    pub request: Value,
    pub report: Value,
    pub solution: Value,
}

pub fn read_sealed(dir: &Path) -> Result<Sealed> {
    let release = current()?;
    let pkg = release.package.context("发布缺少内容包")?;
    read_for_release(dir, &release.release.id, &pkg.content_hash)
}

pub fn read_for_release(dir: &Path, release_id: &str, content_hash: &str) -> Result<Sealed> {
    let raw = fs::read(dir.join("plan.json")).context("缺少已封存方案，请查看 solution.json")?;
    let plan_id = digest(&raw);
    let plan: Value = serde_json::from_slice(&raw)?;
    let input = fs::read(dir.join("input.json"))?;
    let problem: Value = serde_json::from_slice(&input)?;
    let solution = input::read_json(&dir.join("solution.json"))?;
    let request = fs::read(dir.join("request.json"))?;
    let report = fs::read(dir.join("report.json"))?;
    let args: Value = serde_json::from_slice(&request)?;
    let record: Value = serde_json::from_slice(&report)?;
    let trial = solution["status"] == "candidate" && record["status"] == "candidate"
        && record["actions"] == plan["actions"]
        && ((args["nativeTrial"] == true && trial_report(&record))
            || (args["revision"]["parentPlanId"].is_string()
                && args["revision"]["actions"] == plan["actions"]));
    ensure!(
        solution["planId"] == plan_id
            && (solution["status"] == "predicted" || trial)
            && problem["stageId"] == plan["stageId"]
            && problem["difficulty"] == plan["difficulty"]
            && plan["inputId"] == digest(&input)
            && problem["requestSha256"] == digest(&request)
            && solution["reportSha256"] == digest(&report),
        "方案或题面被改动，请重新求解"
    );
    ensure!(
        plan["releaseId"] == release_id && plan["contentHash"] == content_hash,
        "本机资源发布已变更，请重新求解"
    );
    Ok(Sealed {
        raw,
        plan,
        plan_id,
        problem,
        request: args,
        report: record,
        solution,
    })
}

pub fn execute(args: impl Iterator<Item = OsString>) -> Result<ExitCode> {
    let args = Practice::parse_from(std::iter::once("practice".into()).chain(args));
    let start = Instant::now();
    ensure!(
        args.bridge.is_absolute() && args.bridge.is_file(),
        "--bridge 需为本机桥 CLI 绝对路径"
    );
    let dir = &args.run_dir;
    let Sealed { raw, plan, plan_id, .. } = read_sealed(dir)?;
    let stamp = now_ns()?;
    let id = digest(format!("{plan_id}/{stamp}/{}", args.expected_pid).as_bytes());
    let dir = dir.join(format!("attempt-{stamp}"));
    fs::create_dir(&dir)?;
    write(
        &dir,
        "attempt.json",
        &json!({"attemptId":id,"planId":plan_id,"expectedPid":args.expected_pid,
        "team":args.team,"speed":args.speed,"ticks":args.ticks,"skipStory":args.skip_story,
        "checkOnly":args.check_only,"startedNs":stamp.to_string()}),
    )?;
    let attempt = Attempt {
        args,
        dir,
        raw,
        plan_id,
        id,
        start,
    };
    let result = attempt.run(&plan);
    let mut summary = json!({"planId":attempt.plan_id,"attemptId":attempt.id,
        "elapsedMs":start.elapsed().as_millis(),"evidence":attempt.dir,"solverProcess":process_resources()});
    let initial = attempt.dir.join("initial.json");
    if initial.try_exists()? {
        summary["initialSha256"] = json!(digest(&fs::read(&initial)?));
    }
    let replay = attempt.dir.join("replay.json");
    if replay.try_exists()? {
        let bytes = fs::read(replay)?;
        summary["replaySha256"] = json!(digest(&bytes));
        if result.is_err() && initial.try_exists()? {
            let last: Value = serde_json::from_slice(&bytes)?;
            if replay_defeat(&plan, &input::read_json(&initial)?["state"], &last["state"], attempt.args.speed.parse()?) {
                summary["replayDefeat"] = json!(true);
            }
        }
    }
    match &result {
        Ok(status) => summary["status"] = json!(status),
        Err(error) => {
            summary["status"] = json!("failed");
            summary["reason"] = json!(format!("{error:#}"));
        }
    }
    write(&attempt.dir, "result.json", &summary)?;
    println!("{}", serde_json::to_string_pretty(&summary)?);
    result.map(|_| ExitCode::SUCCESS)
}

impl Attempt {
    fn command(&self, step: &str) -> Result<Value> {
        let send = matches!(step, "apply" | "check" | "arm");
        let mut command = Command::new(&self.args.bridge);
        command.args([
            "client-solver",
            "--expected-pid",
            &self.args.expected_pid.to_string(),
            "plan",
            step,
            "--plan-id",
            &self.plan_id,
            "--attempt-id",
            &self.id,
            "--team",
            &self.args.team.to_string(),
            "--speed",
            &self.args.speed,
            "--ticks",
            &self.args.ticks.to_string(),
        ]);
        if self.args.skip_story {
            command.arg("--skip-story");
        }
        let mut child = command
            .stdin(if send { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("启动本机桥失败")?;
        let input = child
            .stdin
            .take()
            .map(|mut stdin| stdin.write_all(&self.raw))
            .transpose();
        let output = child.wait_with_output()?;
        ensure!(
            output.status.success(),
            "桥命令 {step} 失败：{}",
            String::from_utf8_lossy(&output.stderr)
        );
        input?;
        let state: Value = serde_json::from_slice(&output.stdout).context("解析本机桥状态")?;
        ensure!(state["planId"] == self.plan_id, "桥回执未绑定指定方案");
        Ok(state)
    }

    fn save(&self, name: &str, state: &Value) -> Result<()> {
        write(
            &self.dir,
            name,
            &json!({"elapsedMs":self.start.elapsed().as_millis(),"state":state}),
        )?;
        Ok(())
    }

    fn run(&self, plan: &Value) -> Result<&'static str> {
        if !self.args.check_only {
            let mut applied = self.command("apply")?;
            self.save("apply.json", &applied)?;
            if applied["status"] == "formation_selected" {
                thread::sleep(Duration::from_millis(500));
                applied = self.command("apply")?;
                self.save("selected-apply.json", &applied)?;
            }
            ensure!(
                matches!(
                    applied["status"].as_str(),
                    Some("formation_pending" | "formation_ready")
                ),
                "未能应用编队：{}",
                applied["reason"]
            );
        }
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if !self.args.check_only {
                thread::sleep(Duration::from_millis(400));
            }
            let checked = self.command("check")?;
            if checked["status"] == "formation_pending"
                && !self.args.check_only
                && Instant::now() < until
            {
                continue;
            }
            self.save("formation.json", &checked)?;
            ensure!(
                checked["status"] == "formation_ready",
                "编队回读未通过：{}",
                checked["reason"]
            );
            break;
        }
        if self.args.check_only {
            return Ok("formation_ready");
        }
        let result = (|| {
            let armed = self.command("arm")?;
            self.save("armed.json", &armed)?;
            ensure!(
                armed["status"] == "armed" && armed["attemptId"] == self.id,
                "未能布置任务：{}",
                armed["reason"]
            );
            eprintln!(
                "队伍已核对。请在 90 秒内手动进入 {} 的同难度演习，结算后保持画面等待自动复验。",
                plan["stageId"]
            );
            let first = self.wait(false)?;
            ensure!(
                first["status"] == "observed_finish"
                    && first["nativeResult"] == 1
                    && first["canVerify"] == true
                    && first["goalMet"] == true,
                "初战未达标：{} {}",
                first["status"],
                first["reason"]
            );
            let verifying = self.command("verify")?;
            self.save("verify.json", &verifying)?;
            ensure!(
                verifying["status"] == "rechecking",
                "复验未启动：{}",
                verifying["reason"]
            );
            let last = self.wait(true)?;
            verify_replay(plan, &first, &last, self.args.speed.parse()?)?;
            Ok("replayed_match")
        })();
        if result.is_err() {
            // 停止也校验尝试标识，不能中断用户另行布置的新任务。
            if let Ok(stopped) = self.command("stop") {
                self.save("stop.json", &stopped)?;
            }
        }
        result
    }

    fn wait(&self, replay: bool) -> Result<Value> {
        let until = Instant::now() + Duration::from_secs(if replay { 670 } else { 720 });
        let mut bound = false;
        loop {
            if Instant::now() >= until {
                bail!("等待演习状态超时");
            }
            thread::sleep(Duration::from_millis(500));
            let state = self.command("status")?;
            ensure!(state["attemptId"] == self.id, "当前任务已切换");
            match (replay, state["status"].as_str()) {
                (false, Some("armed")) | (true, Some("rechecking")) => {}
                (false, Some("running")) => {
                    if !bound {
                        self.save("running.json", &state)?;
                        bound = true;
                    }
                }
                _ => {
                    self.save(
                        if replay {
                            "replay.json"
                        } else {
                            "initial.json"
                        },
                        &state,
                    )?;
                    return Ok(state);
                }
            }
        }
    }
}

// 离线汇总时也逐条对照封存操作，不能只凭客户端的成功状态计入覆盖。
fn verify_operations(plan: &Value, first: &Value) -> Result<()> {
    let actions = plan["actions"].as_array().context("缺少封存动作")?;
    let log = first["operations"].as_array().context("缺少初战操作日志")?;
    ensure!(
        log.len() == actions.len() && first["windowTicks"] == plan["windowTicks"],
        "操作数量或时间窗与方案不符"
    );
    let mut deployed = std::collections::BTreeMap::new();
    for (i, (action, op)) in actions.iter().zip(log).enumerate() {
        let index = i + 1;
        let id = action["charId"].as_str().context("动作缺少干员")?;
        let uid = op["uid"].as_i64().context("缺少原生单位标识")?;
        let at = action["at"].as_f64().context("缺少计划时刻")?;
        let submitted = op["submittedTime"].as_f64().context("缺少提交时刻")?;
        let timestamp = op["timestamp"].as_f64().context("缺少执行时刻")?;
        let latest = op["latestTime"].as_f64().context("缺少时间窗终点")?;
        ensure!(
            op["actionIndex"] == index && op["charId"] == id
                && op["plannedTime"].as_f64() == Some(at)
                && at <= submitted && submitted <= timestamp && timestamp <= latest,
            "第 {index} 步干员、顺序或时间不符"
        );
        let (opcode, tile) = match action["type"].as_str() {
            Some("stageDeploy") => {
                ensure!(op["stageCard"] == true && id == "trap_001_crate" && op["facing"] == 0
                    && action["direction"] == "up", "第 {index} 步关卡装置或朝向不符");
                (0, action)
            }
            Some("deploy") => {
                let facing = match action["direction"].as_str() {
                    Some("up") => 0,
                    Some("right") => 1,
                    Some("down") => 2,
                    Some("left") => 3,
                    _ => bail!("第 {index} 步朝向无效"),
                };
                ensure!(op["facing"] == facing && deployed.insert(id, (uid, action)).is_none(),
                    "第 {index} 步朝向不符或重复部署");
                (0, action)
            }
            Some(kind @ ("retreat" | "skill")) => {
                let (unit, tile) = if kind == "retreat" {
                    deployed.remove(id)
                } else {
                    deployed.get(id).copied()
                }.context("操作对象尚未部署")?;
                ensure!(unit == uid, "第 {index} 步操作对象不符");
                (if kind == "retreat" { 1 } else { 2 }, tile)
            }
            _ => bail!("第 {index} 步动作类型无效"),
        };
        ensure!(op["op"] == opcode && op["row"] == tile["row"] && op["col"] == tile["col"],
            "第 {index} 步类型或位置与方案不符");
    }
    Ok(())
}

// 仅接受原生回放队列耗尽后给出的明确漏怪战败。同步、超时和操作错误都须停下排查。
pub fn replay_defeat(plan: &Value, first: &Value, last: &Value, speed: u8) -> bool {
    let outcome = &last["replayOutcome"];
    last["status"] == "recheck_blocked" && last["verified"] == false
        && last["firstDivergence"]["phase"] == "replay"
        && last["reason"].as_str().is_some_and(|s| s.ends_with("native recheck result differs: result"))
        && outcome["result"] == 2 && outcome["life"] == 0
        && outcome["leaks"].as_u64().is_some_and(|n| n > 0)
        && outcome["kills"].is_u64() && outcome["rank"].is_i64()
        && verify_identity(plan, first, last, speed).is_ok()
}

pub fn verify_replay(plan: &Value, first: &Value, last: &Value, speed: u8) -> Result<()> {
    ensure!(
        last["status"] == "replayed_match" && last["verified"] == true && last["goalMet"] == true,
        "复验未通过：{} {}",
        last["status"],
        last["reason"]
    );
    verify_identity(plan, first, last, speed)?;
    for (key, original) in [
        ("result", "nativeResult"),
        ("rank", "nativeRank"),
        ("life", "life"),
        ("kills", "kills"),
        ("leaks", "leaks"),
    ] {
        ensure!(
            last["replayOutcome"][key] == first[original] && !first[original].is_null(),
            "原生复验结算字段不匹配：{key}"
        );
    }
    Ok(())
}

fn verify_identity(plan: &Value, first: &Value, last: &Value, speed: u8) -> Result<()> {
    ensure!(
        first["status"] == "observed_finish" && first["nativeResult"] == 1
            && first["canVerify"] == true && first["goalMet"] == true
            && first["requestedSpeed"] == speed && first["searchSpeed"] == speed,
        "原生初战缺少胜利或倍率证据"
    );
    ensure!(
        last["requestedSpeed"] == speed && last["searchSpeed"] == speed && last["replaySpeed"] == speed,
        "复验倍率不一致"
    );
    for field in [
        "attemptId",
        "planId",
        "source",
        "goal",
        "clientVersion",
        "plannedResVersion",
        "battleId",
        "stage",
        "difficulty",
        "seed",
        "operations",
        "nativeResult",
        "nativeRank",
        "life",
        "kills",
        "leaks",
    ] {
        ensure!(
            !first[field].is_null() && first[field] == last[field],
            "复验字段不一致：{field}"
        );
    }
    ensure!(
        first["stage"] == plan["stageId"]
            && first["difficulty"] == plan["difficulty"]
            && (plan["goal"] != "perfect" || first["leaks"] == 0),
        "执行场次或通关目标与方案不符"
    );
    verify_operations(plan, first)
}
