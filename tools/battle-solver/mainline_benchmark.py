"""Compare a lightweight baseline, native search and feedback-driven refinement on frozen main-story problems."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
from queue import Empty, Queue
import re
import shutil
import subprocess
import sys
import tempfile
import time

from corpus_problem import authored_logs, freeze, frozen_squad, load, load_form_tables, solver_roster
from verify_native import compile_request, low_integrity_temp, verify


CORPUS = Path(__file__).resolve().parents[1] / "battle-eval" / "corpus.py"


def save(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False, allow_nan=False) + "\n", encoding="utf-8")


def selected_cases(catalog):
    selected = {}
    for row in sorted(catalog["stages"], key=lambda r: r["stageId"]):
        chapter = re.match(r"^main_(\d+)-", row["stageId"])
        if chapter and int(chapter[1]) % 2 == 0 and row["runeCount"] == 0 and row["archiveStatus"] == "completed-matching-outcome":
            selected.setdefault(int(chapter[1]), row["stageId"])
    return list(selected.values())


def corpus_command(args, stages):
    command = [sys.executable, str(CORPUS), "run", "--catalog", str(args.catalog), "--requests", str(args.requests)]
    for stage in stages:
        command.extend(("--stage", stage))
    return command


def relocate_evidence(destination):
    # The scorer's summary already uses relative paths. These two runner pointers
    # identify files collected from Windows LocalLow, where the worker can write.
    for report in destination.glob("*/native/result.json"):
        native = load(report)
        probe = report.parent / "probe" / "result.json"
        if "probeReport" in native and probe.is_file():
            native["probeReport"] = str(probe.resolve())
            save(report, native)
            data = load(probe)
            if "script" in data:
                data["script"] = str((report.parent / "replay-task.lua").resolve())
                save(probe, data)


def judge(args, stages, submission, destination):
    command = corpus_command(args, stages) + ["--submission", str(submission), "--timeout-seconds", str(args.timeout)]
    for worker in args.worker:
        command.extend(("--worker", str(worker)))
    low = low_integrity_temp(args.worker[0] / "worker.exe")
    if low:
        low.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="dtnext-mainline-", dir=low) as scratch:
        path = Path(scratch) / "official" if low else destination
        run = subprocess.run(command + ["--output", str(path)], capture_output=True)
        if not (path / "report.json").is_file():
            raise RuntimeError((run.stderr or run.stdout).decode("utf-8", "replace"))
        if low:
            shutil.copytree(path, destination)
            relocate_evidence(destination)
    return load(destination / "report.json")


def draft(args, stage, seed, roster, index=None, binary=None):
    binary = binary or (args.baseline_solver if index is None else args.solver)
    command = [str(binary), "--stage", stage, "--levels", str(args.levels), "--package", str(args.package),
               "--roster", str(roster), "--seed", str(seed), "--goal", "clear", "--json"]
    command += ["--max-evaluations", str(args.baseline_budget)] if index is None else ["--draft-index", str(index)]
    started = time.monotonic()
    run = subprocess.run(command, capture_output=True)
    duration = time.monotonic() - started
    if run.returncode not in (0, 2) or not run.stdout.lstrip().startswith(b"{"):
        return None, {"status": "unsupported", "error": (run.stderr or run.stdout).decode("utf-8", "replace").strip(),
                      "elapsedSeconds": duration, "evaluations": 0}
    plan = json.loads(run.stdout)
    return plan, {"status": plan["status"], "elapsedSeconds": duration, "evaluations": plan.get("evaluations", 0)}


def logs(plan):
    return json.loads(compile_request(plan))["journal"]["logs"]


def progress(result):
    fb = result.get("feedback") or result
    return (result.get("status") == "verified" or fb.get("gameResult") == 1 and (fb.get("remainingLife") or 0) > 0,
            fb.get("validKilledEnemies") or 0, fb.get("killedEnemies") or 0, fb.get("completeTime") or 0)


def summarize_work(report, root):
    search = [root / stage / "baseline-search.json" for stage in report["selection"]]
    baseline = [load(path) for path in search]
    improved = [load(root / stage / "improved-search.json") for stage in report["selection"]]
    report["baseline"]["solverEvaluations"] = sum(r.get("evaluations", 0) for r in baseline)
    report["baseline"]["searchProcessSeconds"] = round(sum(r["elapsedSeconds"] for r in baseline), 3)
    report["improved"]["drafts"] = sum(r["drafts"] for r in improved)
    report["improved"]["nativeCandidates"] = sum(r["searchRuns"] for r in improved)
    report["improved"]["searchProcessSeconds"] = round(sum(r["seconds"] for r in improved), 3)
    for label in ("baseline", "improved"):
        official = root / (label + "-official")
        report[label]["formalNativeRuns"] = sum(p.is_file() for p in official.glob("*/native/result.json"))
    report["improved"]["searchNativeRuns"] = sum(
        sum((attempt / name).is_file() for name in ("result.json", "generation/result.json", "strict/result.json"))
        for stage in report["selection"] for attempt in (root / stage).glob("*improved-attempt-*") if attempt.is_dir()
    )
    first = min(path.stat().st_mtime - row["elapsedSeconds"] for path, row in zip(search, baseline))
    report["fromFirstSearchToFinalGradeSeconds"] = round((root / "improved-official/report.json").stat().st_mtime - first, 3)
    return report


def improve(args, stage, problem, members, worker, baseline, baseline_logs):
    directory = args.output / stage
    started = time.monotonic()
    attempts = []
    if baseline["status"] == "passed":
        return baseline_logs, {"strategy": "retained authored baseline win", "drafts": 0, "searchRuns": 0,
                               "seconds": time.monotonic() - started, "attempts": []}
    best = None
    seen = set()
    for i in range(args.candidates):
        candidate, detail = draft(args, stage, problem["randomSeed"], directory / "roster.json", i)
        info = {"index": i, **detail}
        attempts.append(info)
        if not candidate:
            break
        # Reserve native summon-card decisions for the adaptive pass, even when
        # both passes use a build which already supports them.
        candidate.pop("tokenTiles", None)
        plan = freeze(problem, members, candidate)
        key = json.dumps([plan["actions"], plan.get("autoSkills"), plan.get("reserves"),
                          plan.get("skillNotBefore"), plan.get("emergencySkills")], sort_keys=True)
        if key in seen:
            info["duplicate"] = True
            continue
        seen.add(key)
        cache = directory / f"improved-result-{i}.json"
        stored = directory / f"improved-{i}.json"
        if args.resume and stored.is_file() and cache.is_file():
            previous = freeze(problem, members, load(stored))
            if any(previous.get(k) != plan.get(k) for k in ("actions", "autoSkills", "reserves", "skillNotBefore", "emergencySkills")):
                cache = directory / f"new-improved-result-{i}.json"
                stored = directory / f"new-improved-{i}.json"
        save(stored, candidate)
        if args.resume and cache.is_file():
            result = load(cache)
        else:
            before = time.monotonic()
            try:
                result = verify(plan, worker, directory / cache.stem.replace("result", "attempt"))
            except (KeyError, ValueError, OSError, RuntimeError) as error:
                result = {"status": "error", "error": str(error)}
            result["attemptWallSeconds"] = time.monotonic() - before
            save(cache, result)
        info["nativeStatus"] = result["status"]
        info["nativeSeconds"] = result["attemptWallSeconds"]
        score = progress(result)
        info["nativeProgress"] = list(score)
        if result.get("error"):
            info["error"] = result["error"]
        authored = result.get("resolvedActions", plan["actions"])
        try:
            operations = logs({**plan, "actions": authored})
        except (ValueError, KeyError) as error:
            info["error"] = str(error)
            continue
        if best is None or score > best[0]:
            best = score, operations
        if score[0]:
            break
    return (best[1] if best is not None else baseline_logs), {
        "strategy": "native drafts with frozen squad", "drafts": len(attempts),
        "searchRuns": sum("nativeStatus" in item for item in attempts),
        "seconds": sum(item["elapsedSeconds"] + item.get("nativeSeconds", 0.0) for item in attempts),
        "attempts": attempts}


def incumbent(directory, ops, problem, members, prior, phase):
    judge_row = prior["judge"]
    score = (judge_row["status"] == "passed", judge_row.get("remainingLife", 0),
             judge_row.get("kills", 0), judge_row.get("kills", 0), judge_row.get("battleSeconds", 0))
    if ops is None or score[0]:
        return score, None, None
    if phase == "adaptive":
        # The first native pass may have produced several failed drafts. Find
        # the one whose own actions were actually submitted to the public judge.
        paths = sorted(directory.glob("*improved-result-*.json"))
    else:
        selected = prior["search"].get("selectedResult")
        paths = [directory / selected] if selected else []
    for path in paths:
        plan = freeze(problem, members, load(path.with_name(path.name.replace("-result-", "-"))))
        result = load(path)
        try:
            same = authored_logs(plan, result) == ops
        except (ValueError, KeyError):
            same = False
        if same:
            valid = (result.get("feedback") or result).get("validKilledEnemies", score[2])
            return (*score[:2], valid, *score[3:]), plan, result
    return score, None, None


def has_waiting_air_route(levels, level_id):
    path = levels / (level_id.lower().replace("/", "__") + ".json")
    if not path.is_file():
        return False
    return any(isinstance(r, dict) and r.get("motionMode") == "FLY" and any(
        isinstance(c, dict) and c.get("type") == "WAIT_FOR_SECONDS" and (c.get("time") or 0) > 0
        for c in r.get("checkpoints") or []) for r in load(path).get("routes") or [])


def feedback_strategy(args, phase, prior, members, characters, plan, result):
    row = prior["judge"]
    if row["status"] == "passed":
        return "retain verified win", [], {}
    if phase == "air":
        waiting = has_waiting_air_route(args.levels, row["levelId"])
        return "cover waiting air routes", [10, 11] if waiting else [], {"waitingAirRoute": waiting}
    if len(members) == 1 and characters[members[0]["charId"]].get("subProfessionId") == "summoner":
        return "deploy native-owned summon cards", [0], {"squadSize": 1, "subProfessionId": "summoner"}
    planned = {a["charId"] for a in (plan or {}).get("actions", []) if a["type"] == "deploy"}
    landed = {a["charId"] for a in (result or {}).get("resolvedActions", []) if a["type"] == "deploy"}
    feedback = {"leaks": row.get("leaks"), "battleSeconds": row.get("battleSeconds"),
                "plannedOperators": len(planned), "deployedBeforeLoss": len(landed)}
    if row.get("leaks") and planned and len(landed) * 2 < len(planned):
        return "affordable ground opening before early leaks", [4, 5], feedback
    return "extend formation search after a completed opening", list(range(4, 10)), feedback


def native_policy_key(plan):
    controls = ("goal", "expectedEnemies", "exactEnemyCount", "maxActions", "maxSeconds", "autoSkills", "emergencySkills",
                "skillNotBefore", "stanceSkills", "phaseGuards", "protectedTypes", "redeploy", "reserves", "deployOnReady",
                "tokenTiles", "nativeTokenCards")
    policy = {k: plan.get(k) for k in controls}
    policy["request"] = json.loads(compile_request(plan))
    return hashlib.sha256(json.dumps(policy, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def prepare_adaptive(args, stage, problem, members, index, phase):
    directory = args.output / stage
    source = directory / f"adaptive-{index}.json"
    cache = directory / f"adaptive-result-{index}.json"
    binary = args.air_solver if phase == "air" else args.adaptive_solver
    detail = {"index": index, "seed": problem["randomSeed"], "source": source.name}
    if args.resume and source.is_file() and cache.is_file():
        plan = freeze(problem, members, load(source))
    else:
        candidate, info = draft(args, stage, problem["randomSeed"], directory / "roster.json", index, binary)
        if candidate is None:
            return {**detail, **info}, None
        plan = freeze(problem, members, candidate)
        detail["draftSeconds"] = info["elapsedSeconds"]
        save(source, candidate)
    detail["policySha256"] = native_policy_key(plan)
    return detail, plan


def schedule_adaptive(args, stage, problem, members, indices, phase, tasks, trials):
    if not indices:
        return
    directory = args.output / stage
    seen = {}
    earlier = sorted(directory.glob("*improved-result-*.json"))
    if phase == "air":
        earlier += [p for p in sorted(directory.glob("adaptive-result-*.json")) if int(p.stem.rsplit("-", 1)[1]) < min(indices)]
    for previous in earlier:
        if load(previous).get("status") in ("verified", "not-cleared"):
            source = previous.with_name(previous.name.replace("-result-", "-"))
            seen.setdefault(native_policy_key(freeze(problem, members, load(source))), source.name)
    prepared = [prepare_adaptive(args, stage, problem, members, i, phase) for i in indices]
    # Claim policies before submitting work to any slot. Completed historical
    # duplicates keep their own timing and evidence when resuming an experiment.
    def has_result(entry):
        return args.resume and (directory / f"adaptive-result-{entry['index']}.json").is_file()
    for entry, plan in prepared:
        if plan and has_result(entry):
            seen.setdefault(entry["policySha256"], entry["source"])
    for entry, plan in prepared:
        if plan is None:
            trials.append((stage, entry, None, None))
            continue
        previous = seen.setdefault(entry["policySha256"], entry["source"])
        duplicate = previous != entry["source"]
        if duplicate:
            entry["samePolicyAs"] = previous
        if duplicate and not has_result(entry):
            entry.update(nativeRuns=0, nativeStatus="skipped-duplicate")
            trials.append((stage, entry, None, None))
        else:
            tasks.put((stage, entry, plan))


def adaptive_attempt(args, stage, entry, plan, worker):
    index = entry["index"]
    directory = args.output / stage
    cache = directory / f"adaptive-result-{index}.json"
    evidence = directory / f"adaptive-attempt-{index}"
    if args.resume and cache.is_file():
        result = load(cache)
    else:
        before = time.monotonic()
        try:
            result = verify(plan, worker, evidence)
        except (KeyError, ValueError, OSError, RuntimeError) as error:
            result = {"status": "error", "error": str(error)}
        result["attemptWallSeconds"] = time.monotonic() - before
        result["draftWallSeconds"] = entry["draftSeconds"]
        save(cache, result)
    actual_runs = [p for p in (evidence, evidence/"generation", evidence/"strict") if (p/"result.json").is_file()]
    if actual_runs:
        recorded = load(actual_runs[0]/"request.json")
        if recorded != json.loads(compile_request(plan)):
            raise ValueError(f"{stage} draft {index} differs from the frozen input of its native evaluation")
    probes = [load(p/"probe/result.json") for p in actual_runs if (p/"probe/result.json").is_file()]
    detail = {**entry, "result": cache.name, "evidence": evidence.name, "nativeRuns": len(actual_runs), "nativeStatus": result["status"],
              "draftSeconds": result.get("draftWallSeconds"), "processSeconds": result.get("attemptWallSeconds"),
              "workerSeconds": round(sum(p["elapsedSeconds"] for p in probes), 3)}
    if result.get("error"):
        detail["error"] = result["error"]
    fb = result.get("feedback") or result
    score = (result["status"] == "verified", fb.get("remainingLife") or 0, fb.get("validKilledEnemies") or 0,
             fb.get("killedEnemies") or 0, fb.get("completeTime") or 0)
    detail["nativeProgress"] = list(score)
    try:
        ops = authored_logs(plan, result) if actual_runs else None
    except (ValueError, KeyError) as error:
        detail["error"] = str(error)
        ops = None
    return detail, ops, score


def refine(args, report, problems, members, characters, phase):
    root = args.output
    previous = "improved" if phase == "adaptive" else "adaptive"
    stages = report["selection"]
    submitted = load(root / f"{previous}-submission.json")["plans"].copy()
    tasks = Queue()
    searches, best, original = {}, {}, submitted.copy()
    trials = []
    for stage in stages:
        prior = report["cases"][stage][previous]
        score, plan, feedback = incumbent(root / stage, submitted.get(stage), problems[stage], members[stage], prior, phase)
        name, indices, signals = feedback_strategy(args, phase, prior, members[stage], characters, plan, feedback)
        searches[stage] = {"strategy": name, "signals": signals, "attempts": [], "seed": problems[stage]["randomSeed"],
                           "selectedResult": prior["search"].get("selectedResult")}
        best[stage] = score
        schedule_adaptive(args, stage, problems[stage], members[stage], indices, phase, tasks, trials)

    def run_slot(worker):
        results = []
        while True:
            try:
                stage, entry, plan = tasks.get_nowait()
            except Empty:
                return results
            results.append((stage, *adaptive_attempt(args, stage, entry, plan, worker)))

    with ThreadPoolExecutor(max_workers=len(args.worker)) as threads:
        trials.extend(entry for batch in threads.map(run_slot, args.worker) for entry in batch)
    for stage, entry, ops, score in sorted(trials, key=lambda t: (t[0], t[1]["index"])):
        searches[stage]["attempts"].append(entry)
        if ops is not None and score > best[stage]:
            best[stage] = score
            submitted[stage] = ops
            searches[stage]["selectedResult"] = entry["result"]

    path = root / f"{phase}-submission.json"
    value = {"schemaVersion": 1, "plans": submitted}
    formal = root / f"{phase}-official"
    regrade = stages if phase == "adaptive" else [stage for stage in stages if submitted.get(stage) != original.get(stage)]
    if args.resume and (formal/"report.json").is_file():
        if not path.is_file() or load(path) != value:
            raise ValueError(f"{phase} submission changed. Choose a new output directory to preserve its existing judge evidence")
        official = load(formal/"report.json")
    else:
        save(path, value)
        official = judge(args, regrade, path, formal) if regrade else {"cases": [], "batchElapsedSeconds": 0}
    graded = {r["stageId"]: r for r in official["cases"]}
    if set(graded) != set(regrade):
        raise ValueError(f"{phase} official report covers a different set of problems")
    for stage in stages:
        row = graded.get(stage) or report["cases"][stage][previous]["judge"]
        report["cases"][stage][phase] = {"judge": {k: v for k, v in row.items() if k != "provenance"},
                                       "formalSource": phase if stage in graded else report["cases"][stage][previous].get("formalSource", previous),
                                       "search": searches[stage]}
        save(root / stage / f"{phase}-search.json", searches[stage])
    counts = Counter(report["cases"][s][phase]["judge"]["status"] for s in stages)
    entries = [x for s in searches.values() for x in s["attempts"]]
    measured = [x["processSeconds"] for x in entries if x.get("processSeconds") is not None]
    report[phase] = {"passed": counts["passed"], "failed": counts["failed"],
                     "unscored": len(stages) - counts["passed"] - counts["failed"], "submitted": len(submitted),
                     "sameSampleTuning": True, "extraDrafts": len(entries),
                     "extraNativeCandidates": sum(x.get("nativeRuns", 0) > 0 for x in entries),
                     "distinctEvaluatedPolicies": len({x["policySha256"] for x in entries if x.get("nativeRuns", 0)}),
                     "skippedDuplicateDrafts": sum(x.get("nativeStatus") == "skipped-duplicate" for x in entries),
                     "extraSearchNativeRuns": sum(x.get("nativeRuns", 0) for x in entries),
                     "extraSearchWorkerSeconds": round(sum(x.get("workerSeconds", 0) for x in entries), 3),
                     "recordedVerifierWallSeconds": round(sum(measured), 3), "verifiersWithWallTiming": len(measured),
                     "recordedDraftWallSeconds": round(sum((x.get("draftSeconds") or 0) for x in entries), 3),
                     "formalNativeRuns": sum(p.is_file() for p in formal.glob("*/native/result.json")),
                     "judgeWallSeconds": official["batchElapsedSeconds"], "formallyRegraded": regrade}
    report["cases"] = {s: {**report["cases"][s], "randomSeed": problems[s]["randomSeed"]} for s in stages}
    save(root / "comparison.json", report)
    print(phase, json.dumps(report[phase], ensure_ascii=False), flush=True)


def benchmark(args):
    started = time.monotonic()
    args.output.mkdir(parents=True, exist_ok=args.resume)
    stages = selected_cases(load(args.catalog))
    export = args.output / "problems-eight.json"
    if not (args.resume and export.is_file()):
        subprocess.run(corpus_command(args, stages) + ["--export-problems", "--output", str(export)], check=True)
    problems = load(export)["cases"]
    if set(problems) != set(stages):
        raise ValueError("Exported sample differs from the catalog selection")
    chars = load(args.characters)
    form_skins = load_form_tables(args.characters, args.form_tables)
    members = {stage: frozen_squad(problem, chars, form_skins) for stage, problem in problems.items()}
    comparison = args.output / "comparison.json"
    if args.resume and comparison.is_file():
        report = load(comparison)
        if stages != report["selection"]:
            raise ValueError("Existing report has a different fixed sample")
        return finish(args, report, problems, members, chars)
    baseline_plans, searches = {}, {}
    for stage in stages:
        problem = problems[stage]
        directory = args.output / stage
        directory.mkdir(exist_ok=True)
        roster = directory / "roster.json"
        save(roster, solver_roster(members[stage]))
        result_path = directory / "baseline-search.json"
        draft_path = directory / "baseline-draft.json"
        if args.resume and result_path.is_file():
            result = load(result_path)
            plan = load(draft_path) if draft_path.is_file() else None
        else:
            plan, result = draft(args, stage, problem["randomSeed"], roster)
            save(result_path, result)
            if plan: save(draft_path, plan)
        searches[stage] = {"baseline": result}
        if plan:
            baseline_plans[stage] = logs(freeze(problem, members[stage], plan))
    baseline_submission = args.output / "baseline-submission.json"
    save(baseline_submission, {"schemaVersion": 1, "plans": baseline_plans})
    base_path = args.output / "baseline-official"
    baseline = load(base_path / "report.json") if args.resume and (base_path/"report.json").is_file() else judge(args, stages, baseline_submission, base_path)
    base_by_stage = {row["stageId"]: row for row in baseline["cases"]}
    improved_plans = {}
    tasks = Queue()
    for stage in stages:
        tasks.put(stage)
    def run_slot(worker):
        rows = []
        while True:
            try:
                stage = tasks.get_nowait()
            except Empty:
                break
            ops, search = improve(args, stage, problems[stage], members[stage], worker, base_by_stage[stage], baseline_plans.get(stage))
            save(args.output / stage / "improved-search.json", search)
            print(stage, search["strategy"], search["searchRuns"], flush=True)
            rows.append((stage, ops, search))
        return rows
    with ThreadPoolExecutor(max_workers=len(args.worker)) as threads:
        for rows in threads.map(run_slot, args.worker):
            for stage, ops, search in rows:
                searches[stage]["improved"] = search
                if ops is not None:
                    improved_plans[stage] = ops
    improved_submission = args.output / "improved-submission.json"
    save(improved_submission, {"schemaVersion": 1, "plans": improved_plans})
    improved = judge(args, stages, improved_submission, args.output / "improved-official")
    report = {"selection": stages, "denominator": len(stages), "cases": {}, "wallSeconds": time.monotonic() - started}
    for label, result in (("baseline", baseline), ("improved", improved)):
        counts = Counter(row["status"] for row in result["cases"])
        report[label] = {"passed": counts["passed"], "failed": counts["failed"],
                         "unscored": len(stages) - counts["passed"] - counts["failed"],
                         "judgeWallSeconds": result["batchElapsedSeconds"], "submitted": len(baseline_plans if label == "baseline" else improved_plans)}
        for row in result["cases"]:
            report["cases"].setdefault(row["stageId"], {})[label] = {
                "judge": {k:v for k,v in row.items() if k != "provenance"}, "search": searches[row["stageId"]][label]}
    save(args.output / "comparison.json", summarize_work(report, args.output))
    print(json.dumps({k:report[k] for k in ("denominator","baseline","improved","wallSeconds")}, ensure_ascii=False))
    finish(args, report, problems, members, chars)


def finish(args, report, problems, members, characters):
    if args.through in ("adaptive", "air"):
        refine(args, report, problems, members, characters, "adaptive")
    if args.through == "air":
        refine(args, report, problems, members, characters, "air")
    root = args.output
    phases = [p for p in ("baseline", "improved", "adaptive", "air") if p in report]
    first = min((root/s/"baseline-search.json").stat().st_mtime - report["cases"][s]["baseline"]["search"]["elapsedSeconds"]
                for s in report["selection"])
    official_ends = [(root/f"{p}-official/report.json").stat().st_mtime for p in phases if (root/f"{p}-official/report.json").is_file()]
    search_ends = [path.stat().st_mtime for s in report["selection"] for path in (root/s).glob("adaptive-result-*.json")]
    report["timing"] = {"firstSearchToLatestOfficialGradeSeconds": round(max(official_ends) - first, 3),
                        "firstSearchToLastSearchOrGradeSeconds": round(max(official_ends + search_ends) - first, 3),
                        "includesSolverDevelopmentAndScheduling": True}
    diagnostics = root / "development-diagnostics.json"
    if diagnostics.is_file():
        report["developmentDiagnostics"] = load(diagnostics)
    save(root / "comparison.json", report)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--form-tables", type=Path, help="Directory with official skin and character patch tables")
    for name in ("requests", "solver", "package", "levels", "characters", "output"):
        p.add_argument("--"+name, type=Path, required=True)
    p.add_argument("--catalog", type=Path, default=CORPUS.with_name("v079-stage-catalog.json"))
    p.add_argument("--baseline-solver", type=Path)
    p.add_argument("--adaptive-solver", type=Path, help="Build providing affordable opening and native summon drafts")
    p.add_argument("--air-solver", type=Path, help="Build providing waiting-air-route drafts")
    p.add_argument("--through", choices=("improved", "adaptive", "air"), default="air")
    p.add_argument("--worker", type=Path, action="append", required=True)
    p.add_argument("--baseline-budget", type=int, default=32)
    p.add_argument("--candidates", type=int, default=4)
    p.add_argument("--timeout", type=int, default=120)
    p.add_argument("--resume", action="store_true", help="Reuse evidence from this same frozen experiment")
    args = p.parse_args()
    args.baseline_solver = args.baseline_solver or args.solver
    args.adaptive_solver = args.adaptive_solver or args.solver
    args.air_solver = args.air_solver or args.adaptive_solver
    args.worker = [w.resolve() for w in args.worker]
    args.output = args.output.resolve()
    if len(set(args.worker)) != len(args.worker) or args.candidates < 1:
        p.error("Use distinct native worker slots and a positive candidate budget")
    benchmark(args)


if __name__ == "__main__":
    main()
