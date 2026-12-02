"""Replay successive Journals on fresh native scenes in a shared worker."""
import hashlib
import itertools
import json
from pathlib import Path
import time


# The native Lua bridge returns at most 32 values, including coroutine state and step count.
MAX_CASES_PER_PROCESS = 30
CASE_BOUNDARY = "-- Per-battle state starts here."


def _row(api, task):
    data = task["bindings"]
    return ("{stage=" + api.lua_string(data["stageId"]) + ",level=" + api.lua_string(data["levelId"])
            + ",scene=" + (api.lua_string(data["sceneKey"]) if "sceneKey" in data else "nil")
            + ",journal=" + api.lua_string(data["journalJson"]) + ",players=" + api.lua_string(data["advancedJson"])
            + ",path=" + api.lua_string((task["output"] / "native-result.json").as_posix())
            + ",ticks=" + str(task["ticks"]) + ",hash=" + api.lua_string(task["requestSha256"]) + "}")


def battle_program(source, *, batch):
    bootstrap, boundary, body = source.partition(CASE_BOUNDARY)
    if not boundary or CASE_BOUNDARY in body:
        raise ValueError("Missing unique native per-battle entry point")
    body = body.split("\n", 1)[1]
    return (("local workerSessionStart=CS.UnityEngine.Time.realtimeSinceStartup\n" if batch else "") + bootstrap
            + ("\nlocal workerReplayBatch=true\n" if batch else "\n")
            + "local function runWorkerBattle(workerStageId,workerLevelId,workerSceneKey,workerJournalJson,"
            + "workerAdvancedJson,workerResultPath,workerMaxTicks" + ("" if batch else ",workerPredefinedSquad")
            + ")\n" + body + "\nend\n")


def _script_parts(task):
    source = (task["output"] / "replay-task.lua").read_text(encoding="utf8")
    first = battle_program(source, batch=True) + "local workerCases={\n"
    last = "\n}\n" + (Path(__file__).resolve().parents[1] / "lua/worker/replay_batch.lua").read_text(encoding="utf8")
    return first, last


def _shared(api, root, numbered_jobs, timeout, low_latency):
    """Split at the existing native source/result limits, keeping request order intact."""
    offset = 0
    rows = [_row(api, task) for _, _, task in numbered_jobs]
    while offset < len(rows):
        index, job, first_task = numbered_jobs[offset]
        first, last = _script_parts(first_task)
        clock_header = "local workerSessionBudget="
        used = len((first + last + clock_header).encode("utf8")) + 8
        end = offset
        while end < min(len(rows), offset + MAX_CASES_PER_PROCESS):
            size = len(rows[end].encode("utf8")) + 2
            if used + size > api.MAX_SCRIPT_BYTES:
                break
            used += size
            end += 1
        if end <= offset + 1:
            probe, probe_dir = _single_probe(api, first_task, low_latency)
            yield index, api._finish_replay(job, probe, probe_dir, 0), None
            offset += 1
            continue
        group = numbered_jobs[offset:end]
        group_dir = root / f"worker-{index:04}"
        group_dir.mkdir()
        program = group_dir / "replay-task.lua"
        probe_dir = group_dir / "probe"
        # Stage older V079 worker binaries at their 120-second limit unless the caller
        # explicitly gives the batch a longer deadline on a compatible worker.
        deadline = timeout or min(120, sum(t["timeout"] for _, _, t in group))
        program.write_text(f"{clock_header}{deadline}\n" + first + ",\n".join(rows[offset:end]) + last,
                           encoding="utf8", newline="\n")
        probe = api.RUNNER.run(first_task["stage"], probe_dir, program, deadline, False, True,
                               max_unity_log=api.RUNNER.MAX_UNITY_LOG, resource_failure_tokens=api.RESOURCE_FAILURES,
                               low_latency=low_latency)
        reports = ((probe.get("nativeReport") or {}).get("details") or {}).get("results") or []
        if (probe.get("taskPassed") and 0 < len(reports) < len(group)
                and reports[-1].endswith("\nsessionYield=time-budget")):
            end = offset + len(reports)
            group = numbered_jobs[offset:end]
        for i, (number, replay, task) in enumerate(group):
            result = api._finish_replay(replay, probe, probe_dir, i)
            elapsed = None
            if result["completed"]:
                marks = dict(line.split("=", 1) for line in reports[i].splitlines() if "=" in line)
                elapsed = float(marks["sessionCaseSeconds"])
            yield number, result, {"process": group_dir.name, "caseSeconds": elapsed, "warm": i > 0}
        offset = end


def _single_probe(api, task, low_latency):
    probe_dir = task["output"] / "probe"
    probe = api.RUNNER.run(task["stage"], probe_dir, task["output"] / "replay-task.lua", task["timeout"],
                           False, True, max_unity_log=task["logLimit"], resource_failure_tokens=api.RESOURCE_FAILURES,
                           low_latency=low_latency)
    return probe, probe_dir


def _validated_entries(api, requests, experimental):
    # Validate before creating output. Keep compact identities instead of every
    # decoded Journal, and limit the number of suspended native jobs in memory.
    entries = []
    for i, raw in enumerate(requests, 1):
        request = api.parse_request(raw, experimental=experimental)
        # Runes can mutate loaded LevelData, and a predefined AVG host owns story state.
        dedicated = i if request.get("squadSource") or request["journal"].get("runeList") else 0
        entries.append((i, request["stageId"], dedicated))
    return entries


def _chunks(entries):
    for _, group in itertools.groupby(entries, key=lambda entry: entry[2]):
        while chunk := list(itertools.islice(group, MAX_CASES_PER_PROCESS)):
            yield chunk


def run(api, stage, requests, output, *, timeout=None, max_ticks=None, batch_ticks=240,
        db_profile="full", presentation_profile="minimal", experimental=False, low_latency=False):
    """Use the same bindings and proof validator as simulate(), once per supplied request."""
    start = time.monotonic()
    root = Path(output).absolute()
    api._no_reparse(root)
    stage = Path(stage).resolve(strict=True)
    stage_cache = {}
    _, game = api._stage(stage, stage_cache)
    root = root.resolve()
    if any(root == home or home in root.parents or root in home.parents for home in (game, stage)):
        raise ValueError("Replay batch output must be separate from the game and worker")
    if root.exists():
        raise ValueError("Replay batch requires a new output directory")
    requests = tuple(requests)
    if not requests:
        raise ValueError("Replay batch is empty")
    entries = _validated_entries(api, requests, experimental)
    root.mkdir(parents=True)
    cases, processes = [], set()
    for group in _chunks(entries):
        jobs = []
        for index, _, _ in group:
            folder = root / f"{index:04}"
            raw = requests[index - 1]
            job = api._replay_job(stage, raw, folder, timeout, max_ticks, batch_ticks, db_profile,
                                  presentation_profile, experimental=experimental, stage_cache=stage_cache)
            task = next(job)
            (folder / "request.json").write_bytes(raw)
            jobs.append((index, job, task))
        for index, result, shared in _shared(api, root, jobs, timeout, low_latency):
            process = shared["process"] if shared else f"{index:04}"
            processes.add(process)
            path = f"{index:04}/result.json"
            failed_process = None
            if shared and not result["completed"]:
                # An engine exception or resource fault invalidates the shared
                # probe. Keep it, and give this candidate an isolated judgement.
                failed_process = process
                fresh = root / f"{index:04}" / "fresh"
                result = api.simulate(stage, requests[index - 1], fresh, timeout, max_ticks, batch_ticks,
                                      db_profile, presentation_profile, experimental=experimental, low_latency=low_latency)
                (fresh / "request.json").write_bytes(requests[index - 1])
                process = f"{index:04}/fresh"
                path = process + "/result.json"
                processes.add(process)
                shared = None
            cases.append({"stageId": entries[index - 1][1], "status": result["status"],
                          "completed": result["completed"], "requestSha256": hashlib.sha256(requests[index - 1]).hexdigest(),
                          "report": path, "process": process, "retriedAfter": failed_process,
                          "warm": bool(shared and shared["warm"]), "caseSeconds": shared and shared["caseSeconds"]})
    completed = all(row["completed"] for row in cases)
    summary = {"schemaVersion": 1, "status": "completed" if completed else "blocked", "completed": completed,
               "nativeProcesses": len(processes), "elapsedSeconds": round(time.monotonic() - start, 4), "cases": cases}
    (root / "result.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf8")
    return summary
