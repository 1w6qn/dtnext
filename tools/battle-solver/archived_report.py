"""Read-only grading helpers for archived V079 native evidence; not a Lua evaluator."""
import hashlib
import json
from pathlib import Path

from corpus_problem import load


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


def save(path, value):
    scratch = path.with_suffix(".pending")
    scratch.write_text(json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    scratch.replace(path)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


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
