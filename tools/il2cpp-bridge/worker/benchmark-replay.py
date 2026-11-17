"""Sequential fresh-process benchmark of explicitly selected offline replay tools.

Requires psutil for 25 ms owned-process-tree sampling. Never discovers a game,
account or replay. Keeps every output and validates it against an explicit known
native result. Profile runs instrument only generated Lua, not production files.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import sys
import time


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8-sig"))


def write_json(path, value):
    Path(path).write_text(json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n", encoding="utf8")


def sha256(path):
    return hashlib.file_digest(Path(path).open("rb"), "sha256").hexdigest()


def stable_result(result):
    if not (result.get("completed") is True and result.get("battleStatsProduced") is True
            and result.get("status") == "completed" and result.get("source") == "native-il2cpp"):
        raise ValueError("Native execution did not produce an accepted complete result")
    diagnostics = result["diagnostics"]
    if not (all(diagnostics.get(key) is True for key in ("nullGraphics", "manualOnly", "emptySession"))
            and diagnostics.get("pendingLogs") == 0 and diagnostics.get("retryLogs") == 0):
        raise ValueError("Native isolation/replay queues failed benchmark validation")
    stats = {key: value for key, value in result["stats"].items() if key not in ("endTs", "extraInfo", "idList")}
    return {
        "stageId": result["stageId"], "completeTime": result["completeTime"],
        "nativeTicks": diagnostics["nativeTicks"], "battleRank": result["battleRank"],
        "completeProgress": result["completeProgress"], "stats": stats,
        "idListMembers": sorted(result["stats"]["idList"]),
        "outcome": {key: value for key, value in result["outcome"].items() if key != "saveTime"},
        "finishOutcome": result["finishOutcome"],
        "effectiveRng": {point: {stream: result[point][stream]["legacy"] for stream in ("important", "trivial")}
                         for point in ("rngStates", "rngStatesAtStart")},
    }


def profile_child(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("--stage", required=True, type=Path)
    parser.add_argument("--request", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args(argv)
    folder = Path(__file__).resolve().parent
    sys.path.insert(0, str(folder))
    spec = importlib.util.spec_from_file_location("benchmark_native_simulator", folder / "simulate-replay.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    original = module.make_script

    def instrument(*parameters):
        source = original(*parameters)
        edits = [
            ("local U=CS.UnityEngine\n", "local U=CS.UnityEngine\nlocal benchClock=CS.System.Diagnostics.Stopwatch\nlocal benchStart=benchClock.GetTimestamp()\n"),
            ("local sceneKey=", "local benchSceneStart=benchClock.GetTimestamp()\nlocal sceneKey="),
            ("local controllers=", "local benchSceneReady=benchClock.GetTimestamp()\nlocal controllers="),
            ("controller:StartGame()", "local benchReplayStart=benchClock.GetTimestamp()\ncontroller:StartGame()"),
            ("assert(ticks>3,", "local benchReplayEnd=benchClock.GetTimestamp()\nassert(ticks>3,"),
            ("local out=assert(io.open(workerResultPath..'.partial','wb'))", """local benchEnd=benchClock.GetTimestamp()
local frequency=benchClock.Frequency
local function seconds(a,b)return number((b-a)/frequency)end
local benchJson='{"clock":"System.Diagnostics.Stopwatch","setupSeconds":'..seconds(benchStart,benchSceneStart)..',"sceneLoadSeconds":'..seconds(benchSceneStart,benchSceneReady)..',"replayPrepareSeconds":'..seconds(benchSceneReady,benchReplayStart)..',"replayTicksSeconds":'..seconds(benchReplayStart,benchReplayEnd)..',"statsAndValidationSeconds":'..seconds(benchReplayEnd,benchEnd)..',"luaTaskToResultSeconds":'..seconds(benchStart,benchEnd)..'}'
local benchFile=assert(io.open(workerResultPath..'.benchmark.json','wb'))
assert(benchFile:write(benchJson));assert(benchFile:close())
local out=assert(io.open(workerResultPath..'.partial','wb'))"""),
        ]
        for old, new in edits:
            if source.count(old) != 1:
                raise ValueError("Profile instrumentation anchor drifted: " + old)
            source = source.replace(old, new, 1)
        return source

    module.make_script = instrument
    result = module.simulate(args.stage, args.request.read_bytes(), args.output)
    print(json.dumps({"status": result["status"], "output": str(args.output)}, ensure_ascii=False))
    return 0 if result["completed"] else 3


def measure(command, cwd, output, worker_exe):
    import psutil
    output.mkdir()
    known = {}
    peak_tree_rss = peak_worker_rss = worker_peak_wset = samples = 0
    sampling_errors = set()
    started = time.perf_counter()
    with (output / "stdout.log").open("xb") as stdout, (output / "stderr.log").open("xb") as stderr:
        child = subprocess.Popen(command, cwd=cwd, stdout=stdout, stderr=stderr,
                                 creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        root = psutil.Process(child.pid)
        while True:
            try:
                processes = [root, *root.children(recursive=True)]
            except psutil.NoSuchProcess:
                processes = []
            tree_rss = 0
            for process in processes:
                try:
                    info = process.memory_info()
                    tree_rss += info.rss
                    identity = (process.pid, process.create_time())
                    cpu = process.cpu_times()
                    is_worker = os.path.normcase(process.exe()) == os.path.normcase(str(worker_exe))
                    known[identity] = {"pid": process.pid, "name": process.name(), "cpuSecondsSampled": cpu.user + cpu.system,
                                       "isWorker": is_worker}
                    if is_worker:
                        peak_worker_rss = max(peak_worker_rss, info.rss)
                        worker_peak_wset = max(worker_peak_wset, getattr(info, "peak_wset", info.rss))
                except psutil.NoSuchProcess:
                    pass
                except psutil.AccessDenied:
                    sampling_errors.add("access-denied")
            samples += 1
            peak_tree_rss = max(peak_tree_rss, tree_rss)
            if child.poll() is not None:
                break
            # The simulator enforces its own owned-worker timeout and cleanup.
            # This wrapper never kills by image name or touches other processes.
            time.sleep(0.025)
        elapsed = time.perf_counter() - started
    if child.returncode != 0:
        raise RuntimeError("Benchmark child failed; retained logs: " + str(output))
    if not any(row["isWorker"] for row in known.values()):
        raise RuntimeError("Owned worker was not observed by process sampler")
    return {"wallSeconds": elapsed, "peakTreeRssMiB": peak_tree_rss / 1048576,
            "peakWorkerRssMiB": peak_worker_rss / 1048576, "workerPeakWorkingSetMiB": worker_peak_wset / 1048576,
            "cpuSecondsSampled": sum(row["cpuSecondsSampled"] for row in known.values()),
            "samples": samples, "samplingErrors": sorted(sampling_errors), "processes": list(known.values())}


def distribution(values):
    return {"n": len(values), "min": min(values), "median": statistics.median(values),
            "mean": statistics.mean(values), "max": max(values),
            "stdev": statistics.stdev(values) if len(values) > 1 else 0}


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("stage", "request", "replay", "checkin", "expected", "output"):
        parser.add_argument("--" + name, required=True, type=Path)
    parser.add_argument("--runs", type=int, default=5, choices=range(2, 31))
    parser.add_argument("--profile-runs", type=int, default=3, choices=range(0, 11))
    args = parser.parse_args(argv)
    import psutil
    for name in ("stage", "request", "replay", "checkin", "expected"):
        setattr(args, name, getattr(args, name).resolve(strict=True))
    args.output = args.output.absolute()
    args.output.mkdir(parents=True, exist_ok=False)
    folder = Path(__file__).resolve().parent
    bridge = folder.parent
    node = shutil.which("node")
    if not node:
        raise ValueError("node not found")
    expected = read_json(args.expected)
    stable = stable_result(expected)
    report = {
        "schemaVersion": 1, "startedUtc": datetime.now(timezone.utc).isoformat(), "status": "running",
        "environment": {"platform": platform.platform(), "python": sys.version, "psutil": psutil.__version__,
                        "logicalCpus": psutil.cpu_count(), "physicalCpus": psutil.cpu_count(logical=False),
                        "totalRamGiB": psutil.virtual_memory().total / 1073741824},
        "method": {"freshProcessEveryRun": True, "warmupsPerMode": 1, "runsPerMode": args.runs,
                   "batchTicks": 120, "sampleIntervalSeconds": 0.025, "concurrency": 1,
                   "diskCache": "OS cache not flushed; warmed sequential restarts, not cold disk",
                   "memory": "simultaneous RSS sum of sampled owned descendants; worker peak_wset observed before exit",
                   "cpu": "sum of last sampled process CPU times; approximate lower bound",
                   "excludes": ["staging/export time", "game installation", "network", "benchmark parent process"],
                   "profile": "separate generated-script-only Stopwatch probes; excluded from baseline"},
        "inputs": {name: str(getattr(args, name)) for name in ("stage", "request", "replay", "checkin", "expected")},
        "inputHashes": {name: sha256(getattr(args, name)) for name in ("request", "replay", "expected")},
        "commands": [], "runs": [], "summary": {},
    }
    for index in range(args.runs + 1):
        for mode in ("native-python", "checkin-cli"):
            label = f"{mode}-{'warmup' if index == 0 else str(index).zfill(2)}"
            run_dir = args.output / label
            if mode == "native-python":
                result_path = run_dir / "native/result.json"
                command = [sys.executable, str(folder / "simulate-replay.py"), "--stage", str(args.stage),
                           "--request", str(args.request), "--output", str(run_dir / "native")]
                cwd = bridge
            else:
                result_path = run_dir / "result.json"
                command = [node, "-r", "ts-node/register", "scripts/native-battle-data.ts", "--replay", str(args.replay),
                           "--bridge-dir", str(bridge), "--stage", str(args.stage), "--out", str(result_path)]
                cwd = args.checkin
            report["commands"].append({"label": label, "cwd": str(cwd), "argv": command})
            row = measure(command, cwd, run_dir, args.stage / "worker.exe")
            result = read_json(result_path)
            if stable_result(result) != stable:
                raise ValueError("Battle statistics/effective RNG drift: " + str(result_path))
            row.update(mode=mode, warmup=index == 0, label=label, resultPath=str(result_path),
                       resultSha256=sha256(result_path), stableResultMatches=True,
                       realtimeFactor=result["completeTime"] / row["wallSeconds"],
                       ticksPerSecond=result["diagnostics"]["nativeTicks"] / row["wallSeconds"])
            if mode == "native-python":
                row["workerLifecycleSeconds"] = read_json(run_dir / "native/probe/result.json")["elapsedSeconds"]
            report["runs"].append(row)
            write_json(args.output / "benchmark.json", report)
            print(json.dumps({key: row[key] for key in ("label", "wallSeconds", "peakTreeRssMiB", "realtimeFactor")}), flush=True)
    for index in range(args.profile_runs):
        label = f"native-profile-{index + 1:02d}"
        run_dir = args.output / label
        command = [sys.executable, str(Path(__file__).resolve()), "--profile-child", "--stage", str(args.stage),
                   "--request", str(args.request), "--output", str(run_dir / "native")]
        report["commands"].append({"label": label, "cwd": str(bridge), "argv": command})
        row = measure(command, bridge, run_dir, args.stage / "worker.exe")
        result_path = run_dir / "native/result.json"
        if stable_result(read_json(result_path)) != stable:
            raise ValueError("Profile result drift: " + str(result_path))
        row.update(mode="native-profile", warmup=False, label=label, stableResultMatches=True,
                   resultPath=str(result_path), timings=read_json(run_dir / "native/native-result.json.benchmark.json"),
                   workerLifecycleSeconds=read_json(run_dir / "native/probe/result.json")["elapsedSeconds"])
        report["runs"].append(row)
        write_json(args.output / "benchmark.json", report)
        print(json.dumps({"label": label, "wallSeconds": row["wallSeconds"], "timings": row["timings"]}), flush=True)
    for mode in ("native-python", "checkin-cli", "native-profile"):
        rows = [row for row in report["runs"] if row["mode"] == mode and not row["warmup"]]
        if rows:
            summary = {key: distribution([row[key] for row in rows])
                       for key in ("wallSeconds", "peakTreeRssMiB", "peakWorkerRssMiB", "cpuSecondsSampled")}
            if mode == "native-profile":
                summary["timings"] = {key: distribution([row["timings"][key] for row in rows])
                                      for key in rows[0]["timings"] if key != "clock"}
            else:
                summary["realtimeFactor"] = distribution([row["realtimeFactor"] for row in rows])
                summary["ticksPerSecond"] = distribution([row["ticksPerSecond"] for row in rows])
            report["summary"][mode] = summary
    report.update(status="completed", finishedUtc=datetime.now(timezone.utc).isoformat(),
                  allResultsStable=True, acceptedRuns=len(report["runs"]))
    write_json(args.output / "benchmark.json", report)
    print(json.dumps({"status": "completed", "report": str(args.output / "benchmark.json"), "runs": len(report["runs"])}), flush=True)
    return 0


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--profile-child":
        raise SystemExit(profile_child(sys.argv[2:]))
    raise SystemExit(main(sys.argv[1:]))
