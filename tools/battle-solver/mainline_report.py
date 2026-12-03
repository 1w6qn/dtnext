"""Combine scored main-story runs and targeted repairs into a single stage-by-stage report."""
import argparse
from collections import Counter, defaultdict
from pathlib import Path

from corpus_problem import frozen_squad, load, load_form_tables
from full_mainline import check_proof, digest, native_grade, save
from predefined_benchmark import predefined_request, score_predefined
from verify_native import compile_request


ORDER = {"pending": -1, "unscored": 0, "failed": 1, "passed": 2}
LABELS = {"pending": "未尝试", "unscored": "未判分", "failed": "战败", "passed": "通关"}


def counts(rows):
    return dict(Counter(r["status"] for r in rows))


def first_result(row):
    return row["attempts"][0]["status"] if row.get("attempts") else row["status"]


def rank(row):
    return ORDER[row["status"]], row.get("stars") or 0, row.get("life") or 0, row.get("kills") or 0


def matches_prior_problem(candidate, data, problems, characters, forms):
    problem = problems.get(candidate["stageId"])
    if problem is None:
        return False
    try:
        members = frozen_squad(problem, characters, forms)
    except ValueError:
        return False
    return compile_request({**candidate, "levelId": problem["levelId"], "seed": problem["randomSeed"],
                            "squad": members, "runeList": problem["journal"]["runeList"]}) == data


def verified_trial(summary, result, proof, engine, row, prior):
    if not proof.is_relative_to(summary.parent.resolve()) or proof.name != "result.json":
        raise ValueError(f"Evidence outside solver candidate: {proof}")
    grade, outcome = native_grade(result, engine, row)
    if grade == "unscored":
        return None
    request = proof.with_name("request.json")
    candidate = load(summary.with_name("candidate.json"))
    if "resolvedActions" in result and proof.parent.name != "generation":
        candidate.update(actions=result["resolvedActions"], nativeTokenCards=result.get("nativeTokenCards", []),
                         nativeStageCards=result.get("nativeStageCards", []))
    data = request.read_bytes()
    if compile_request(candidate) != data:
        raise ValueError(f"Native request differs from the solver's own actions: {request}")
    if prior is not None and not matches_prior_problem(candidate, data, *prior):
        return None
    native = load(proof)
    raw = proof.with_name("native-result.json")
    if digest(raw) != native["provenance"]["nativeOutputSha256"]:
        raise ValueError(f"Native output digest mismatch: {proof}")
    return {"status": grade, "proof": str(proof), "request": str(request),
            "actions": str(summary.resolve()) if summary.is_file() else str(summary.with_name("candidate.json").resolve()),
            "life": outcome["remainingLifePoint"], "stars": native["battleRank"],
            "kills": outcome["validKilledEnemiesCnt"], "reason": None}


def read_run(root, manifest, checkpoints=False, prior=None):
    root = root.resolve()
    current = load(root / "experiment.json")
    shared = ("stage_table", "zone_table", "roster", "characters", "seed", "catalog", "frozen", "engine", "goal")
    for k in shared if prior is not None else (*shared, "package"):
        if current[k] != manifest[k]:
            raise ValueError(f"{root}: different {k}")
    report = load(root / "report.json")
    if not checkpoints and any(row["status"] == "pending" for row in report["cases"]):
        raise ValueError(f"Run still has pending cases: {root}")
    for row in report["cases"]:
        folder = root / "cases" / row["stageId"]
        case = folder / "case.json"
        if checkpoints and case.is_file():
            row = load(case)
        if prior is None and current["levels"].get(row["levelId"]) != manifest["levels"].get(row["levelId"]):
            raise ValueError(f"LevelData differs for {row['stageId']}")
        attempted = folder.is_dir() or bool(row.get("attempts"))
        best = {"status": "unscored" if attempted else "pending", "reason": row.get("reason"), "best": None}
        if row.get("input") == "predefined" and row.get("proof"):
            directory = Path(row["proof"]).parent
            raw = predefined_request(row, current["seed"])
            if (directory / "request.json").read_bytes() != raw:
                raise ValueError(f"Predefined request differs for {row['stageId']}")
            replay = score_predefined(row, raw, directory, current["engine"])
            if replay["status"] != row["status"]:
                raise ValueError(f"Predefined grade differs for {row['stageId']}")
            best = {**row, "request": str(directory / "request.json")}
        else:
            trials = {a["report"]: a for a in row.get("attempts", []) if a.get("report")}
            if row.get("best"):
                trials.setdefault(row["best"], {})
            if checkpoints:
                for summary in folder.glob("*/result.json"):
                    key = str(summary.relative_to(root))
                    if key not in trials:
                        cache = summary.with_name("grade.json")
                        trials[key] = load(cache) if cache.is_file() else {}
            for relative, trial in trials.items():
                summary = (root / relative).resolve()
                if not summary.is_relative_to(folder) or summary.name != "result.json":
                    raise ValueError(f"Result outside solver case: {summary}")
                result = load(summary)
                verified = None
                if result.get("report"):
                    verified = verified_trial(summary, result, Path(result["report"]).resolve(), current["engine"], row, prior)
                    if verified and rank(verified) > rank(best):
                        best = {**verified, "best": relative}
                if trial:
                    grade = verified["status"] if verified else "unscored"
                    if trial["status"] != grade:
                        trial.update(archivedStatus=trial["status"], status=grade)
                if not best.get("reason") and best["status"] == "unscored":
                    best["reason"] = result.get("error") or trial.get("reason") or "No matching native judgement"
            if checkpoints and not case.is_file():
                # The process can finish a generation loss before the enclosing candidate summary is saved.
                for proof in folder.glob("*/run-*/generation/result.json"):
                    summary = proof.parents[2] / "result.json"
                    if summary.is_file() or not proof.with_name("request.json").is_file():
                        continue
                    result = {"status": "unscored", "report": str(proof)}
                    verified = verified_trial(summary, result, proof, current["engine"], row, prior)
                    if verified and rank(verified) > rank(best):
                        best = verified
            if attempted and best["status"] == "unscored" and not best.get("reason"):
                best["reason"] = "No completed native judgement before interruption"
            row = {**row, "attempts": [a for a in trials.values() if a]}
        yield {**row, **best, "sourceRun": str(root)}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--run", type=Path, required=True, help="Completed full-inventory run")
    p.add_argument("--supplement", type=Path, action="append", default=[])
    p.add_argument("--prior-run", type=Path, action="append", default=[],
                   help="Recover solver results from earlier proposal packages on matching frozen public inputs")
    p.add_argument("--fixed-report", type=Path)
    p.add_argument("--authored-judge", type=Path, action="append", default=[],
                   help="Official grades of earlier solver-authored submissions on the same frozen problems")
    p.add_argument("--authored-submission", type=Path, action="append", default=[],
                   help="Authored action file paired with each --authored-judge, in order")
    p.add_argument("--frozen", type=Path, help="Same public problem export, required to retain an earlier grade")
    p.add_argument("--characters", type=Path, help="Character table used by the experiment to confirm prior-run squads")
    p.add_argument("--checkpoints", action="store_true",
                   help="Recover durable stage and candidate checkpoints from interrupted runs")
    p.add_argument("--allow-partial", action="store_true", help="Include unattempted stages in the resume list")
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    manifest = load(args.run / "experiment.json")
    checkpoints = args.checkpoints or args.allow_partial
    rows = {r["stageId"]: r for r in read_run(args.run, manifest, checkpoints)}
    original = counts(rows.values())
    first = {stage: first_result(row) for stage, row in rows.items()}
    recorded = {}
    def record_work(root, row):
        for n, a in enumerate(row.get("attempts", [])):
            recorded[(root.resolve(), row["stageId"], a.get("policy", n))] = a
    for row in rows.values():
        record_work(args.run, row)
    if not rows or len(rows) != load(args.run / "report.json")["stageCount"]:
        raise ValueError("Invalid full-run denominator")
    def merge_run(root, prior=None):
        clears = []
        for row in read_run(root, manifest, checkpoints, prior):
            stage = row["stageId"]
            if rows[stage]["levelId"] != row["levelId"]:
                raise ValueError(f"Stage identity differs for {stage}")
            record_work(root, row)
            if first[stage] == "pending":
                first[stage] = first_result(row)
            if row["status"] == "passed":
                clears.append(stage)
            if rank(row) > rank(rows[stage]):
                rows[stage] = row
        return clears

    for root in args.supplement:
        merge_run(root)
    if args.prior_run or args.authored_judge:
        if not args.frozen or digest(args.frozen) != manifest["frozen"]:
            p.error("Retaining an earlier grade requires the same operation-free problem export")
        public = load(args.frozen)["cases"]
    if args.authored_submission and len(args.authored_submission) != len(args.authored_judge):
        p.error("Provide one --authored-submission for each --authored-judge")
    if args.authored_judge:
        for number, path in enumerate(args.authored_judge):
            path = path.resolve()
            run = load(path)
            if run["mode"] != "native":
                raise ValueError(f"Expected the native grader: {path}")
            if args.authored_submission:
                submission = args.authored_submission[number]
            else:
                prefix = path.parent.name.removesuffix("-official")
                filename = "submission.json" if prefix == "official" else f"{prefix}-submission.json"
                submission = path.parent.parent / filename
            plans = load(submission)["plans"]
            for grade in run["cases"]:
                stage = grade["stageId"]
                if grade["status"] not in ("failed", "passed"):
                    continue
                problem = public[stage]
                evidence = (path.parent / grade["evidence"]).resolve()
                if evidence != path.parent / stage / "native/result.json":
                    raise ValueError(f"Grade outside the submitted case: {stage}")
                request_file = evidence.parent.parent / "request.json"
                request = load(request_file)
                if (request["journal"]["logs"] != plans[stage]
                        or any(request[k] != problem[k] for k in ("stageId", "levelId", "randomSeed", "players"))
                        or any(request["journal"][k] != problem["journal"][k] for k in ("squad", "randomSeed", "runeList"))):
                    raise ValueError(f"Earlier submission used a different public problem for {stage}")
                proof = load(evidence)
                if (digest(request_file) != grade["requestSha256"]
                        or not check_proof(proof, manifest["engine"], rows[stage], grade["requestSha256"],
                                           require_scene=stage != "main_01-07")
                        or digest(evidence.with_name("native-result.json")) != proof["provenance"]["nativeOutputSha256"]):
                    raise ValueError(f"Earlier submission has no matching native proof for {stage}")
                outcome = proof["outcome"]
                status = grade["status"]
                if not ((status == "passed" and outcome["gameResult"] == 1 and outcome["remainingLifePoint"] > 0)
                        or (status == "failed" and outcome["gameResult"] == 2 and outcome["remainingLifePoint"] == 0)):
                    raise ValueError(f"Earlier submission has a different native result for {stage}")
                verified = dict(status=status, proof=str(evidence), actions=str(submission.resolve()),
                                request=str(request_file), life=outcome["remainingLifePoint"], stars=proof["battleRank"],
                                kills=outcome["validKilledEnemiesCnt"], reason=None, sourceRun=str(path.parent),
                                retainedFrom=str(path))
                if rank(verified) > rank(rows[stage]):
                    rows[stage] = {**rows[stage], "best": None, **verified}
    if args.fixed_report:
        report = load(args.fixed_report)
        if report["completedCases"] != report["stageCount"] or report["seed"] != manifest["seed"]:
            raise ValueError("Incomplete or incompatible predefined run")
        stages = {stage for stage, row in rows.items() if row["isPredefined"]}
        if stages != {r["stageId"] for r in report["cases"]}:
            raise ValueError("Predefined report does not cover exactly the official fixed squads")
        for fixed in report["cases"]:
            stage = fixed["stageId"]
            row = rows[stage]
            raw = predefined_request(row, report["seed"])
            history = [*fixed.get("priorAttempts", []), fixed]
            for attempt in history:
                evidence = attempt.get("evidence")
                if evidence:
                    e = Path(evidence)
                    request = e.with_name("request.json")
                    if request.read_bytes() != raw:
                        raise ValueError(f"Predefined request differs for {stage}")
                    checked = score_predefined(row, raw, e.parent, manifest["engine"])
                    if checked["status"] != attempt["status"]:
                        raise ValueError(f"Predefined evidence differs for {stage}")
                    if checked["status"] != "unscored" and digest(e.with_name("native-result.json")) != checked["nativeOutputSha256"]:
                        raise ValueError(f"Predefined native output digest mismatch: {stage}")
                elif attempt["status"] != "unscored":
                    raise ValueError(f"Missing predefined evidence for {stage}")
                verified = dict(status=attempt["status"], input="predefined", proof=evidence,
                                request=str(request) if evidence else None, actions=None, best=None,
                                life=attempt.get("remainingLife"), stars=attempt.get("rank"), kills=attempt.get("kills"),
                                reason=attempt.get("reason"), sourceRun=str(args.fixed_report.resolve().parent))
                if rank(verified) >= rank(rows[stage]):
                    rows[stage] = {**row, **verified}
            first[stage] = history[0]["status"]
    before_prior = {s for s, row in rows.items() if row["status"] == "passed"}
    prior_clears = set()
    if args.prior_run:
        if not args.characters or digest(args.characters) != manifest["characters"]:
            p.error("Earlier solver runs require the character table from the experiment")
        prior = public, load(args.characters), load_form_tables(args.characters)
        for root in args.prior_run:
            prior_clears.update(merge_run(root, prior))
    pending = [s for s, r in rows.items() if r["status"] == "pending"]
    if pending and not args.allow_partial:
        raise ValueError(f"No completed measurement for {len(pending)} stages, including {pending[0]}")
    chapters = defaultdict(list)
    for row in rows.values():
        chapters[row["chapter"]].append(row)
    total = counts(rows.values())
    scope = {k: sorted({r["code"] for r in rows.values() if r["status"] == k}) for k in ORDER}
    work = {"recordedCandidates": len(recorded), "nativeRuns": sum(a["runs"] for a in recorded.values()),
            "summedWorkerSeconds": round(sum(a["seconds"] for a in recorded.values()), 3)}
    result = {"stageCount": len(rows), "codeCount": len({r["code"] for r in rows.values()}),
              "codesWithAnyClear": len(scope["passed"]), "beforeSupplements": original, "final": total,
              "firstCandidate": dict(Counter(first.values())), "freeSquadSearchWork": work,
              "priorVerifiedClears": sorted(prior_clears), "clearsOnlyInPriorRuns": sorted(prior_clears - before_prior),
              "engine": manifest["engine"], "fallbackSeed": manifest["seed"],
              "chapters": {str(k): counts(v) for k, v in sorted(chapters.items())}, "cases": list(rows.values())}
    args.output.mkdir(parents=True, exist_ok=True)
    save(args.output / "report.json", result)
    groups = {key: [stage for stage, row in rows.items() if row["status"] == key] for key in ORDER}
    save(args.output / "resume.json", {
        "notAttempted": groups["pending"], "unscored": groups["unscored"], "failed": groups["failed"],
        "needsFirstGrade": [s for s, r in rows.items() if r["status"] in ("pending", "unscored")],
        "notYetCleared": [s for s, r in rows.items() if r["status"] != "passed"],
    })
    lines = ["# 主线关卡测评", "",
             f"共 {len(rows)} 个难度档，{result['codeCount']} 个显示关号。通关 {total.get('passed', 0)} 档，战败 {total.get('failed', 0)} 档，已尝试未判分 {total.get('unscored', 0)} 档，未尝试 {len(pending)} 档。",
             "", f"使用 {manifest['engine']['resourceVersion']} 原生引擎，以自然通关为目标。既有题面固定编队与种子，其余自由编队使用同一玩家存档和种子 {manifest['seed']}。固定编队评估关卡自带阵容的零操作方案。",
             "", f"每题首个候选通关 {result['firstCandidate'].get('passed', 0)} 档。追加搜索与补测后的成绩列在下表。",
             "", "| 章节 | 难度档 | 通关 | 战败 | 未判分 | 未尝试 |", "| --- | ---: | ---: | ---: | ---: | ---: |"]
    for chapter, group in sorted(chapters.items()):
        c = counts(group)
        lines.append(f"| {chapter} | {len(group)} | {c.get('passed',0)} | {c.get('failed',0)} | {c.get('unscored',0)} | {c.get('pending',0)} |")
    lines += ["", "## 逐关成绩", "", "| 关号 | stageId | 阵容来源 | 成绩 | 剩余生命 | 星级 |",
              "| --- | --- | --- | --- | ---: | ---: |"]
    inputs = {"frozen": "冻结题面", "player": "玩家存档", "predefined": "关卡预置"}
    for row in rows.values():
        lines.append(f"| {row['code']} | `{row['stageId']}` | {inputs[row['input']]} | {LABELS[row['status']]} "
                     f"| {row.get('life') if row.get('life') is not None else '—'} "
                     f"| {row.get('stars') or '—'} |")
    (args.output / "results.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(result["final"])


if __name__ == "__main__":
    main()
