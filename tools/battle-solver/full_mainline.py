"""Search every playable main-story difficulty with a fixed roster and a native judge."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from threading import Lock
import time
import traceback

from corpus_problem import freeze, frozen_squad, load, load_form_tables, solver_roster
from mainline_benchmark import CORPUS, has_waiting_air_route, native_policy_key
from mainline_inventory import load_inventory
from predefined_benchmark import run_predefined
from verify_native import verify

sys.path.insert(0, str(CORPUS.parent))
from corpus import check_proof


BUNDLE_ROOT = Path("worker_Data/StreamingAssets/AB/Windows")


def required_bundles(values, stages):
    by_stage = {}
    for value in values:
        stage, sep, path = value.partition("=")
        parts = path.split("/")
        if (not sep or stage not in stages or not path.endswith(".ab") or len(path) > 240
                or any(not re.fullmatch(r"[A-Za-z0-9_\[\] .@()+-]+", p)
                       or p in (".", "..") or p.endswith((".", " ")) for p in parts)):
            raise ValueError(f"Invalid native bundle constraint: {value!r} (expected STAGE_ID=relative/file.ab)")
        by_stage.setdefault(stage, set()).add(path)
    return {stage: sorted(paths) for stage, paths in sorted(by_stage.items())}


def has_bundles(worker, paths):
    root = worker / BUNDLE_ROOT
    for name in paths:
        bundle = root / name
        try:
            if not bundle.is_file() or not bundle.resolve(strict=True).is_relative_to(worker):
                return False
        except OSError:
            return False
    return True


def save(path, value):
    scratch = path.with_suffix(".pending")
    scratch.write_text(json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    scratch.replace(path)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def free_mib():
    if os.name != "nt":
        return os.sysconf("SC_AVPHYS_PAGES") * os.sysconf("SC_PAGE_SIZE") // (1024 * 1024)
    import ctypes
    import struct
    # MEMORYSTATUSEX has two DWORDs followed by seven 64-bit byte counts.
    memory = ctypes.create_string_buffer(64)
    struct.pack_into("<I", memory, 0, len(memory))
    if not ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(memory)):
        raise ctypes.WinError()
    return struct.unpack_from("<Q", memory, 16)[0] // (1024 * 1024)


def public_problems(args, stages):
    catalog = load(args.catalog)
    ids = sorted({row["stageId"] for row in catalog["stages"]}.intersection(stages))
    path = args.output / "public-problems.json"
    if args.frozen:
        path = args.frozen
    elif not path.is_file():
        command = [sys.executable, "-B", str(CORPUS), "run", "--catalog", str(args.catalog),
                   "--requests", str(args.requests), "--profile", "all", "--export-problems", "--output", str(path)]
        subprocess.run(command + [word for stage in ids for word in ("--stage", stage)], check=True)
    export = load(path)
    problems = export["cases"]
    required = set(ids)
    if args.all_stages and args.frozen:
        mainline = {r["stageId"] for r in load_inventory(args.stage_table, args.zone_table)}
        required &= mainline
    if (export.get("catalog") != catalog["id"] or not required <= problems.keys() <= set(ids)
            or any(s != p["stageId"] or "logs" in p["journal"] for s, p in problems.items())):
        raise ValueError("Frozen input must cover the public main-story problems, match the inventory, and contain no reference actions")
    return problems, digest(path)


def level_file(levels, level_id):
    name = level_id.lower() + ".json"
    return next((p for p in (levels / name.replace("/", "__"), levels / name, levels / (level_id + ".json"))
                 if p.is_file()), None)


def proposal(args, stage, map_path, roster, seed, index, feedback=None):
    command = [str(args.solver), "--stage", stage, "--package", str(args.package), "--levels", str(map_path),
               "--roster", str(roster), "--goal", "clear", "--seed", str(seed), "--draft-index", str(index), "--json"]
    if feedback is not None:
        command += ["--draft-feedback", str(feedback)]
    process = subprocess.run(command, capture_output=True)
    if process.stdout.lstrip().startswith(b"{"):
        plan = json.loads(process.stdout)
        if plan.get("status") == "candidate" and plan["stageId"] == stage:
            return plan
    raise ValueError((process.stderr or process.stdout).decode("utf-8", "replace").strip()[:1200]
                     or f"Solver exited with {process.returncode}")


def result_rank(attempt):
    return (attempt["status"] == "passed", attempt["status"] == "failed",
            attempt.get("remainingLife") or 0, attempt.get("kills") or 0)


def native_grade(result, engine, stage):
    report = result.get("report")
    if not report:
        return "unscored", {}
    path = Path(report)
    if not path.is_file() or not path.with_name("request.json").is_file():
        return "unscored", {}
    proof = load(path)
    request_hash = digest(path.with_name("request.json"))
    if not check_proof(proof, engine, stage, request_hash, require_scene=stage["stageId"] != "main_01-07"):
        return "unscored", {}
    outcome = proof["outcome"]
    if outcome["gameResult"] == 2 and outcome["remainingLifePoint"] == 0:
        return "failed", outcome
    if (result["status"] == "verified" and result.get("strictReplayRequired") is not True
            and path.parent.name != "generation" and outcome["gameResult"] == 1 and outcome["remainingLifePoint"] > 0):
        return "passed", outcome
    return "unscored", outcome


def direct_plan(plan, actions, cards=None, stage_cards=None):
    fields = ("stageId", "levelId", "goal", "seed", "squad", "expectedEnemies", "exactEnemyCount",
              "maxSeconds", "maxActions", "runeList")
    result = {**{k: plan[k] for k in fields if k in plan}, "actions": actions, "nativeTokenCards": cards or []}
    if stage_cards:
        result["nativeStageCards"] = stage_cards
    return result


def formation_key(plan):
    # A success transfers only across identical starting conditions and map. Each
    # difficulty still gets its own ordinary native judgement under its own ID.
    return json.dumps([plan[k] for k in ("levelId", "seed", "squad")] + [plan.get("runeList", [])],
                      sort_keys=True, separators=(",", ":"))


def evaluate(args, row, worker, problems, chars):
    started = time.monotonic()
    stage = row["stageId"]
    directory = args.output / "cases" / stage
    directory.mkdir(parents=True, exist_ok=True)
    # isHardPredefined describes the linked hard variant, not this row's squad.
    if row["isPredefined"]:
        output = directory / f"preset-{time.time_ns()}"
        try:
            fixed = run_predefined(row, args.seed, worker, output, args.engine, low_latency=args.low_latency)
        except (ValueError, OSError, RuntimeError, KeyError) as error:
            return {**row, "input": "predefined", "status": "unscored", "attempts": [], "reason": str(error)}
        trial = {"index": "predefined", "status": fixed["status"], "seconds": fixed["wallSeconds"],
                 "runs": int((output / "result.json").is_file()), "report": fixed.get("evidence"),
                 "remainingLife": fixed.get("remainingLife"), "stars": fixed.get("rank")}
        return {**row, "input": "predefined", "seed": args.seed, "attempts": [trial],
                "status": fixed["status"], "reason": fixed.get("reason"), "proof": fixed.get("evidence"),
                "stars": fixed.get("rank"), "life": fixed.get("remainingLife")}
    seed, roster = args.seed, args.roster
    problem = problems.get(stage)
    members = None
    attempts = []
    signatures = set()
    indices = list(args.draft) if args.draft else [0, 4, 12, 18, 1, 5, 10]
    pending = []
    case = {**row, "input": "frozen" if problem else "player", "attempts": attempts}
    try:
        map_path = level_file(args.levels, row["levelId"])
        if map_path is None:
            raise ValueError("missing-level")
        if problem:
            seed, roster = problem["randomSeed"], directory / "roster.json"
            members = frozen_squad(problem, chars, args.form_skins)
            save(roster, solver_roster(members))
        case["seed"] = seed
        waiting_air = has_waiting_air_route(args.levels, row["levelId"])
        def draft(index, feedback=None):
            plan = proposal(args, stage, map_path, roster, seed, index, feedback)
            return freeze(problem, members, plan) if problem else plan
        while (indices or pending) and len(attempts) < args.candidates:
            if pending:
                index, plan = pending.pop()
            else:
                index = indices.pop(0)
                plan = draft(index)
                if not attempts and not args.draft:
                    if waiting_air and plan.get("civilianCount", 0):
                        pending.append((index, plan))
                        indices.remove(10)
                        index, plan = 10, draft(10)
                    with args.transfer_lock:
                        prior = args.transfers.get(formation_key(plan))
                    if prior or (plan.get("exactEnemyCount") and plan["maxLife"] > plan["expectedEnemies"]):
                        pending.append((index, plan))
                        index, plan = (("sibling", direct_plan(plan, *prior)) if prior else
                                       ("life-budget", direct_plan(plan, [])))
            key = native_policy_key(plan)
            if key in signatures:
                continue
            signatures.add(key)
            path = directory / key
            path.mkdir(exist_ok=True)
            cache = path / "grade.json"
            if cache.exists():
                trial = load(cache)
            else:
                save(path / "candidate.json", plan)
                start = time.monotonic()
                # An interrupted attempt keeps its diagnostics. Write fresh evidence separately.
                evidence = path / f"run-{time.time_ns()}"
                result = verify(plan, worker, evidence, low_latency=args.low_latency)
                save(path / "result.json", result)
                grade, outcome = native_grade(result, args.engine, row)
                trial = {"index": index, "policy": key, "status": grade,
                         "nativeStatus": result["status"], "seconds": round(time.monotonic() - start, 3),
                         "runs": sum(p.is_file() for p in (evidence/"result.json", evidence/"generation/result.json",
                                                           evidence/"strict/result.json")),
                         "remainingLife": outcome.get("remainingLifePoint"), "kills": outcome.get("validKilledEnemiesCnt"),
                         "leaks": outcome.get("missedEnemiesCnt"), "stars": result.get("battleRank"),
                         "reason": result.get("error"), "report": str((path/"result.json").relative_to(args.output))}
                save(cache, trial)
            attempts.append(trial)
            if trial["status"] == "passed":
                result = load(path / "result.json")
                with args.transfer_lock:
                    args.transfers[formation_key(plan)] = (result.get("resolvedActions", plan["actions"]),
                                                           result.get("nativeTokenCards", []),
                                                           result.get("nativeStageCards", []))
                break
            if trial["status"] == "unscored" and not trial.get("runs"):
                break
            if args.draft:
                continue
            if len(attempts) == 1 and args.candidates > 1 and trial["status"] == "failed" and not plan.get("civilianCount") and indices:
                index = indices.pop(0)
                pending.append((index, draft(index, path)))
            elif len(attempts) == 1 and waiting_air and 10 in indices:
                indices.remove(10)
                indices.insert(0, 10)
            elif len(attempts) == 1 and trial["status"] == "failed" and 12 in indices:
                observation = load(path / "result.json")
                deployed = {a["charId"] for a in observation.get("resolvedActions", []) if a["type"] == "deploy"}
                expected = {a["charId"] for a in plan["actions"] if a["type"] == "deploy"}
                if expected and len(deployed) * 2 >= len(expected):
                    feedback = observation.get("feedback") or {}
                    lost_field = len(feedback.get("activeAllies", [])) * 2 <= len(deployed)
                    retry = 18 if lost_field and feedback.get("dp", 0) >= 25 else 12
                    indices.remove(retry)
                    indices.insert(0, retry)
        if not attempts:
            raise ValueError("no-distinct-candidate")
    except (ValueError, KeyError, OSError, TypeError, OverflowError) as exc:
        case["reason"] = str(exc)
    best = max(attempts, key=result_rank, default={})
    case.update(status=best.get("status", "unscored"), best=best.get("report"),
                elapsedSeconds=round(time.monotonic() - started, 3))
    if case["status"] == "unscored" and "reason" not in case:
        case["reason"] = best.get("reason") or best.get("nativeStatus")
    return case


def summary(output, cases):
    rows = sorted(cases.values(), key=lambda r: (r["chapter"], r["stageId"]))
    first = Counter(r["attempts"][0]["status"] if r.get("attempts") else r["status"] for r in rows)
    final = Counter(r["status"] for r in rows)
    def work(attempts):
        return {"candidates": len(attempts), "nativeRuns": sum(a["runs"] for a in attempts),
                "workerSeconds": round(sum(a["seconds"] for a in attempts), 3)}
    all_attempts = [a for r in rows for a in r.get("attempts", [])]
    codes = {r["code"] for r in rows}
    report = {"stageCount": len(rows), "codeCount": len(codes),
              "codesWithAnyClear": len({r["code"] for r in rows if r["status"] == "passed"}),
              "first": {**first, **work([r["attempts"][0] for r in rows if r.get("attempts")])},
              "final": {**final, **work(all_attempts)}, "cases": rows}
    save(output / "report.json", report)
    return dict(final)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for key in ("stage-table", "zone-table", "characters", "levels", "package", "solver", "roster", "output"):
        p.add_argument("--" + key, type=Path, required=True)
    inputs = p.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--requests", type=Path)
    inputs.add_argument("--frozen", type=Path, help="Complete operation-free corpus export for these stages")
    p.add_argument("--catalog", type=Path, default=CORPUS.with_name("v079-stage-catalog.json"))
    p.add_argument("--worker", action="append", type=Path, required=True)
    p.add_argument("--require-bundle", action="append", default=[], metavar="STAGE_ID=RELATIVE_FILE.AB",
                   help="Schedule a stage only on slots with a known dependency from a retained native log; repeat for multiple files")
    p.add_argument("--low-latency", action="store_true", help="Request high-performance scheduling for each native worker")
    p.add_argument("--min-free-mib", type=int, default=0,
                   help="Defer new workers below this amount of available memory when sharing the host")
    p.add_argument("--stage", action="append", help="Re-evaluate particular full stage IDs; default is the entire selected inventory")
    p.add_argument("--all-stages", action="store_true", help="Include all battle stage IDs in the matching table, not just main story")
    p.add_argument("--draft", type=int, action="append", help="Evaluate the specified draft indices in order")
    p.add_argument("--form-tables", type=Path, help="Directory with official skin and character patch tables")
    p.add_argument("--seed", type=int, default=17)
    p.add_argument("--candidates", type=int, choices=range(1, 8), default=2)
    p.add_argument("--resume", action="store_true")
    args = p.parse_args()
    workers = [w.resolve() for w in args.worker]
    if len(workers) != len(set(workers)):
        p.error("Use independent native worker directories")
    if args.draft and any(i < 0 for i in args.draft):
        p.error("Draft indices must be nonnegative")
    if args.min_free_mib < 0:
        p.error("The memory threshold cannot be negative")
    args.output.mkdir(parents=True, exist_ok=True)
    cases = {r["stageId"]: r for r in load_inventory(args.stage_table, args.zone_table, all_stages=args.all_stages)}
    problems, frozen_hash = public_problems(args, cases)
    if args.stage:
        selected = set(args.stage)
        if not selected <= cases.keys():
            p.error("Unknown or non-playable stage in selection")
        cases = {s: r for s, r in cases.items() if s in selected}
    try:
        requirements = required_bundles(args.require_bundle, cases)
    except ValueError as error:
        p.error(str(error))
    chars = load(args.characters)
    args.form_skins = load_form_tables(args.characters, args.form_tables)
    args.transfer_lock, args.transfers = Lock(), {}
    args.engine = load(args.catalog)["engine"]
    manifest = {k: digest(getattr(args, k)) for k in ("stage_table", "zone_table", "characters", "solver", "roster", "catalog")}
    if args.form_skins:
        directory = args.form_tables or args.characters.parent
        manifest["formTables"] = {name: digest(directory / name) for name in ("skin_table.json", "char_patch_table.json")}
    sources = [Path(__file__), Path(__file__).with_name("auto_skills.lua"),
               Path(__file__).with_name("verify_native.py"), Path(__file__).with_name("corpus_problem.py"),
               Path(__file__).with_name("mainline_benchmark.py"), Path(__file__).with_name("mainline_inventory.py"),
               CORPUS.parents[1] / "il2cpp-bridge" / "lua" / "worker" / "replay.lua"]
    maps = sorted({r["levelId"] for r in cases.values()})
    level_hashes = {m: digest(f) if (f := level_file(args.levels, m)) else None for m in maps}
    manifest.update(frozen=frozen_hash, seed=args.seed, draftIndices=args.draft, package=digest(args.package/"manifest.json"),
                    levels=level_hashes, verifier={p.name: digest(p) for p in sources},
                    engine=args.engine, goal="clear")
    if args.all_stages:
        manifest["scope"] = "all-stages"
    if requirements:
        manifest["requiredBundles"] = requirements
    path = args.output / "experiment.json"
    if path.exists():
        existing = load(path)
        previous_budget = existing.pop("candidateBudget")
        if not args.resume or existing != manifest or args.candidates < previous_budget:
            p.error("An existing run requires --resume with the same frozen inputs, solver and engine")
    save(path, {**manifest, "candidateBudget": args.candidates})
    scenes = {}
    for w in workers:
        scenes[w] = {stage: r["levelId"].lower() for stage, r in load(w/"scene-catalog.json")["byStage"].items()
                     if r["status"] == "profiled"}
        scenes[w].setdefault("main_01-07", "obt/main/level_main_01-07")
    eligible = {w: {stage for stage, paths in requirements.items() if has_bundles(w, paths)} for w in workers}
    queue = []
    for stage, row in cases.items():
        row["input"] = "frozen" if stage in problems else "player"
        stored = args.output / "cases" / stage / "case.json"
        if args.resume and stored.exists():
            prior = load(stored)
            if prior["status"] == "passed" or len(prior.get("attempts", [])) >= args.candidates:
                cases[stage] = prior
                continue
        reason = None
        if level_file(args.levels, row["levelId"]) is None:
            reason = "missing-level"
        elif not any(m.get(stage) == row["levelId"].lower() for m in scenes.values()):
            reason = "missing-native-scene"
        elif stage in requirements and not any(
                scenes[w].get(stage) == row["levelId"].lower() and stage in eligible[w] for w in workers):
            reason = "missing-native-dependency"
            row["requiredBundles"] = requirements[stage]
        row["status"] = "unscored" if reason else "pending"
        if reason:
            row["reason"] = reason
        else:
            queue.append(stage)
    print(summary(args.output, cases), flush=True)
    lock = Lock()
    started = time.monotonic()
    completed = 0
    last_start = 0.0
    def run(worker):
        nonlocal completed, last_start
        while True:
            with lock:
                next_index = next((i for i, stage in enumerate(queue)
                                   if scenes[worker].get(stage) == cases[stage]["levelId"].lower()
                                   and (stage not in requirements or stage in eligible[worker])), None)
                if next_index is None:
                    return
                # Stagger new processes so the OS can account for the preceding
                # worker's startup before another slot claims a case.
                defer = args.min_free_mib and (time.monotonic() - last_start < 2 or free_mib() < args.min_free_mib)
                if not defer:
                    stage = queue.pop(next_index)
                    last_start = time.monotonic()
            if defer:
                time.sleep(2)
                continue
            try:
                case = evaluate(args, cases[stage].copy(), worker, problems, chars)
            except Exception as error:
                traceback.print_exc()
                case = {**cases[stage], "status": "unscored", "attempts": [],
                        "reason": f"harness-error: {type(error).__name__}: {error}"}
            save(args.output/"cases"/stage/"case.json", case)
            with lock:
                cases[stage] = case
                completed += 1
                if completed % 20 == 0:
                    print(len(queue), summary(args.output, cases), flush=True)
    with ThreadPoolExecutor(max_workers=len(workers)) as pool:
        list(pool.map(run, workers))
    print(summary(args.output, cases), flush=True)
    timing_path = args.output / "timing.json"
    timing = load(timing_path) if timing_path.exists() else []
    timing.append({"stagesProcessed": completed, "workers": len(workers),
                   "wallSeconds": round(time.monotonic() - started, 3)})
    save(timing_path, timing)


if __name__ == "__main__":
    main()
