"""在冻结的普通 1-7 正式组中生成方案，并用原生评判器按种子单独计分。"""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import importlib
import json
from pathlib import Path
from queue import Queue
import subprocess
import sys
import tempfile
from threading import Lock
from time import monotonic

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE.parent / "battle-eval"))
import evaluate
from verify_native import low_integrity_temp


def write(path, obj):
    path.write_text(json.dumps(obj, ensure_ascii=False, indent=2, allow_nan=False) + "\n", encoding="utf-8")


def roster_for(suite, case, modern):
    roster = []
    for char in case["allowed"]:
        slot = suite["roster"][char]
        entry = {k: slot[k] for k in ("charInstId", "level", "phase", "potentialRank", "skinId",
                                      "tmplId", "skillIndex", "skillId", "uniequipLevel")}
        entry.update(charId=char, skillLevel=slot["skillLvl"], uniequipId=slot["uniequipId"] or None)
        if modern:
            entry["favorBattlePhase"] = slot["favorBattlePhase"]
        else:
            # All 201 V079 favor_table frames use battlePhase = floor(percent / 2).
            # frozen_plan checks the phase returned by the old solver before submission.
            entry["favorPercent"] = 2 * slot["favorBattlePhase"]
        roster.append(entry)
    return {"roster": roster}


def frozen_plan(suite, case, report):
    squad = []
    for unit in report["squad"]:
        char = unit["charId"]
        expected = suite["roster"][char]
        for name, source in (("skinId", "skinId"), ("tmplId", "tmplId"), ("skillId", "skillId"),
                             ("skillIndex", "skillIndex"), ("skillLevel", "skillLvl"), ("phase", "phase"),
                             ("level", "level"), ("potentialRank", "potentialRank"),
                             ("favorBattlePhase", "favorBattlePhase"), ("uniequipLevel", "uniequipLevel")):
            if unit[name] != expected[source]:
                raise ValueError(f"{char} {name}: {unit[name]!r} != frozen {expected[source]!r}")
        if (unit["uniequipId"] or "") != (expected["uniequipId"] or ""):
            raise ValueError(f"{char} module differs from the frozen roster")
        squad.append(char)
    actions = []
    for action in report["actions"]:
        if action["at"] > case["maxSeconds"] or len(actions) == case["maxActions"]:
            break
        keys = ["type", "charId", "at"]
        if action["type"] == "deploy":
            keys += ["row", "col", "direction"]
        actions.append({key: action[key] for key in keys})
    plan = {"squad": squad, "actions": actions}
    evaluate.compile_plan(suite, case, plan)
    return plan


def generate(args, suite, case, worker, folder, modern):
    folder.mkdir()
    roster = folder / "frozen-roster.json"
    write(roster, roster_for(suite, case, modern))
    cmd = [str(args.solver), "--stage", suite["stageId"], "--levels", str(args.levels), "--roster",
           str(roster), "--goal", case["goal"], "--max-squad", str(case["maxSquad"]),
           "--seed", str(case["seed"]), "--max-evaluations", str(args.drafts), "--json"]
    if args.package:
        cmd += ["--package", str(args.package)]
    if modern:
        cmd += ["--max-actions", str(case["maxActions"]), "--max-seconds", str(case["maxSeconds"])]
    if args.mode == "improved":
        cmd += ["--verify-with", str(worker), "--native-output", str(folder / "search"),
                "--native-candidates", str(args.candidates)]
    write(folder / "command.json", cmd)
    start = monotonic()
    with (folder / "solver.stderr.log").open("wb") as errors, (folder / "solver.json").open("wb") as output:
        proc = subprocess.run(cmd, cwd=ROOT, stdout=output, stderr=errors)
    if proc.returncode not in (0, 1):
        raise RuntimeError((folder / "solver.stderr.log").read_text(encoding="utf-8", errors="replace")[-1500:])
    result = json.loads((folder / "solver.json").read_bytes())
    plan = frozen_plan(suite, case, result)
    write(folder / "plan.json", plan)
    search = folder / "search"
    native_settlements = sum((attempt / phase / "result.json").is_file()
                             for attempt in search.iterdir() if attempt.is_dir()
                             for phase in ("generation", "strict")) if search.exists() else 0
    return plan, {"case": case["id"], "seconds": round(monotonic() - start, 3),
                  "solverStatus": result.get("status"), "evaluations": result.get("evaluations"),
                  "drafts": result.get("drafts"), "nativeResults": native_settlements, "directory": str(folder)}


def score(suite, case, plan, worker, folder, native_folder):
    folder.mkdir()
    raw = evaluate.compile_plan(suite, case, plan)
    digest = sha256(raw).hexdigest()
    (folder / "request.json").write_bytes(raw)
    write(folder / "plan.json", plan)
    runner = importlib.import_module("simulate-replay").simulate
    manifest = evaluate.load_json(worker / "stage-manifest.json")
    audio = manifest.get("audioSettingsProfile") or {}
    profile = "minimal" if audio.get("targetDisableAudio") is True else "full"
    start = monotonic()
    result = runner(worker, raw, native_folder, timeout=case["timeoutSeconds"],
                    max_ticks=case["maxTicks"], presentation_profile=profile)
    verdict = evaluate.grade(suite, case, result, digest)
    native_result = native_folder / "result.json"
    if native_result.is_file():
        # Keep the scored bytes beside the request when the full Unity evidence lives in LocalLow.
        (folder / "native-result.json").write_bytes(native_result.read_bytes())
    verdict.update(requestSha256=digest, requestedActions=len(plan["actions"]), squadSize=len(plan["squad"]),
                   seconds=round(monotonic() - start, 3), nativeResult=str(native_result))
    write(folder / "score.json", verdict)
    return verdict


def run(args):
    suite = evaluate.load_json(evaluate.SUITE)
    cases = [case for case in suite["cases"] if case["split"] == "evaluation"]
    args.output.mkdir(parents=True, exist_ok=False)
    solver_hash = sha256(args.solver.read_bytes()).hexdigest()
    modern = "--max-actions" in subprocess.check_output(
        [str(args.solver), "--help"], cwd=ROOT, encoding="utf-8")
    pool = Queue()
    for worker in args.worker:
        low = low_integrity_temp(worker / "worker.exe")
        evidence = args.output
        if low and low not in args.output.parents:
            low.mkdir(parents=True, exist_ok=True)
            evidence = Path(tempfile.mkdtemp(prefix="dtnext-formal-1-7-", dir=low))
        pool.put((worker, evidence))
    groups = defaultdict(list)
    for case in cases:
        key = (tuple(case["allowed"]), case["maxSquad"], case["maxActions"], case["maxSeconds"],
               case["timeoutSeconds"], case["maxTicks"], case["goal"])
        groups[key].append(case)
    lock = Lock()
    rows, generations, formal_runs = {}, [], []
    began = monotonic()

    def record(case, verdict):
        with lock:
            rows[case["id"]] = verdict
            event = {"case": case["id"], "seed": case["seed"], "goal": case["goal"], **verdict}
            with (args.output / "progress.ndjson").open("a", encoding="utf-8") as log:
                log.write(json.dumps(event, ensure_ascii=False) + "\n")
            print(case["id"], verdict.get("status"), verdict.get("kills"), verdict.get("reason", ""), flush=True)

    def group(batch):
        worker, evidence = pool.get()
        shared = None
        try:
            for case in batch:
                here = args.output / case["id"]
                here.mkdir()
                native = evidence / case["id"]
                native.mkdir(exist_ok=True)
                try:
                    if shared is None:
                        plan, generation = generate(args, suite, case, worker, here / "generation", modern)
                        with lock:
                            generations.append(generation)
                        source = case["id"]
                    else:
                        source, plan = shared
                    verdict = score(suite, case, plan, worker, here / "formal", native / "native")
                    with lock:
                        formal_runs.append({"case": case["id"], "sourceCase": source, **verdict})
                    if shared and args.mode == "improved" and verdict["status"] == "failed":
                        plan, generation = generate(args, suite, case, worker, here / "generation", modern)
                        with lock:
                            generations.append(generation)
                        source = case["id"]
                        verdict = score(suite, case, plan, worker, here / "retry", native / "retry-native")
                        with lock:
                            formal_runs.append({"case": case["id"], "sourceCase": source, **verdict})
                    verdict["sourceCase"] = source
                    if args.mode == "baseline" or verdict["status"] == "passed":
                        shared = source, plan
                except (ValueError, OSError, RuntimeError, KeyError, TypeError, subprocess.SubprocessError) as exc:
                    verdict = {"status": "unavailable", "reason": str(exc)}
                record(case, verdict)
        finally:
            pool.put((worker, evidence))

    with ThreadPoolExecutor(max_workers=len(args.worker)) as threads:
        list(threads.map(group, groups.values()))
    counts = Counter(row["status"] for row in rows.values())
    evaluated = counts["passed"] + counts["failed"]
    report = {"mode": args.mode, "suite": suite["id"], "suiteSha256": sha256(evaluate.SUITE.read_bytes()).hexdigest(),
              "solverSha256": solver_hash, "expectedCases": len(cases),
              "evaluatedCases": evaluated, "counts": dict(counts), "seconds": round(monotonic() - began, 3),
              "coverage": evaluated / len(cases),
              "passRateEvaluated": counts["passed"] / evaluated if evaluated else None,
              "passRateSuite": counts["passed"] / len(cases) if evaluated == len(cases) else None,
              "solverEvaluations": sum(g["evaluations"] or 0 for g in generations),
              "solverDrafts": sum(g["drafts"] or 0 for g in generations),
              "searchNativeResults": sum(g["nativeResults"] for g in generations),
              "formalNativeResults": len(formal_runs),
              "formalRuns": formal_runs, "generations": generations,
              "cases": [{"case": c["id"], "goal": c["goal"], "seed": c["seed"], **rows[c["id"]]} for c in cases]}
    write(args.output / "report.json", report)
    print(json.dumps({k: report[k] for k in ("mode", "counts", "seconds", "passRateSuite")}), flush=True)
    return 0 if counts["passed"] == len(cases) else 1 if evaluated == len(cases) else 2


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("baseline", "improved"), required=True)
    parser.add_argument("--solver", type=Path, default=ROOT / "target/debug/battle-solver.exe")
    parser.add_argument("--levels", type=Path, required=True)
    parser.add_argument("--package", type=Path)
    parser.add_argument("--worker", type=Path, action="append", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--drafts", type=int, default=192)
    parser.add_argument("--candidates", type=int, default=24)
    args = parser.parse_args()
    args.worker = [w.resolve() for w in args.worker]
    if len(args.worker) != len(set(args.worker)):
        parser.error("每个并行槽需要单独的 worker")
    args.levels, args.solver, args.output = args.levels.resolve(), args.solver.resolve(), args.output.resolve()
    for worker in args.worker:
        game = Path(evaluate.load_json(worker / "stage-manifest.json")["gameDir"]).resolve()
        if any(args.output == p or p in args.output.parents or args.output in p.parents for p in (game, worker)):
            parser.error("证据目录必须与 worker 和客户端目录分开")
    if args.package:
        args.package = args.package.resolve()
    return run(args)


if __name__ == "__main__":
    sys.exit(main())
