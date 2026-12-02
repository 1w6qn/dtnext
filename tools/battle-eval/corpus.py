"""Generate and use a wide-area V079 battle benchmark without publishing original replays."""
from __future__ import annotations

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from copy import deepcopy
import hashlib
import importlib
import json
from pathlib import Path
import re
import sys
import time

from evaluate import HERE, SUITE, grade, load_json, need, replay_input, save_json

CATALOG = HERE / "v079-stage-catalog.json"
STAGE_ID = re.compile(r"[A-Za-z0-9_#-]{1,128}")
MATCHING = "completed-matching-outcome"
DIFFERENT = "completed-different-outcome"
PROBLEM_ONLY = object()


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


def request_at(root, id):
    need(type(id) is str and STAGE_ID.fullmatch(id), "Invalid stage ID")
    with (root / f"{id}.json").open("rb") as src:
        data = src.read(replay_input.MAX_REQUEST_BYTES + 1)
    return data


def check_proof(proof, engine, candidate, digest, require_scene=True):
    provenance = proof.get("provenance") or {}
    scene = proof.get("sceneProvenance") or {}
    return (proof.get("source") == "native-il2cpp" and proof.get("status") == "completed"
            and proof.get("completed") is True and proof.get("battleStatsProduced") is True
            and proof.get("scoreEligible") is not False
            and proof.get("stageId") == candidate["stageId"] and proof.get("levelId") == candidate["levelId"]
            and all(provenance.get(key) == value for key, value in engine.items())
            and provenance.get("requestSha256") == digest
            and (not require_scene or bool(scene.get("sceneSha256") and scene.get("evidenceSha256"))))


def build_index(source, baseline=None):
    engine = load_json(SUITE)["engine"]
    corpus_path = source / "corpus.json"
    batch = source / "batch-1200-v1"
    summary_path = batch / "results.json"
    entries = load_json(corpus_path)["entries"]
    rows = {r["stageId"]: r for r in load_json(summary_path)}
    catalog = []
    for entry in sorted(entries, key=lambda r: r["stageId"]):
        id = entry["stageId"]
        raw = request_at(source / "requests", id)
        request = replay_input.parse_request(raw, experimental=True)
        need(request["stageId"] == id and request["levelId"] == entry["levelId"], f"Stage identity differs: {id}")
        digest = sha(raw)
        row = rows.get(id)
        if row:
            need(row.get("requestSha256") == digest,
                 f"Prepared request differs from the archived batch: {id}")
        archived = row.get("status") if row else None
        if archived in (MATCHING, DIFFERENT):
            try:
                native = load_json(batch / "cases" / id / "result.json")
                valid = check_proof(native, engine, entry, digest)
            except (OSError, ValueError, KeyError, TypeError):
                valid = False
            if not valid:
                archived = "missing-native-evidence"
        elif not row and baseline is not None and id == "main_01-07":
            native = load_json(baseline)
            if check_proof(native, engine, entry, digest, require_scene=False):
                archived = MATCHING
        level = request["levelId"].split("/")
        catalog.append({"stageId": id, "levelId": request["levelId"], "group": "/".join(level[:-1]).lower(),
                        "requestSha256": digest, "archiveStatus": archived or "not-run",
                        "squadSize": entry["squadCount"], "runeCount": entry["runeCount"]})
    need(len({row["stageId"] for row in catalog}) == len(catalog), "Repeated stage IDs in corpus")
    return {"schemaVersion": 1, "id": "arknights-v079-stage-corpus.1", "engine": engine,
            "inputSha256": {"corpus": sha(corpus_path.read_bytes()), "batch": sha(summary_path.read_bytes())},
            "counts": dict(Counter(row["archiveStatus"] for row in catalog)), "stages": catalog}


def prepare(root, row, operations=PROBLEM_ONLY):
    raw = request_at(root, row["stageId"])
    need(sha(raw) == row["requestSha256"], "Prepared problem input differs from the frozen corpus")
    initial = replay_input.parse_request(raw, experimental=True)
    need(initial["stageId"] == row["stageId"] and initial["levelId"] == row["levelId"], "Stage identity drift")
    source = initial["journal"]
    journal = {"metadata": {"stageId": initial["stageId"], "levelId": initial["levelId"],
                            "standardPlayTime": replay_input.MAX_DURATION_SECONDS},
               "randomSeed": initial["randomSeed"], "squad": deepcopy(source["squad"]),
               "runeList": deepcopy(source.get("runeList") or [])}
    result = {"schemaVersion": 1, "operation": "simulateReplay", "stageId": initial["stageId"],
              "levelId": initial["levelId"], "randomSeed": initial["randomSeed"],
              "players": initial["players"], "journal": journal}
    if operations is PROBLEM_ONLY:  # Export only the problem, not the reference operations or outcome.
        return result
    need(type(operations) is list, "A case submission must be an array of native operations")
    for op in operations:
        need(type(op) is dict and set(op) == {"timestamp", "op", "direction", "pos", "signiture"}
             and type(op["pos"]) is dict and set(op["pos"]) == {"row", "col"}
             and type(op["signiture"]) is dict and set(op["signiture"]) == {"uniqueId", "charId"},
             "Invalid authored operation schema")
    journal["logs"] = operations
    payload = json.dumps(result, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode("utf-8")
    replay_input.parse_request(payload, experimental=True)
    return payload


def execute(args, catalog):
    rows = catalog["stages"]
    if args.profile == "matched":
        rows = [row for row in rows if row["archiveStatus"] == MATCHING]
    if args.stage:
        wanted = set(args.stage)
        rows = [row for row in rows if row["stageId"] in wanted]
        need({row["stageId"] for row in rows} == wanted, "Selected stage not in the requested profile")
    if args.limit is not None:
        need(args.limit > 0, "--limit must be positive")
        rows = rows[:args.limit]
    need(rows, "No stages selected")
    if args.export_problems:
        problem = {"schemaVersion": 1, "catalog": catalog["id"],
                   "cases": {row["stageId"]: prepare(args.requests, row) for row in rows}}
        save_json(args.output, problem)
        return {"mode": "export", "count": len(rows)}

    submission = load_json(args.submission)
    need(type(submission) is dict and set(submission) == {"schemaVersion", "plans"}
         and type(submission["schemaVersion"]) is int and submission["schemaVersion"] == 1
         and type(submission["plans"]) is dict, "Invalid corpus submission")
    need(not set(submission["plans"]) - {row["stageId"] for row in catalog["stages"]},
         "Submission references a stage outside the frozen catalog")
    runner = None
    workers = []
    if not args.validate_only:
        need(1 <= len(args.worker) <= 6, "Provide one to six separate --worker staging directories")
        need(1 <= args.batch_ticks <= 240, "--batch-ticks must be 1..=240")
        target = args.output.resolve()
        # Explicit worker slots are independent. Never run two cases in the same stage concurrently.
        for path in args.worker:
            worker = path.resolve()
            need(all(worker != old and worker not in old.parents and old not in worker.parents
                     for old, _ in workers), "Worker directories must not overlap")
            manifest = load_json(worker / "stage-manifest.json")
            game = Path(manifest["gameDir"]).resolve()
            need(target != worker and worker not in target.parents and target not in worker.parents
                 and target != game and game not in target.parents, "Use a separate evidence directory")
            catalog_by_stage = load_json(worker / "scene-catalog.json")["byStage"]
            workers.append((worker, catalog_by_stage))
        runner = importlib.import_module("simulate-replay").simulate
    need(len({row["stageId"] for row in rows}) == len(rows), "Repeated stage in selected catalog")
    args.output.mkdir(parents=True, exist_ok=False)
    started = time.monotonic()

    def run_case(stage, worker=None):
        id = stage["stageId"]
        record = {"stageId": id, "levelId": stage["levelId"], "archiveStatus": stage["archiveStatus"]}
        if id not in submission["plans"]:
            return dict(record, status="missing")
        try:
            raw = prepare(args.requests, stage, submission["plans"][id])
        except OSError as e:
            return dict(record, status="unavailable", reason=str(e))
        except (ValueError, TypeError, KeyError, OverflowError) as e:
            return dict(record, status="invalid", reason=str(e))
        digest = sha(raw)
        record["requestSha256"] = digest
        if not runner:
            return dict(record, status="accepted")
        if worker is None:
            return dict(record, status="unavailable", reason="No supplied worker has a profile for this scene")
        folder = args.output / id
        folder.mkdir()
        (folder / "request.json").write_bytes(raw)
        start = time.monotonic()
        try:
            native = runner(worker, raw, folder / "native", batch_ticks=args.batch_ticks,
                            presentation_profile="minimal", experimental=True, timeout=args.timeout_seconds)
            if native.get("status") == "completed" and not check_proof(
                    native, catalog["engine"], stage, digest):
                native = {"status": "blocked", "error": "Missing or inconsistent native scene proof"}
            grading_suite = dict(stage, engine=catalog["engine"], expectedEnemies=None)
            record.update(grade(grading_suite, {"goal": "clear"}, native, digest))
            if "replayBudget" in native:
                record["replayBudget"] = native["replayBudget"]
        except (ValueError, KeyError, OSError, RuntimeError, TypeError) as e:
            record.update(status="unavailable", reason=str(e))
        record["elapsedSeconds"] = round(time.monotonic() - start, 3)
        if (folder / "native" / "result.json").is_file():
            record["evidence"] = f"{id}/native/result.json"
        return record

    reports = [None] * len(rows)
    queues = [[] for _ in workers]
    for i, row in enumerate(rows):
        id = row["stageId"]
        eligible = []
        if id in submission["plans"]:
            for n, (_, by_stage) in enumerate(workers):
                scene = by_stage.get(id, {})
                if scene.get("status") == "profiled" and scene.get("levelId") == row["levelId"]:
                    eligible.append(n)
        if eligible:
            queues[min(eligible, key=lambda n: len(queues[n]))].append((i, row))
        else:
            reports[i] = run_case(row)
    def run_slot(job):
        (worker, _), queue = job
        return [(i, run_case(row, worker)) for i, row in queue]
    if workers:
        with ThreadPoolExecutor(max_workers=len(workers)) as pool:
            for completed in pool.map(run_slot, zip(workers, queues)):
                for i, result in completed:
                    reports[i] = result
    counts = Counter(row["status"] for row in reports)
    evaluated = counts["passed"] + counts["failed"]
    report = {"schemaVersion": 1, "catalog": catalog["id"], "profile": args.profile,
              "mode": "validation" if args.validate_only else "native", "selectedCases": len(rows),
              "evaluatedCases": evaluated, "counts": dict(counts), "coverage": evaluated / len(rows),
              "workerSlots": len(workers), "batchElapsedSeconds": round(time.monotonic() - started, 3),
              "passRateSuite": counts["passed"] / len(rows) if evaluated == len(rows) else None,
              "cases": reports}
    save_json(args.output / "report.json", report)
    return {k: v for k, v in report.items() if k != "cases"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    index = sub.add_parser("index")
    index.add_argument("--source", type=Path, required=True)
    index.add_argument("--baseline-proof", type=Path)
    index.add_argument("--output", type=Path, required=True)
    run = sub.add_parser("run")
    run.add_argument("--requests", type=Path, required=True)
    run.add_argument("--output", type=Path, required=True)
    run.add_argument("--catalog", type=Path, default=CATALOG)
    run.add_argument("--worker", type=Path, action="append", default=[],
                     help="A separate staged native worker; repeat for parallel slots")
    run.add_argument("--batch-ticks", type=int, default=120)
    run.add_argument("--timeout-seconds", type=int, metavar="SECONDS",
                     help="Native worker wall-clock limit (2 through 420), independent of the game's tick budget")
    run.add_argument("--profile", choices=("matched", "all"), default="matched")
    run.add_argument("--stage", action="append")
    run.add_argument("--limit", type=int)
    mode = run.add_mutually_exclusive_group(required=True)
    mode.add_argument("--submission", type=Path)
    mode.add_argument("--export-problems", action="store_true")
    run.add_argument("--validate-only", action="store_true")
    args = parser.parse_args()
    if args.action == "run" and args.timeout_seconds is not None and not 2 <= args.timeout_seconds <= 420:
        parser.error("--timeout-seconds must be between 2 and 420")
    try:
        if args.action == "index":
            result = build_index(args.source, args.baseline_proof)
            save_json(args.output, result)
            print(json.dumps({"count": len(result["stages"]), "counts": result["counts"]}))
            return 0
        result = execute(args, load_json(args.catalog))
        print(json.dumps(result, ensure_ascii=False))
        if args.export_problems:
            return 0
        if args.validate_only:
            return 0 if result["counts"].get("accepted") == result["selectedCases"] else 2
        if result["evaluatedCases"] != result["selectedCases"]:
            return 2
        return 0 if result["passRateSuite"] == 1 else 1
    except (OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError) as error:
        print(str(error), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
