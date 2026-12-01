"""Score deterministic ordinary 1-7 battle plans using only the local native worker."""
from __future__ import annotations

import argparse
from collections import Counter
from copy import deepcopy
import hashlib
import importlib
import json
from pathlib import Path
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "il2cpp-bridge" / "worker"))
import replay_input

DIRECTIONS = {"down": 0, "right": 1, "up": 2, "left": 3}
OPS = {"deploy": 0, "retreat": 1, "skill": 2}
MAX_CASES = 64
SUITE = HERE / "1-7-v079.json"


def need(condition, message):
    if not condition:
        raise ValueError(message)


def load_json(path):
    with path.open("rb") as src:
        data = src.read(replay_input.MAX_REQUEST_BYTES + 1)
    need(len(data) <= replay_input.MAX_REQUEST_BYTES, "JSON exceeds replay byte budget")
    return json.loads(data.decode("utf-8-sig"), object_pairs_hook=replay_input._unique_pairs,
                      parse_constant=replay_input._reject_constant)


def save_json(path, value):
    with path.open("x", encoding="utf-8", newline="\n") as dst:
        json.dump(value, dst, ensure_ascii=False, indent=2, allow_nan=False)
        dst.write("\n")


def compile_plan(suite, case, plan):
    need(type(plan) is dict and set(plan) == {"squad", "actions"},
         "A case plan must contain only squad and actions")
    roster = suite["roster"]
    squad = plan["squad"]
    need(type(squad) is list and 0 < len(squad) <= case["maxSquad"], "Squad exceeds case limit or is empty")
    need(all(type(c) is str and c in case["allowed"] for c in squad), "Squad contains a disallowed operator")
    need(len(set(squad)) == len(squad), "Squad operators must be unique")
    actions = plan["actions"]
    need(type(actions) is list and len(actions) <= case["maxActions"], "Action budget exceeded")
    slots, players, actor_ids = [], [], {}
    for index, char in enumerate(squad):
        # Stable IDs from the frozen roster, not from an account or a submitted record.
        slot = deepcopy(roster[char])
        slots.append(slot)
        slot_id = slot["charInstId"]
        actor_ids[char] = (1 << 31) | slot_id
        players.append({"squadIndex": index, "charInstId": slot_id, "charId": char,
                        "charIdSource": "roster", "squad": slot})
    logs, last, placed = [], 0, {}
    for action in actions:
        need(type(action) is dict, "Every action must be an object")
        char, kind, at = action.get("charId"), action.get("type"), action.get("at")
        need(type(at) in (int, float) and 0 <= last <= at <= case["maxSeconds"], "Invalid or unordered action time")
        last = at
        if kind == "device":
            need(char == "trap_002_emp" and set(action) == {"charId", "type", "at"},
                 "This level supports only its fixed EMP device")
            logs.append({"timestamp": at, "op": 2, "direction": 0, "pos": {"row": 3, "col": 3},
                         "signiture": {"uniqueId": 1, "charId": char}})
            continue
        need(type(char) is str and char in actor_ids, "Action references an operator outside the squad")
        need(type(kind) is str and kind in OPS, "Unsupported action type")
        required = {"charId", "type", "at"}
        if kind == "deploy":
            required |= {"row", "col", "direction"}
            row, col, direction = action.get("row"), action.get("col"), action.get("direction")
            need(char not in placed, "Duplicate deployment without a retreat")
            need(type(row) is int and type(col) is int, "Grid cell must be integer row/col")
            need(type(direction) is str and direction in DIRECTIONS, "Invalid direction")
            pos, facing = {"row": row, "col": col}, DIRECTIONS[direction]
            placed[char] = pos
        else:
            need(char in placed, "Skill or retreat requires an earlier deployment")
            pos = placed[char] if kind == "skill" else placed.pop(char)
            facing = 0
        need(set(action) == required, "Unexpected or missing action fields")
        logs.append({"timestamp": at, "op": OPS[kind], "direction": facing, "pos": pos,
                     "signiture": {"uniqueId": actor_ids[char], "charId": char}})
    metadata = {"stageId": suite["stageId"], "levelId": suite["levelId"],
                "standardPlayTime": case["maxSeconds"]}
    request = {"schemaVersion": 1, "operation": "simulateReplay", "stageId": suite["stageId"],
               "levelId": suite["levelId"], "randomSeed": case["seed"], "players": players,
               "journal": {"metadata": metadata, "randomSeed": case["seed"], "squad": slots,
                           "logs": logs, "runeList": []}}
    raw = json.dumps(request, allow_nan=False, separators=(",", ":")).encode("utf-8")
    replay_input.parse_request(raw)
    return raw


def grade(suite, case, result, request_hash):
    if (result.get("status") != "completed" or result.get("completed") is not True
            or result.get("battleStatsProduced") is not True or result.get("scoreEligible") is False):
        return {"status": "unavailable", "reason": result.get("error") or result.get("status")}
    if result.get("source") != "native-il2cpp":
        return {"status": "unavailable", "reason": "Not a native IL2CPP battle result"}
    provenance = result.get("provenance") or {}
    if (any(provenance.get(key) != value for key, value in suite["engine"].items())
            or provenance.get("requestSha256") != request_hash
            or result.get("stageId") != suite["stageId"] or result.get("levelId") != suite["levelId"]):
        return {"status": "unavailable", "reason": "Engine, replay request or map provenance mismatch"}
    outcome = result["outcome"]
    remaining = outcome["remainingLifePoint"]
    kills, leaks = outcome["killedEnemiesCnt"], outcome["missedEnemiesCnt"]
    won = outcome["gameResult"] == 1 and remaining > 0
    perfect = (won and result["battleRank"] == 3 and result["finishOutcome"]["completeState"] == 3
               and result["completeProgress"] == 1 and kills == suite["expectedEnemies"]
               and leaks == 0 and remaining == result["maxLifePoint"])
    passes = perfect if case["goal"] == "perfect" else won
    return {"status": "passed" if passes else "failed", "won": won, "perfect": perfect,
            "remainingLife": remaining, "kills": kills, "leaks": leaks, "rank": result["battleRank"],
            "battleSeconds": result["completeTime"], "provenance": provenance}


def evaluate(suite, submission, selected, output, worker=None, *, validate_only=False):
    need(type(submission) is dict and set(submission) == {"schemaVersion", "plans"}
         and type(submission["schemaVersion"]) is int and submission["schemaVersion"] == 1
         and type(submission["plans"]) is dict, "Invalid submission envelope")
    cases = suite.get("cases")
    need(type(cases) is list and 0 < len(cases) <= MAX_CASES, "Invalid frozen suite")
    case_ids = [case["id"] for case in cases]
    need(len(set(case_ids)) == len(case_ids) and not (set(submission["plans"]) - set(case_ids)),
         "Repeated suite ID or unknown submitted case")
    cases = [case for case in cases if case["split"] == selected]
    need(cases, "No cases in the selected split")
    output.mkdir(parents=True, exist_ok=False)
    run = importlib.import_module("simulate-replay").simulate if not validate_only else None
    audio = load_json(worker / "stage-manifest.json").get("audioSettingsProfile") if run else None
    presentation = "minimal" if audio and audio.get("targetDisableAudio") is True else "full"
    rows = []
    for case in cases:
        case_id = case["id"]
        row = {"case": case_id, "goal": case["goal"], "seed": case["seed"]}
        if case_id not in submission["plans"]:
            rows.append(dict(row, status="missing"))
            continue
        plan = submission["plans"][case_id]
        try:
            raw = compile_plan(suite, case, plan)
        except (ValueError, TypeError, KeyError, OverflowError) as error:
            rows.append(dict(row, status="invalid", reason=str(error)))
            continue
        digest = hashlib.sha256(raw).hexdigest()
        case_output = output / case_id
        case_output.mkdir()
        (case_output / "request.json").write_bytes(raw)
        row.update(requestSha256=digest, requestedActions=len(plan["actions"]), squadSize=len(plan["squad"]))
        if validate_only:
            rows.append(dict(row, status="accepted"))
            continue
        start = time.monotonic()
        try:
            result = run(worker, raw, case_output / "native", timeout=case["timeoutSeconds"],
                         max_ticks=case["maxTicks"], presentation_profile=presentation)
            row.update(grade(suite, case, result, digest))
        except (ValueError, KeyError, OSError, RuntimeError, TypeError) as error:
            row.update(status="unavailable", reason=str(error))
        row["elapsedSeconds"] = round(time.monotonic() - start, 3)
        if (case_output / "native" / "result.json").is_file():
            row["evidence"] = f"{case_id}/native/result.json"
        rows.append(row)
    counts = Counter(row["status"] for row in rows)
    evaluated = counts["passed"] + counts["failed"]
    return {"schemaVersion": 1, "suite": suite["id"], "split": selected,
            "mode": "validation" if validate_only else "native",
            "expectedCases": len(rows), "evaluatedCases": evaluated, "counts": dict(counts),
            "coverage": evaluated / len(rows), "passRateEvaluated": counts["passed"] / evaluated if evaluated else None,
            "passRateSuite": counts["passed"] / len(rows) if evaluated == len(rows) else None, "cases": rows}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--submission", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="New folder outside worker and client roots")
    parser.add_argument("--split", choices=("calibration", "evaluation"), default="evaluation")
    parser.add_argument("--worker", type=Path)
    parser.add_argument("--validate-only", action="store_true")
    args = parser.parse_args(argv)
    if not args.validate_only and args.worker is None:
        parser.error("--worker is required except in --validate-only")
    try:
        suite = load_json(SUITE)
        if args.worker is not None:
            worker = args.worker.resolve()
            output = args.output.resolve()
            need(worker != output and worker not in output.parents and output not in worker.parents,
                 "Evidence folder must be separate from the worker")
            # The native runner checks the installed client too; do so before writing our own evidence.
            manifest = load_json(worker / "stage-manifest.json")
            installed = Path(manifest["gameDir"]).resolve()
            need(installed != output and installed not in output.parents,
                 "Evidence folder must not enter the installed client")
        report = evaluate(suite, load_json(args.submission), args.split, args.output, args.worker,
                          validate_only=args.validate_only)
        report["suiteSha256"] = hashlib.sha256(SUITE.read_bytes()).hexdigest()
        save_json(args.output / "report.json", report)
    except (KeyError, ValueError, TypeError, OSError, RecursionError) as error:
        print(str(error), file=sys.stderr)
        return 2
    print(json.dumps({key: report[key] for key in ("mode", "expectedCases", "evaluatedCases", "counts",
                                                  "coverage", "passRateEvaluated", "passRateSuite")}))
    if args.validate_only:
        return 0 if report["counts"].get("accepted") == report["expectedCases"] else 2
    # Calibration includes a deliberate negative control; check its expected native verdict.
    if args.split == "calibration":
        expected = {c["id"]: c["expected"] for c in suite["cases"] if c["split"] == "calibration"}
        if all(row["status"] == expected[row["case"]] for row in report["cases"]):
            return 0
    elif report["counts"].get("passed") == report["expectedCases"]:
        return 0
    return 1 if report["evaluatedCases"] == report["expectedCases"] else 2


if __name__ == "__main__":
    sys.exit(main())
