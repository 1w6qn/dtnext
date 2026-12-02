"""Judge an empty action list with the operator roster built by the official level."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
from queue import Empty, Queue
import sys
from threading import Lock
import time

from corpus_problem import load
from mainline_inventory import load_inventory
from verify_native import replay_input, run_native

EVAL = Path(__file__).resolve().parents[1] / "battle-eval"
sys.path.insert(0, str(EVAL))
from corpus import check_proof


def predefined_request(stage, seed):
    if not stage["isPredefined"] or stage["isHardPredefined"] or stage["isSkillSelectablePredefined"]:
        raise ValueError("Expected a stage with an unconditional fixed squad")
    identity = {k: stage[k] for k in ("stageId", "levelId")}
    request = {"schemaVersion": 1, "operation": "simulateReplay", "squadSource": "level.predefines",
               **identity, "randomSeed": seed, "players": [],
               "journal": {"metadata": {**identity, "standardPlayTime": 300}, "randomSeed": seed,
                           "squad": [], "logs": [], "runeList": []}}
    return json.dumps(request, separators=(",", ":")).encode()


def score_predefined(stage, raw, output, engine):
    result = load(output / "result.json")
    digest = hashlib.sha256(raw).hexdigest()
    fixed = result.get("diagnostics", {}).get("predefinedSquad", {})
    row = {"stageId": stage["stageId"], "levelId": stage["levelId"], "code": stage["code"],
           "requestSha256": digest, "evidence": str((output / "result.json").resolve())}
    if (check_proof(result, engine, stage, digest) and result["provenance"].get("nativeOutputSha256")
            and fixed.get("stageId") == stage["stageId"]
            and fixed.get("levelId") == stage["levelId"] and fixed.get("playerSlots") == 0
            and all(isinstance(fixed.get(key), list) and all(isinstance(id_, str) and id_ for id_ in fixed[key])
                    for key in ("operatorCards", "preplacedOperators"))):
        outcome = result["outcome"]
        hp = outcome["remainingLifePoint"]
        if outcome["gameResult"] == 1 and hp > 0:
            status = "passed"
        elif outcome["gameResult"] == 2 and hp == 0:
            status = "failed"
        else:
            status = "unscored"
        return {**row, "status": status, "rank": result["battleRank"], "remainingLife": hp,
                "gameResult": outcome["gameResult"], "completeProgress": result["completeProgress"],
                "maxLife": result["maxLifePoint"], "kills": outcome["killedEnemiesCnt"],
                "leaks": outcome["missedEnemiesCnt"], "seconds": result["completeTime"],
                "finishOutcome": result["finishOutcome"], "predefinedSquad": fixed,
                "nativeOutputSha256": result["provenance"]["nativeOutputSha256"],
                "sceneProvenance": result["sceneProvenance"]}
    reason = result.get("error") or "Missing native preset, scene or request provenance"
    probe = output / "probe" / "result.json"
    if probe.is_file():
        report = load(probe)
        exceptions = report.get("managedExceptions") or []
        row["probe"] = {"taskPassed": report.get("taskPassed"), "exitCode": report.get("exitCode"),
                        "terminationReason": report.get("terminationReason"),
                        "managedExceptionTypes": sorted({entry["type"] for entry in exceptions})}
        details = (report.get("nativeReport") or {}).get("details") or {}
        if details.get("error"):
            reason = "\n".join(details["error"].splitlines()[:4])
            if exceptions:
                managed = exceptions[0]["details"].splitlines()[0]
                if managed not in reason:
                    reason += "\n" + managed
        elif exceptions:
            reason = "\n".join(exceptions[0]["details"].splitlines()[:4])
        elif report.get("terminationReason"):
            reason = report["terminationReason"]
    return {**row, "status": "unscored", "reason": reason}


def run_predefined(stage, seed, worker, output, engine, *, low_latency=False):
    """Run one immutable zero-action request; preserve the exact input and native evidence."""
    tick = time.monotonic()
    worker, output = Path(worker).resolve(strict=True), Path(output)
    raw = predefined_request(stage, seed)
    prepared = replay_input.parse_request(raw, experimental=True)
    manifest = load(worker / "stage-manifest.json")
    run_native(worker, output, raw, manifest, prepared, None, low_latency=low_latency)
    (output / "request.json").write_bytes(raw)
    row = score_predefined(stage, raw, output, engine)
    row["wallSeconds"] = round(time.monotonic() - tick, 3)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage-table", required=True, type=Path)
    parser.add_argument("--zone-table", required=True, type=Path)
    parser.add_argument("--worker", action="append", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--seed", type=int, default=17)
    parser.add_argument("--retry-unscored", action="store_true", help="Retry unresolved stages after worker resource repairs")
    parser.add_argument("--retry-stage", action="append", default=[], help="Restrict a repair retry to this stage ID")
    args = parser.parse_args()
    workers = [w.resolve(strict=True) for w in args.worker]
    if len(workers) != len(set(workers)):
        parser.error("Each worker slot must be independent")
    if args.retry_stage and not args.retry_unscored:
        parser.error("--retry-stage requires --retry-unscored")
    started = time.monotonic()
    stages = [r for r in load_inventory(args.stage_table, args.zone_table) if r["isPredefined"]]
    root = args.output.resolve()
    cases = root / "cases"
    results, previous_wall = {}, 0
    if args.retry_unscored:
        previous = load(root / "report.json")
        results = {row["stageId"]:row for row in previous["cases"]}
        if previous["seed"] != args.seed or set(results) != {s["stageId"] for s in stages}:
            parser.error("Retry requires the complete prior report with the same inputs")
        previous_wall = previous["wallSeconds"]
        cases = root / "retries" / str(time.time_ns())
    cases.mkdir(parents=True, exist_ok=False)
    queue = Queue()
    selected = set(args.retry_stage)
    if selected - {s["stageId"] for s in stages}:
        parser.error("--retry-stage must select a fixed main-story stage")
    for stage in stages:
        if ((not selected or stage["stageId"] in selected)
                and results.get(stage["stageId"], {}).get("status", "unscored") == "unscored"):
            queue.put(stage)
    engine = load(EVAL / "v079-stage-catalog.json")["engine"]
    lock = Lock()

    def run_slot(worker):
        while True:
            try:
                stage = queue.get_nowait()
            except Empty:
                return
            stage_id = stage["stageId"]
            tick = time.monotonic()
            output = cases / stage_id
            try:
                row = run_predefined(stage, args.seed, worker, output, engine)
            except (ValueError, OSError, RuntimeError, KeyError) as error:
                row = {"stageId": stage_id, "code": stage["code"], "levelId": stage["levelId"],
                       "status": "unscored", "reason": str(error), "wallSeconds": round(time.monotonic() - tick, 3)}
            with lock:
                if stage_id in results:
                    prior = results[stage_id]
                    row["priorAttempts"] = [*prior.get("priorAttempts", []),
                                            {k: v for k, v in prior.items() if k != "priorAttempts"}]
                results[stage_id] = row
                rows = [results[s["stageId"]] for s in stages if s["stageId"] in results]
                report = {"seed": args.seed, "stageCount": len(stages), "completedCases": len(rows),
                          "wallSeconds": round(previous_wall + time.monotonic() - started, 3),
                          "counts": dict(Counter(r["status"] for r in rows)), "cases": rows}
                partial = root / "report.pending"
                partial.write_text(json.dumps(report, ensure_ascii=False, indent=2)+"\n", encoding="utf8")
                partial.replace(root / "report.json")
                print(f"{len(rows)}/{len(stages)} {stage_id} {row['status']}", flush=True)

    with ThreadPoolExecutor(max_workers=len(workers)) as pool:
        list(pool.map(run_slot, workers))


if __name__ == "__main__":
    main()
