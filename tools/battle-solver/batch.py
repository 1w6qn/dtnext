"""按当前发布封存一批关卡的方案，并按独立复验回执恢复进度。"""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import time
import threading
from uuid import uuid4


def read(path):
    return json.loads(path.read_bytes())


def save(path, data):
    temp = path.with_suffix(f".{uuid4().hex}.tmp")
    temp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    temp.replace(path)


def digest(path):
    return sha256(path.read_bytes().removeprefix(b"\xef\xbb\xbf")).hexdigest()


def require(ok, message):
    if not ok:
        raise ValueError(message)


def inventory(root, config):
    temp = root / f"inventory-{uuid4().hex}.tmp"
    cmd = [config["solver"], "inventory", "--levels", config["levels"], "--out", temp]
    for runs in [*config["history"], root / "runs"]:
        cmd.extend(["--runs", runs])
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL)
    data = read(temp)
    temp.replace(root / "inventory.json")
    native = data["summary"]["native"]
    require(not data["unresolved"] and not native["rejectedRecords"] and not native["incompleteAttempts"],
            "索引缺失、回执被拒或场次未完成，见 inventory.json。请核对后续跑")
    return data


def exclusion(stage):
    if stage["route"] == "story":
        return "story"
    if stage.get("map", {}).get("status") != "parsed":
        return "missingMap"
    if not stage["canPractice"]:
        return "noPractice"
    if stage["route"] == "fixed":
        return "fixed"
    if stage["route"] not in ("ordinary", "challenge", "variant") or stage["difficulty"] not in (1, 2):
        return "unsupportedRoute"
    return None


def summarize(root, config, data):
    rows = []
    for stage in data["stages"]:
        key = stage["stageId"]
        row = dict(stageId=key, route=stage["route"], zoneId=stage["zoneId"])
        rows.append(row)
        reason = exclusion(stage)
        if reason:
            row["state"] = reason
            continue
        attempts = [a for a in (stage.get("attempts") or []) if not a["checkOnly"]
                    and a["rosterSha256"] == config["rosterSha256"] and a["goal"] == "perfect"
                    and not a["withoutCrates"] and not any(a["constraints"].values())]
        row["verified"] = [a["attemptId"] for a in attempts if a["verified"]]
        def failure(a):
            if (a.get("firstDivergence") or {}).get("reason") == "native tick budget exhausted":
                return "tickBudget"
            return a["failureKind"]

        row["failures"] = dict(Counter(failure(a) for a in attempts if not a["verified"]))
        passed = {a["planId"] for a in attempts if a["verified"]}
        failed = {a["planId"] for a in attempts if not a["verified"]}
        row["mixedPlans"] = sorted(passed & failed)
        folder = root / "runs" / ("base-" + sha256(key.encode()).hexdigest()[:20])
        if folder.exists():
            record = read(folder / "offline.json")
            require(record["stageId"] == key, f"缓存关卡不符 {folder}")
            row["offline"] = record
            row["run"] = folder.name
        local = [a for a in attempts if Path(a["path"]).parent.parent.resolve() == root / "runs"]
        if row["verified"]:
            row["state"] = "verified"
        elif local:
            row["state"] = "failed"
            last = max(local, key=lambda a: int(a["startedNs"]))
            if failure(last) in ("settlement", "earlyDefeat", "replayDefeat", "occupied"):
                row["feedback"] = last["path"]
            elif failure(last) == "tickBudget":
                previous = Path(last["path"])
                if read(previous / "attempt.json")["ticks"] < 18000:
                    row["budgetRetry"] = previous.parent.name
        elif "offline" in row:
            row["state"] = row["offline"]["kind"]
        else:
            row["state"] = "pending"
    offline = [r["offline"] for r in rows if "offline" in r]
    counts = dict(Counter(r["state"] for r in rows))
    times = sorted(r["wallMs"] for r in offline)
    summary = dict(total=len(rows), states=counts, solved=len(offline),
                   offline=dict(Counter(r["kind"] for r in offline)),
                   actionStages=dict(Counter(action for r in offline for action in r.get("actions", {}))),
                   mixedStages=sum(bool(r.get("mixedPlans")) for r in rows),
                   trials=dict(Counter(r["trialReason"] for r in offline if r["kind"] == "trial")),
                   reasons=dict(Counter(r["reason"] for r in offline if "reason" in r).most_common()),
                   failures=dict(sum((Counter(r.get("failures", {})) for r in rows), Counter())),
                   latencyMs={f"p{p}": times[(len(times)*p-1)//100] for p in (50, 95, 99)} if times else {})
    save(root / "summary.json", dict(config=config, summary=summary, stages=rows))
    print(json.dumps({k: v for k, v in summary.items() if k != "reasons"}, ensure_ascii=False), flush=True)
    return rows


def classify(folder, stage, config, code):
    if (folder / "error.json").exists():
        return dict(kind="solveError", reason=read(folder / "error.json")["error"])
    if not (folder / "solution.json").exists():
        return dict(kind="processError", reason=f"solver exit {code}")
    solution = read(folder / "solution.json")
    report = read(folder / "report.json")
    problem = read(folder / "input.json")
    require(problem["rosterSha256"] == config["rosterSha256"] and
            problem["levelSha256"] == stage["map"]["sha256"] and
            problem["contentHash"] == config["contentHash"] and
            report["stageId"] == problem["stageId"] == stage["stageId"] and
            solution["reportSha256"] == digest(folder / "report.json"),
            f"批次输入变化 {folder}")
    status = solution["status"]
    metrics = dict(evaluations=solution["evaluations"], elapsedMs=solution["elapsedMs"])
    if "planId" in solution:
        require((status == "predicted" and code == 0 or
                 status == "candidate" and code == 2 and report.get("trialReason") in ("simulationMiss", "unmodeledDevices", "unmodeledMechanics"))
                and solution["planId"] == digest(folder / "plan.json"), f"封存结果异常 {folder}")
        return dict(kind="predicted" if status == "predicted" else "trial",
                    planId=solution["planId"], trialReason=report.get("trialReason"),
                    devices=report.get("trialDevices", []), mechanics=report.get("trialMechanics", []),
                    actions=dict(Counter(a["type"] for a in report["actions"])),
                    firstPassFinished=report.get("firstPassFinished"), refined=report.get("refineEvaluations", 0),
                    **metrics)
    if report.get("draftReason"):
        return dict(kind="draft", reason=report["draftReason"].split("，仅生成候选")[0], **metrics)
    if status == "not-found":
        return dict(kind="miss", reason="未在预算内达标", **metrics)
    return dict(kind="unsealed", reason=solution.get("unavailable", status), **metrics)


class Worker:
    """一个线程独占一个离线进程。超时仅终止本题所在进程，下题重建。"""
    def __init__(self, root, config):
        self.root, self.config = root, config
        self.proc = None

    def close(self):
        if self.proc:
            self.proc.stdin.close()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
            self.proc.stdout.close()
            self.proc = None

    def request(self, cmd):
        if not self.proc:
            with (self.root / "worker.log").open("ab") as log:
                self.proc = subprocess.Popen([cmd[0], "offline-worker", self.config["roster"]],
                                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log)
        proc = self.proc
        expired = threading.Event()

        def stop():
            expired.set()
            proc.kill()

        timer = threading.Timer(self.config["timeout"], stop)
        timer.start()
        try:
            proc.stdin.write(json.dumps(list(map(str, cmd[1:]))).encode() + b"\n")
            proc.stdin.flush()
            line = proc.stdout.readline().strip()
        finally:
            timer.cancel()
            timer.join()
        if expired.is_set():
            self.close()
            raise subprocess.TimeoutExpired(cmd, self.config["timeout"])
        require(line in (b"0", b"1", b"2"), "离线进程异常终止，见 worker.log")
        return int(line)


def solve_one(root, config, stage, feedback=None, worker=None):
    key = stage["stageId"]
    folder = root / "work" / uuid4().hex
    cmd = [config["solver"], "--stage", key, "--roster", config["roster"], "--levels", config["levels"],
           "--run-dir", folder, "--max-evaluations", str(config["budget"]), "--estimate-fragments"]
    if config["trial"]:
        cmd.append("--native-trial")
    if config.get("refine"):
        cmd.extend(["--refine-evaluations", str(config["refine"])])
    if feedback:
        cmd.extend(["--feedback", feedback])
    start = time.monotonic()
    try:
        if worker:
            code = worker.request(cmd)
        else:
            code = subprocess.run(cmd, stdout=subprocess.DEVNULL, timeout=config["timeout"]).returncode
    except subprocess.TimeoutExpired:
        record = dict(kind="timeout", reason="单关超时")
    else:
        record = classify(folder, stage, config, code)
    if record["kind"] in ("timeout", "processError"):
        # 未写完的方案留在 work，避免部分写入的 plan.json 混入验收。
        record["work"] = folder.name
        folder = root / "work" / uuid4().hex
    folder.mkdir(exist_ok=True)
    record.update(stageId=key, wallMs=round((time.monotonic()-start)*1000))
    save(folder / "offline.json", record)
    name = "retry-" + uuid4().hex if feedback else "base-" + sha256(key.encode()).hexdigest()[:20]
    folder.rename(root / "runs" / name)
    return record, name


def solve(root, config, data, rows, args):
    stages = {s["stageId"]: s for s in data["stages"]}
    todo = [stages[r["stageId"]] for r in rows if r["state"] == "pending"
            and (not args.prefix or r["stageId"].startswith(tuple(args.prefix)))]
    todo.sort(key=lambda s: (not s["stageId"].startswith(("main_", "sub_")), s["stageId"]))
    todo = todo[:args.limit]
    counts = Counter()
    start = time.monotonic()
    workers = []
    state = threading.local()

    def task(stage):
        if not hasattr(state, "worker"):
            state.worker = Worker(root, config)
            workers.append(state.worker)
        return solve_one(root, config, stage, worker=state.worker)

    try:
        with ThreadPoolExecutor(args.jobs) as pool:
            futures = [pool.submit(task, stage) for stage in todo]
            try:
                for i, future in enumerate(as_completed(futures), 1):
                    record, _ = future.result()
                    counts[record["kind"]] += 1
                    if i % 100 == 0 or i == len(todo):
                        print(f"{i}/{len(todo)} {time.monotonic()-start:.1f}s {dict(counts)}", flush=True)
            finally:
                for future in futures:
                    future.cancel()
    finally:
        for worker in workers:
            worker.close()


def practice(root, config, data, rows, args):
    require(0 <= args.retry <= 20, "重搜次数应在 0 到 20 之间")
    script = Path(__file__).with_name("practice-series.ps1").resolve()
    kinds = ["predicted", "trial"] if args.include_trials else ["predicted"]
    require(not (args.retry_failed and args.sample), "失败重搜和分组抽样请分批执行")
    if args.retry_failed:
        kinds.insert(0, "failed")
    stages = {s["stageId"]: s for s in data["stages"]}
    todo = [r for r in rows if r["state"] in kinds and
            (not args.action_filter or args.action_filter in r.get("offline", {}).get("actions", {})) and
            (r["state"] != "failed" or (("feedback" in r or "budgetRetry" in r) and r.get("offline", {}).get("kind") in kinds)) and
            (not args.prefix or r["stageId"].startswith(tuple(args.prefix)))]
    if args.sample:
        def group(row):
            offline = row["offline"]
            return (row["zoneId"], row["route"], offline.get("trialReason"), tuple(offline.get("devices", [])), tuple(offline.get("mechanics", [])))

        def duration(row):
            report = read(root / "runs" / row["run"] / "report.json")
            return report["prediction"]["seconds"]

        seen = {group(r) for r in rows if r["state"] in ("verified", "failed") and "offline" in r}
        sample = []
        for row in sorted(todo, key=duration):
            key = group(row)
            if key not in seen:
                sample.append(row)
                seen.add(key)
        todo = sample
    else:
        todo.sort(key=lambda r: (kinds.index(r["state"]), not r["stageId"].startswith(("main_", "sub_")), r["stageId"]))
    todo = todo[:args.limit]
    print(f"本次计划演习 {len(todo)} 关，{args.speed}×，每关追加重搜上限 {args.retry}", flush=True)
    if args.preview:
        save(root / "queue.json", [dict(stageId=r["stageId"], state=r["state"], run=r["run"]) for r in todo])
        return
    require(args.launch and args.team, "实机执行需要 --launch 和 --team")
    for i, row in enumerate(todo, 1):
        if (root / "pause").exists():
            print("批次已暂停，未开始下一关", flush=True)
            break
        record, name = row["offline"], row["run"]
        if "budgetRetry" in row:
            name = row["budgetRetry"]
            solution = read(root / "runs" / name / "solution.json")
            record = dict(kind="predicted" if solution["status"] == "predicted" else "trial",
                          planId=solution["planId"])
            if record["kind"] not in kinds:
                continue
        elif row["state"] == "failed":
            record, name = solve_one(root, config, stages[row["stageId"]], row["feedback"])
            if record["kind"] not in kinds:
                print(f'{row["stageId"]} 重搜未入队 {record["kind"]} {name}', flush=True)
                continue
        folder = root / "runs" / name
        plan = read(folder / "plan.json")
        problem = read(folder / "input.json")
        require(plan["stageId"] == row["stageId"] and plan["goal"] == "perfect"
                and digest(folder / "plan.json") == record["planId"]
                and problem["rosterSha256"] == digest(Path(config["roster"])) == config["rosterSha256"]
                and not any(problem["constraints"].values())
                and ("budgetRetry" in row or not any(folder.glob("attempt-*"))), f"方案或尝试状态变化 {folder}")
        print(f'{i}/{len(todo)} {row["stageId"]} {record["kind"]}', flush=True)
        cmd = ["pwsh", "-NoProfile", "-File", script, "-LaunchPath", args.launch.resolve(strict=True),
               "-RunDir", folder, "-Team", str(args.team), "-Speed", str(args.speed),
               "-Solver", config["solver"], "-Roster", config["roster"],
               "-RetryLimit", str(args.retry), "-ContinueOnDefeat"]
        if not args.include_trials:
            cmd.append("-PredictedOnly")
        if args.skip_story:
            cmd.append("-SkipStory")
        event = dict(stageId=row["stageId"], run=name, startedNs=str(time.time_ns()))
        result = subprocess.run(cmd)
        event.update(endedNs=str(time.time_ns()), exitCode=result.returncode)
        with (root / "practice.jsonl").open("a", encoding="utf-8") as stream:
            stream.write(json.dumps(event, ensure_ascii=False) + "\n")
        if result.returncode == 3:
            print(f'{row["stageId"]} 未选关，客户端确认不可用', flush=True)
            continue
        result.check_returncode()


def main():
    if sys.platform == "win32" and not sys.stdout.isatty():
        sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--solver", type=Path, default=Path("target/release/battle-solver.exe"))
    actions = parser.add_subparsers(dest="action", required=True)
    actions.add_parser("status")
    offline = actions.add_parser("solve")
    offline.add_argument("--levels", type=Path, required=True)
    offline.add_argument("--roster", type=Path, required=True)
    offline.add_argument("--history", type=Path, action="append", default=[])
    offline.add_argument("--jobs", type=int, default=4)
    offline.add_argument("--budget", type=int, default=192)
    offline.add_argument("--timeout", type=int, default=120)
    offline.add_argument("--refine", type=int, default=256, help="未达标时追加的补防及换位评估次数")
    offline.add_argument("--native-trial", action="store_true")
    live = actions.add_parser("practice")
    live.add_argument("--launch", type=Path)
    live.add_argument("--team", type=int, choices=range(1, 5))
    live.add_argument("--preview", action="store_true", help="只生成 queue.json，不启动客户端操作")
    live.add_argument("--speed", type=int, choices=(2, 4, 8, 16, 32), default=32)
    live.add_argument("--retry", type=int, default=0)
    live.add_argument("--sample", action="store_true", help="每种分区、入口、试跑原因与装置组合只取最短一关")
    live.add_argument("--action", dest="action_filter", choices=("retreat", "skill", "stageDeploy"), help="只排入含指定战术动作的方案")
    for sub in (offline, live):
        sub.add_argument("--prefix", action="append", default=[])
    live.add_argument("--include-trials", action="store_true")
    live.add_argument("--retry-failed", action="store_true")
    live.add_argument("--skip-story", action="store_true")
    for sub in (offline, live):
        sub.add_argument("--limit", type=int)
    args = parser.parse_args()
    if getattr(args, "limit", None) is not None:
        require(args.limit > 0, "limit 须为正数")
    root = args.root.resolve()
    if args.action == "solve":
        root.mkdir(parents=True, exist_ok=True)
    with (root / "batch.lock").open("a+b") as lock:
        lock.seek(0)
        if sys.platform == "win32":
            import msvcrt
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        run(root, args)


def run(root, args):
    manifest = root / "batch.json"
    if args.action == "solve":
        require(1 <= args.jobs <= 32 and 1 <= args.budget <= 2000 and 0 <= args.refine <= 2000 and args.timeout > 0, "无效的并发或预算")
        config = dict(solver=str(args.solver.resolve(strict=True)), roster=str(args.roster.resolve(strict=True)),
                      levels=str(args.levels.resolve(strict=True)), trial=args.native_trial,
                      budget=args.budget, refine=args.refine, timeout=args.timeout,
                      history=[str(p.resolve(strict=True)) for p in args.history])
        (root / "runs").mkdir(parents=True, exist_ok=True)
        (root / "work").mkdir(exist_ok=True)
    else:
        config = read(manifest)
    require(config["solver"] == str(args.solver.resolve(strict=True)), "请指定本批实际使用的 --solver")
    config.update(rosterSha256=digest(Path(config["roster"])), solverSha256=digest(Path(config["solver"])))
    if manifest.exists():
        saved = read(manifest)
        require(all(saved.get(k) == v for k, v in config.items()), "求解器、名单或参数发生变化，请新建批次")
    data = inventory(root, config)
    maps = [(s["stageId"], s.get("map", {}).get("sha256")) for s in data["stages"]]
    config.update(release=data["release"], contentHash=data["contentHash"],
                  mapsSha256=sha256(json.dumps(maps).encode()).hexdigest())
    if manifest.exists():
        require(config == read(manifest), "发布、地图、求解器、名单或参数发生变化，请新建批次")
    else:
        require(not any((root / "runs").iterdir()), "新批次需要空的 runs 目录")
        save(manifest, config)
    rows = summarize(root, config, data)
    if args.action == "status":
        return
    if args.action == "practice" and args.preview:
        return practice(root, config, data, rows, args)
    try:
        if args.action == "solve":
            solve(root, config, data, rows, args)
        else:
            practice(root, config, data, rows, args)
    finally:
        summarize(root, config, inventory(root, config))


if __name__ == "__main__":
    main()
