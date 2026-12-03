"""Solve and verify every stage in the content package's holographic matrix."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
from pathlib import Path
import subprocess
import sys


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def write(path, result):
    pending = path.with_suffix(".pending")
    pending.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    pending.replace(path)


def fingerprint(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def has_scene(catalog, stage):
    scene = catalog.get(stage["stageId"], {})
    return (scene.get("status") == "profiled"
            and scene["levelId"].casefold() == stage["levelId"].casefold())


def result_row(path, stage, identity):
    solution = path / "native" / "solution.json"
    if not solution.is_file():
        return {"status": "error", "evidence": str(path)}
    result = read(solution)
    native = result.get("native", {})
    if (result["stageId"] != stage["stageId"] or result.get("contentHash") != identity["contentHash"]
            or result.get("matrixScore") != identity["score"] or result.get("seed") != identity["seed"]):
        raise ValueError(f"求解结果与批次输入不匹配：{solution}")
    if result["status"] == "verified" and native.get("recalRuneScore") != identity["score"]:
        raise ValueError(f"原生指标得分与目标分数不一致：{solution}")
    return {"status": result["status"], "selection": result["matrixSelection"],
            "runes": result["runeList"], "solution": str(solution),
            **{key: native[key] for key in ("remainingLife", "maxLife", "battleRank",
                                           "completeTime", "killedEnemies", "missedEnemies", "recalRuneScore")
               if key in native}}


def solve(args, stage, worker, attempt, case, identity):
    case.mkdir(parents=True)
    count = stage["combinations"]
    command = [args.solver, "--package", args.package, "--levels", args.levels,
               "--roster", args.roster, "--stage", stage["stageId"], "--matrix-score", str(args.score),
               "--matrix-selection", str(attempt % count), "--seed", str(args.seed),
               "--search-seed", str((args.seed & 0xffffffff) + attempt // count),
               "--goal", "clear", "--verify-with", worker, "--low-latency",
               "--max-evaluations", str(args.drafts), "--native-candidates", str(args.native_candidates),
               "--native-output", case / "native", "--json"]
    with (case / "solver.json").open("wb") as output, (case / "solver.log").open("wb") as log:
        subprocess.run(command, stdout=output, stderr=log)
    result = result_row(case, stage, identity)
    print(f'{stage["code"]}　指标组合 {attempt % count}　{result["status"]}', file=sys.stderr, flush=True)
    return result


def run(args):
    args.output = args.output.resolve()
    if len(set(args.worker)) != len(args.worker):
        raise ValueError("并行求解需要不同的 worker 目录")
    catalog = {worker: read(worker / "scene-catalog.json")["byStage"] for worker in args.worker}
    command = [args.solver, "matrix-list", "--package", args.package, "--score", str(args.score)]
    data = json.loads(subprocess.check_output(command))
    stages = data.pop("stages")
    identity = {**data, "seed": args.seed, "rosterSha256": fingerprint(args.roster)}
    args.output.mkdir(parents=True, exist_ok=True)
    config = args.output / "input.json"
    if config.exists():
        if read(config) != identity:
            raise ValueError("续跑须使用同版本内容包、练度、原生种子与指标分数")
    else:
        write(config, identity)

    def refresh():
        rows = []
        for stage in stages:
            stage_id = stage["stageId"]
            all_runs = sorted((args.output / stage_id).glob("attempt-*"))
            results = [result_row(path, stage, identity) for path in all_runs]
            chosen = next((r for r in results if r["status"] == "verified"), None)
            chosen = chosen or max(
                results, key=lambda r: (r["status"] == "not-found", r.get("killedEnemies", -1),
                                        r.get("completeTime", 0)), default={})
            workers = [w for w, scenes in catalog.items() if has_scene(scenes, stage)]
            status = ("no-combination" if not stage["combinations"] else
                      "missing-native-scene" if not workers else "pending")
            rows.append({**stage, "status": status, **chosen, "attempts": len(results)})
        report = {**identity, "counts": dict(Counter(row["status"] for row in rows)), "stages": rows}
        write(args.output / "report.json", report)
        return rows

    def run_slot(worker, tasks):
        for stage in tasks:
            attempt = stage["attempts"]
            case = args.output / stage["stageId"] / f"attempt-{attempt:04d}"
            solve(args, stage, worker, attempt, case, identity)

    rows = refresh()
    with ThreadPoolExecutor(max_workers=len(args.worker)) as executor:
        while True:
            assigned = {worker: [] for worker in args.worker}
            for row in rows:
                if (row["status"] in {"verified", "no-combination", "missing-native-scene"}
                        or row["attempts"] >= args.attempts):
                    continue
                workers = [w for w, scenes in catalog.items() if has_scene(scenes, row)]
                if workers:
                    assigned[min(workers, key=lambda worker: len(assigned[worker]))].append(row)
            jobs = [executor.submit(run_slot, w, tasks) for w, tasks in assigned.items() if tasks]
            if not jobs:
                break
            for job in as_completed(jobs):
                job.result()
            rows = refresh()

    for row in rows:
        if row["status"] != "verified":
            continue
        export = args.output / row["stageId"] / "exports"
        if not export.exists():
            subprocess.run([args.solver, "export", row["solution"], "--out", export,
                            "--format", "text,battleReplay"], check=True)
    return 0 if all(row["status"] == "verified" for row in rows) else 1


def positive(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError("必须为正整数")
    return value


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("solver", "package", "roster", "levels", "output"):
        parser.add_argument(f"--{flag}", type=Path, required=True)
    parser.add_argument("--worker", type=lambda path: Path(path).resolve(), action="append", required=True)
    parser.add_argument("--score", type=int, default=25)
    parser.add_argument("--seed", type=int, default=17)
    parser.add_argument("--attempts", type=positive, default=4)
    parser.add_argument("--drafts", type=positive, default=12)
    parser.add_argument("--native-candidates", type=positive, default=4)
    sys.exit(run(parser.parse_args()))
