"""Replay a prepared Journal on a matching isolated native worker.

Input is prepare-replay.mjs JSON, with the original Journal intact. Native
LevelUtils and CharQuery resolve actual local data; no account/config discovery,
network battle, model simulation or historical-stat fallback is performed.
Each supported release is paired with its tested resources and scene profile.
"""
from __future__ import annotations

import argparse
from copy import deepcopy
import hashlib
import importlib.util
import json
import math
import re
from pathlib import Path
import stat
import struct
import sys

from replay_input import MAX_OPERATIONS, MAX_REQUEST_BYTES, ReplayInputError, build_bindings, parse_request

MAX_RESULT_BYTES = 2 * 1024 * 1024
MAX_SCRIPT_BYTES = 1024 * 1024
MAX_MANIFEST_BYTES = 8 * 1024 * 1024
MAX_CONTEXT_BYTES = 256 * 1024
FIXED_STEP = 0.03333330154418945
DEFAULT_MAX_TICKS = 18_000
EXPERIMENTAL_MAX_TICKS = 108_000
DEFAULT_TIMEOUT = 90
EXPERIMENTAL_MAX_TIMEOUT = 420
NATIVE_RELEASES = {
    "V079": {
        "assembly": "cf7956bf88a61986859ef55c026d231713e2d12cf69ffd9a19779ab491cf76ff",
        "index": "89fa835c6bd08ebb9fa26daff025d4232ae87df58b50488bb0c2d0562d2e4651",
        "profile": "main-01-07",
        "scene": "0b5e583d99e2f080fe69adf5fdfa388749ac1579af00d8732a72e9b996d7c5c7",
    },
    "V080": {
        "assembly": "814b3bc4344cc46df5d1e0b5817acb41510f46d22e611c509688e9829e660c81",
        "index": "050137925e2c636f5020673e5050f36e1c5ac0ba871461718352ddd86462b8b0",
        "profile": "experimental-native-scene-v1",
        "scene": "8b3020f9cff95d696a3c4e8a88b3c07dfcac1cac8148474c53735c8eb260e041",
        "sourceScene": "d5ed75b29c2e61f2e73a2ab2b00c903fd8630dc851a6f88c1ab36420f37d1811",
        "version": "26-11-27-15-08-30-14016618",
        "manifest": "548a7d3273d7afddb4f3079e4b0309c5.idx",
        "manifestSha256": "b8f8c81237ef9d45540d7f9e79dbf452e0a5aa513a06e9cd6b6458cbad9263ec",
        "stageId": "act56side_01",
        "levelId": "Activities/act56side/level_act56side_01",
    },
}
RESOURCE_FAILURES = ("can not load assetbundle:", "failed to read data for the assetbundle",
                     "; failed to load asset:", "[objectpool] failed to create new object:")
PRESENTATION_PROFILES = ("full", "minimal")
# Exact Type.Name values observed in the 61-table native inventory retained at
# tmp/worker-global-user-probe-36-db-required-state/native-report.json. These
# are experimental opt-in omissions, not claims of cross-stage independence.
DB_PROFILES = {
    "full": (),
    "battle-lite": ("HandbookInfoDB", "HandbookTeamDB", "GachaDB", "CheckInDB", "OpenServerDB",
                    "ClueDB", "ShopClientDB", "StoryReviewDB", "StoryReviewMetaDB", "TipDB"),
}
DB_PROFILES["battle-lean"] = DB_PROFILES["battle-lite"] + (
    "RoguelikeTopicDB", "BuildingDB", "ActivityDB", "SandboxPermDB", "RetroDB",
    "MedalDB", "CrisisDB", "CrisisV2DB", "CampaignDB", "ReplicateDB", "CharmDB",
    "ClimbTowerDB", "CooperateBattleDB", "ArkOdcDB", "CharMasterDB", "SpecialOperatorDB",
    "LegionModeBuffDB", "BuildingLocalDataDB")
# Real replay regression: EnemyHandBookDB is read by Scheduler._CreateEnemyItem;
# CharWordDB is read when a deployed character triggers its birth audio.

SPEC = importlib.util.spec_from_file_location("native_replay_probe_runner", Path(__file__).with_name("run-probe.py"))
RUNNER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RUNNER)


class NativeReplayError(ValueError):
    pass


def _need(condition, message):
    if not condition:
        raise NativeReplayError(message)


def _finite(value):
    return type(value) in (int, float) and math.isfinite(value)


def _integer(value, minimum=0, maximum=2**31 - 1):
    return type(value) is int and minimum <= value <= maximum


def _db_profile_names(db_profile):
    _need(isinstance(db_profile, str) and db_profile in DB_PROFILES,
          "Unknown native DB profile")
    return DB_PROFILES[db_profile]


def validate_db_profile(diagnostics, db_profile="full", allow_legacy_full=False):
    expected = _db_profile_names(db_profile)
    report = diagnostics.get("dbProfile")
    # Keep direct validation of older full-profile artifacts compatible. New
    # simulate() executions below require the generated script's actual report.
    if report is None and db_profile == "full" and allow_legacy_full:
        return
    _need(isinstance(report, dict) and report.get("name") == db_profile,
          "Native DB profile differs from requested profile or is missing")
    retained, omitted = report.get("retainedTypes"), report.get("omittedTypes")
    _need(isinstance(retained, list) and isinstance(omitted, list), "Native DB type arrays missing")
    for names in (retained, omitted):
        _need(len(names) <= 128 and all(isinstance(name, str) and 1 <= len(name) <= 128
              and name.isascii() and name.replace("_", "").isalnum()
              and not name[0].isdigit() for name in names), "Native DB type name invalid")
        _need(len(set(names)) == len(names), "Native DB type names contain duplicates")
    _need(retained and not set(retained).intersection(omitted), "Native DB retained/omitted types overlap or are empty")
    _need(set(omitted) == set(expected), "Native DB omissions differ from the exact selected profile")
    _need(_integer(report.get("configuredCount"), 1, 128)
          and _integer(report.get("retainedCount"), 1, 128)
          and _integer(report.get("omittedCount"), 0, 128)
          and report["retainedCount"] == len(retained) and report["omittedCount"] == len(omitted)
          and report["configuredCount"] == len(retained) + len(omitted),
          "Native DB table counts disagree with actual type arrays")


def _all_finite(value, depth=0):
    _need(depth <= 96, "Native output exceeds JSON nesting limit")
    if isinstance(value, dict):
        for item in value.values():
            _all_finite(item, depth + 1)
    elif isinstance(value, list):
        for item in value:
            _all_finite(item, depth + 1)
    elif type(value) in (int, float):
        _need(_finite(value), "Native output has a nonfinite number")


def validate_presentation(diagnostics, profile="full", allow_legacy_full=False):
    _need(isinstance(profile, str) and profile in PRESENTATION_PROFILES, "Unknown presentation profile")
    report = diagnostics.get("presentationProfile")
    if report is None and profile == "full" and allow_legacy_full:
        return
    _need(isinstance(report, dict) and report.get("name") == profile,
          "Native presentation profile differs from request or is missing")
    if not allow_legacy_full or "audioAssetLoadingDisabled" in report:
        _need(report.get("audioAssetLoadingDisabled") is True and report.get("audioPreloadDisabled") is True
              and _integer(report.get("audioAssetRequestsSkipped"), 0, 2**31 - 1)
              and _integer(report.get("audioClipObjects"), 0, 10000)
              and _integer(report.get("loadedAudioClipObjects"), 0, 0),
              "Native worker did not confirm its disabled audio resource pipeline")
    if profile == "full":
        return
    for key in ("audioPreloadDisabled", "lazyAnimation", "meshUpdatesDisabled", "animationEventsRetained"):
        _need(report.get(key) is True, "Native presentation assertion missing: " + key)
    for key in ("skeletonObjects", "skeletonsWithoutMesh", "audioClipObjects", "loadedAudioClipObjects"):
        _need(_integer(report.get(key), 0, 10000), "Invalid presentation object count: " + key)
    _need(report["skeletonObjects"] > 0 and report["skeletonObjects"] == report["skeletonsWithoutMesh"]
          and report["loadedAudioClipObjects"] == 0,
          "Native presentation object counts disagree")


def official_percent(progress):
    """ComposeBattleRoundFinishData: float32 multiply, then Math.Round/even."""
    _need(_finite(progress) and 0 <= progress <= 1, "Invalid native complete progress")
    single = struct.unpack("<f", struct.pack("<f", progress))[0]
    scaled = struct.unpack("<f", struct.pack("<f", single * 100.0))[0]
    return int(round(scaled))


def validate_result(value, request, max_ticks, db_profile="full", presentation_profile="full", *,
                    native_auto_deploy=False):
    _db_profile_names(db_profile)
    if db_profile != "full":
        _need(request.get("stageId") == "main_01-07"
              and request.get("levelId") == "Obt/Main/level_main_01-07",
              "Experimental DB profiles are limited to the verified ordinary 1-7 fixture")
    _need(isinstance(value, dict), "Native result must be an object")
    _all_finite(value)
    _need(type(value.get("schemaVersion")) is int and value["schemaVersion"] == 1
          and value.get("source") == "native-il2cpp" and value.get("completed") is True,
          "Native worker did not report actual completed replay")
    _need(value.get("stageId") == request["stageId"] and value.get("levelId") == request["levelId"],
          "Native result stage/level differs from request")
    stats, outcome, diagnostics = (value.get(name) for name in ("stats", "outcome", "diagnostics"))
    _need(all(isinstance(x, dict) for x in (stats, outcome, diagnostics)), "Native result objects missing")
    for flag in ("nullGraphics", "manualOnly", "emptySession"):
        _need(diagnostics.get(flag) is True, "Native isolation assertion missing: " + flag)
    if request.get("squadSource") == "level.predefines":
        fixed = diagnostics.get("predefinedSquad")
        _need(isinstance(fixed, dict) and fixed.get("stageId") == request["stageId"]
              and fixed.get("levelId") == request["levelId"] and _integer(fixed.get("playerSlots"), 0, 0),
              "Missing native predefined squad proof")
        for key in ("operatorCards", "preplacedOperators"):
            _need(isinstance(fixed.get(key), list) and all(isinstance(id, str) and id for id in fixed[key]),
                  "Missing native predefined identities: " + key)
    validate_db_profile(diagnostics, db_profile, allow_legacy_full=True)
    validate_presentation(diagnostics, presentation_profile, allow_legacy_full=True)
    ticks = diagnostics.get("nativeTicks")
    _need(_integer(ticks, 4, max_ticks), "Native tick count exceeds budget or is invalid")
    pending, retry = diagnostics.get("pendingLogs"), diagnostics.get("retryLogs")
    if native_auto_deploy:
        report = value.get("nativeAutoDeploy")
        _need(isinstance(report, dict) and _integer(pending, 0, MAX_OPERATIONS)
              and _integer(retry, 0, MAX_OPERATIONS) and pending + retry <= len(request["journal"]["logs"])
              and _integer(report.get("pendingDueLogs"), 0, pending), "Invalid native auto-deploy queue counts")
        _need(_integer(report.get("savedRemainingLifePoint"))
              and report["savedRemainingLifePoint"] == request["journal"]["metadata"].get("remainingLifePoint"),
              "Native auto-deploy life-point reference differs from the recording")
        for field in ("firstUnsyncedTick", "firstBelowSavedHpTick"):
            _need(field in report and (report[field] is None or _integer(report[field], 1, ticks)),
                  "Invalid native auto-deploy observation: " + field)
    else:
        _need("nativeAutoDeploy" not in value and _integer(pending, 0, 0) and _integer(retry, 0, 0),
              "Native replay has unconsumed or failed operations")
    delta, elapsed = diagnostics.get("fixedDeltaTime"), value.get("completeTime")
    _need(_finite(delta) and abs(delta - FIXED_STEP) < 1e-8, "Native fixed step differs from official TimeManager")
    _need(_finite(elapsed) and elapsed > 0 and abs(elapsed - ticks * FIXED_STEP) < 0.001,
          "Native complete time differs from actual fixed ticks")
    for name in ("charStats", "enemyStats", "skillTrigStats"):
        _need(isinstance(stats.get(name), list), "Native stats missing array: " + name)
    for name in ("killedEnemiesCnt", "leftHp", "fixedPlayTime"):
        _need(_integer(stats.get(name)), "Native stats invalid integer: " + name)
    for name in ("totalDamage", "totalHeal"):
        _need(_finite(stats.get(name)) and stats[name] >= 0, "Native stats invalid numeric value: " + name)
    _need(stats.get("access") in (None, ""), "Owned native worker unexpectedly has session access")
    _need(type(stats.get("autoReplayCancelled")) is int and stats["autoReplayCancelled"] == 0,
          "Native replay was cancelled")
    _need(isinstance(stats.get("hash"), str) and isinstance(stats.get("packageName"), str),
          "Native runtime identity fields missing")
    _need(abs(stats["fixedPlayTime"] - elapsed * 1000) < 1.01,
          "Native stats fixedPlayTime is not the actual millisecond clock")
    for name in ("killedEnemiesCnt", "validKilledEnemiesCnt", "missedEnemiesCnt", "remainingLifePoint"):
        _need(_integer(outcome.get(name)), "Native outcome invalid integer: " + name)
    _need(_integer(outcome.get("gameResult"), 1, 3), "Native game has not actually finished")
    _need(_finite(outcome.get("standardPlayTime")) and abs(outcome["standardPlayTime"] - elapsed) < 0.001,
          "Fresh native Journal time differs from actual simulation")
    _need(outcome["killedEnemiesCnt"] == stats["killedEnemiesCnt"]
          and outcome["remainingLifePoint"] == stats["leftHp"], "Native outcome and stats disagree")
    rank, maximum_hp = value.get("battleRank"), value.get("maxLifePoint")
    _need(_integer(rank, 1, 3) and _integer(maximum_hp, 1), "Native rank/life-point limit missing")
    # Official common finish parser. This runner only permits natural completion
    # and does not give up, so its separate isGiveUp downgrade cannot apply.
    complete_state = 1 if rank == 3 and stats["leftHp"] < maximum_hp else rank
    result = deepcopy(value)
    result["finishOutcome"] = {"killCnt": outcome["killedEnemiesCnt"],
                               "validKillCnt": outcome["validKilledEnemiesCnt"],
                               "completeState": complete_state,
                               "percent": official_percent(value.get("completeProgress"))}
    return result


LUA_STRING_BYTES = tuple(chr(byte) if 32 <= byte < 127 and chr(byte) not in '"\\'
                         else f"\\{byte:03d}" for byte in range(256))


def lua_string(value):
    return '"' + "".join(map(LUA_STRING_BYTES.__getitem__, value.encode("utf8"))) + '"'


def make_script(bindings, destination, max_ticks, batch_ticks, db_profile="full", presentation_profile="full"):
    omitted_db_types = _db_profile_names(db_profile)
    _need(isinstance(presentation_profile, str) and presentation_profile in PRESENTATION_PROFILES,
          "Unknown presentation profile")
    prefix = "\n".join("local worker" + name[0].upper() + name[1:] + "=" + lua_string(bindings[name])
                       for name in ("stageId", "levelId", "journalJson", "advancedJson"))
    prefix += "\nlocal workerNativeAutoDeploy=" + ("true" if bindings.get("nativeAutoDeploy") else "false")
    prefix += "\nlocal workerPredefinedSquad=" + ("true" if bindings.get("predefinedSquad") else "false")
    for field, name in (("observeTick", "workerObserveTick"), ("predictTick", "workerPredictTick")):
        prefix += "\nlocal " + name + "=" + (str(bindings[field]) if field in bindings else "nil")
    prefix += "\nlocal workerRewindOperation=" + (str(bindings["rewindOperation"]) if "rewindOperation" in bindings else "nil")
    rogue = bindings.get("roguelike")
    prefix += "\nlocal workerRoguelikeJson=" + (lua_string(rogue) if rogue else "nil")
    if rogue:
        obj = json.loads(rogue)
        prefix += "\nlocal workerRoguelikeTopic=" + lua_string(obj["meta"]["topicId"])
        for name, n in (("Hp", obj["hp"]), ("MaxHp", obj["maxHp"]), ("Shield", obj["shield"]),
                        ("Seed", obj["meta"]["seed"]), ("OuterCount", len(obj["outerBuffs"])),
                        ("RelicCount", len(obj["relicBuffs"])), ("ExtraCount", len(obj["extraBuffs"]))):
            prefix += "\nlocal workerRoguelike" + name + "=" + str(n)
    for binding, name in (("tower", "workerTowerJson"), ("crisis", "workerCrisisJson"),
                          ("recalRune", "workerRecalRuneJson")):
        payload = bindings.get(binding)
        prefix += "\nlocal " + name + "=" + (lua_string(payload) if payload else "nil")
    prefix += "\nlocal workerResultPath=" + lua_string(destination.as_posix())
    prefix += f"\nlocal workerMaxTicks={max_ticks}\nlocal workerBatchTicks={batch_ticks}\n"
    prefix += "local workerDbProfile=" + lua_string(db_profile) + "\n"
    prefix += "local workerOmitDbTypes={" + ",".join(lua_string(name) for name in omitted_db_types) + "}\n"
    db_source = (Path(__file__).parent.parent / "lua/worker/db.lua").read_text(encoding="utf8")
    prefix += "local workerLoadDb=(function()\n" + db_source + "\nend)()\n"
    rng_source = (Path(__file__).parent.parent / "lua/runtime/battle/rng.lua").read_text(encoding="utf8")
    prefix += "local workerRng=(function()\n" + rng_source + "\nend)()\n"
    presentation_source = (Path(__file__).parent.parent / "lua/worker/presentation.lua").read_text(encoding="utf8")
    prefix += "local workerPresentationProfile=" + lua_string(presentation_profile) + "\n"
    prefix += "local workerPresentation=(function()\n" + presentation_source + "\nend)()\n"
    if "tickPolicy" in bindings:
        config = bindings["tickPolicy"]
        policy = (Path(__file__).parent.parent / "lua/worker/tick_policy.lua").read_text(encoding="utf8")
        prefix += "local workerTickFactory=(function()\n" + policy + "\nend)()\n"
        prefix += "local workerTickLimits={" + ",".join(f"{key}={value}" for key, value in config.items()) + "}\n"
    prefix += "local workerCaptureJournal=" + ("true" if bindings.get("captureJournal") else "false") + "\n"
    if "sceneKey" in bindings:
        prefix += "local workerSceneKey=" + lua_string(bindings["sceneKey"]) + chr(10)
    template = Path(__file__).parent.parent / "lua/worker/replay.lua"
    script = prefix + template.read_text(encoding="utf8")
    _need(len(script.encode("utf8")) <= MAX_SCRIPT_BYTES, "Generated native task exceeds the 1 MiB script limit")
    return script


def _no_reparse(path):
    for part in (path, *path.parents):
        if part.exists() or part.is_symlink():
            info = part.lstat()
            _need(not stat.S_ISLNK(info.st_mode) and not getattr(info, "st_file_attributes", 0) & 0x400,
                  "Reparse points are not allowed in native worker paths")


def _read(path, maximum):
    _no_reparse(path)
    _need(path.is_file() and 0 < path.stat().st_size <= maximum, "Input file is absent or exceeds byte limit: " + str(path))
    with path.open("rb") as stream:
        data = stream.read(maximum + 1)
    _need(0 < len(data) <= maximum, "Input file changed beyond byte limit")
    return data


def _json(data):
    def pairs(items):
        result = dict(items)
        _need(len(result) == len(items), "Duplicate native JSON key")
        return result
    def constant(_value):
        raise NativeReplayError("Nonfinite native JSON number")
    return json.loads(data.decode("utf-8-sig"), object_pairs_hook=pairs, parse_constant=constant)


def _stage(stage, cache=None):
    raw = _read(stage / "stage-manifest.json", MAX_MANIFEST_BYTES)
    if cache and cache["stage"] == stage and cache["raw"] == raw:
        return cache["verified"]
    manifest = _json(raw)
    _need(manifest.get("schemaVersion") == 1 and manifest.get("engineReady") is False
          and Path(manifest["output"]).resolve() == stage, "Explicit isolated stage manifest is required")
    source = Path(manifest["gameDir"]).resolve(strict=True)
    _need(stage != source and source not in stage.parents, "Installed client cannot be executed as a worker")
    runtime = manifest.get("runtimeVersionCheck", {})
    _need(runtime.get("exactVersionMatch") is True and runtime.get("playerVersion") == "2021.3.39f1"
          and runtime.get("sourceDataVersion") == "2021.3.39f1", "Only the verified global f1 runtime is supported")
    resources = manifest.get("localResources", {})
    release = NATIVE_RELEASES.get(resources.get("manifestVersion"))
    _need(release is not None and resources.get("indexSha256") == release["index"],
          "Unvalidated local resource version")
    profile = manifest.get("battleSceneProfile", {})
    _need(profile.get("profileName") == release["profile"] and profile.get("outputSha256") == release["scene"]
          and profile.get("changedSerializedBytes") == 2, "Verified original battle scene isolation profile required")
    options = manifest.get("localOptionsExport", {})
    _need(all(options.get(key) is True for key in
              ("audioOptionsExported", "avgControllerPrefabExported", "gradingOptionsExported")),
          "Native replay requires explicit audio, AVG prefab and grading options")
    assembly = [row for row in manifest.get("files", []) if Path(row["destination"]).name == "GameAssembly.dll"]
    _need(len(assembly) == 1 and assembly[0].get("stagedSha256") == release["assembly"],
          "Only the explicitly validated GameAssembly build is supported")
    if "stageId" in release:
        _need(resources.get("streamingVersionId") == release["version"] and resources.get("manifestName") == release["manifest"]
              and profile.get("sourceSha256") == release["sourceScene"]
              and profile.get("gameAssemblySha256") == release["assembly"]
              and profile.get("sourceIndexSha256") == release["index"]
              and profile.get("officialResourceVersion") == release["version"], "Scene and installed resource release differ")
        index = Path(resources["externalResourceRoot"]) / "hot_update_list.json"
        bundles = stage / "worker_Data/StreamingAssets/AB/Windows"
        _need(hashlib.sha256(_read(index, MAX_MANIFEST_BYTES)).hexdigest() == release["index"]
              and hashlib.sha256(_read(bundles / release["manifest"], 64 * 1024 * 1024)).hexdigest() == release["manifestSha256"],
              "Installed resource index or staged native manifest differs from the verified release")
        executable = stage / "GameAssembly.dll"
        _no_reparse(executable)
        with executable.open("rb") as stream:
            digest = hashlib.sha256()
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(block)
        _need(digest.hexdigest() == release["assembly"], "Staged GameAssembly differs from the tested build")
    if cache is not None:
        cache.update(stage=stage, raw=raw, verified=(manifest, source))
    return manifest, source


def _experimental_scene(stage, request):
    from local_resources import resource_name
    catalog = _json(_read(stage / "scene-catalog.json", MAX_MANIFEST_BYTES))
    _need(catalog.get("schemaVersion") == 1 and catalog.get("experimental") is True,
          "Explicit experimental scene catalog is required")
    row = catalog.get("byStage", {}).get(request["stageId"], {})
    _need(row.get("status") == "profiled" and row.get("levelId") == request["levelId"],
          "Requested stage has no verified experimental scene profile: " + str(row.get("error", "missing scene")))
    relative = Path(row.get("evidence", ""))
    _need(not relative.is_absolute() and len(relative.parts) == 2 and relative.parts[0] == "scene-profiles"
          and relative.suffix == ".json" and len(relative.stem) == 64, "Invalid scene evidence path")
    proof_bytes = _read(stage / relative, MAX_MANIFEST_BYTES)
    proof = _json(proof_bytes)
    name = resource_name(row.get("bundleName"))
    _need(name.startswith("scenes/") and name.endswith(".ab") and row.get("sceneKey") == name[:-3]
          and proof.get("sceneKey") == row["sceneKey"] and proof.get("sceneBundleName") == name,
          "Scene catalog and original bundle identity disagree")
    _need(proof.get("profileName") in ("main-01-07", "experimental-native-scene-v1")
          and proof.get("changedSerializedBytes") == 2
          and proof.get("allObjectOffsetsSizesTypesPreserved") is True
          and proof.get("allUnrelatedObjectBytesPreserved") is True, "Experimental scene invariants missing")
    actual = hashlib.sha256(_read(stage / "worker_Data/StreamingAssets/AB/Windows" / name, 64*1024*1024)).hexdigest()
    _need(actual == row.get("outputSha256") == proof.get("outputSha256"), "Experimental scene hash changed")
    return {"sceneKey": row["sceneKey"], "sceneSha256": actual,
            "evidenceSha256": hashlib.sha256(proof_bytes).hexdigest()}



_REPLAY_QUEUE_DIAGNOSTIC = re.compile(
    r"^replay-queue-v1 ticks=(\d{1,6}) finish=(\d{1,6}\.\d{6}) pending=(\d{1,5}) due=(\d{1,5}) retry=(\d{1,5})$",
    re.M,
)


def replay_queue_diagnostic(probe, max_ticks):
    """Report the reason for a blocked replay without accepting its settlement."""
    if (probe.get("terminationReason") or probe.get("managedExceptions") or probe.get("exceptions")
            or probe.get("diagnosticErrors")):
        return None
    native = probe.get("nativeReport") or {}
    if native.get("phase") != "probe" or native.get("status") != "failed" or native.get("blockedNetworkCalls") != 0:
        return None
    error = (native.get("details") or {}).get("error")
    if not isinstance(error, str):
        return None
    match = _REPLAY_QUEUE_DIAGNOSTIC.search(error)
    if match is None:
        return None
    ticks, finish, pending, due, retry = match.groups()
    ticks, finish, pending, due, retry = int(ticks), float(finish), int(pending), int(due), int(retry)
    if (not 4 <= ticks <= max_ticks or abs(finish - ticks * FIXED_STEP) >= .001
            or not 0 < pending + retry <= 10_000 or due > pending):
        return None
    if retry:
        reason = "operation-retry-pending"
    elif due:
        reason = "due-operation-still-queued"
    else:
        reason = "battle-finished-before-pending-operations"
    return {"reason": reason, "finishTick": ticks, "finishSeconds": finish,
            "pendingLogs": pending, "pendingDueLogs": due, "retryLogs": retry}


def replay_limits(request, experimental, timeout=None, max_ticks=None):
    tick_cap = EXPERIMENTAL_MAX_TICKS if experimental else DEFAULT_MAX_TICKS
    wall_cap = EXPERIMENTAL_MAX_TIMEOUT if experimental else 120
    if max_ticks is None:
        max_ticks = DEFAULT_MAX_TICKS
        if experimental:
            journal = request["journal"]
            horizon = max(journal["metadata"]["standardPlayTime"],
                          journal["logs"][-1]["timestamp"] if journal["logs"] else 0)
            # Recorded length is a sizing hint, never a completion signal.
            allowance = max(60, horizon * 0.10)
            max_ticks = min(tick_cap, max(max_ticks, math.ceil((horizon + allowance) / FIXED_STEP)))
    _need(_integer(max_ticks, 4, tick_cap), "Invalid native tick budget")
    if timeout is None:
        # Dense late waves measured near 200 ticks/s across shared worker slots.
        # Small cases retain the original experimental wall budget.
        timeout = min(wall_cap, max(120, 20 + (max_ticks + 179) // 180)) if experimental else DEFAULT_TIMEOUT
    _need(_integer(timeout, 2, wall_cap), "Invalid native wall-clock budget")
    return timeout, max_ticks


_TICK_BUDGET_DIAGNOSTIC = re.compile(
    r"^replay-tick-budget-v1 ticks=(\d{1,6}) elapsed=(\d{1,6}\.\d{6})$", re.M
)


def replay_budget_diagnostic(probe, timeout, max_ticks):
    native = probe.get("nativeReport") or {}
    if probe.get("terminationReason") in ("parent-timeout", "log-limit"):
        reason = probe["terminationReason"]
    elif (not probe.get("terminationReason") and probe.get("exitCode") == 124
          and native.get("phase") == "timeout" and native.get("status") == "failed"
          and (native.get("details") or {}).get("seconds") == timeout):
        reason = "worker-timeout"
    else:
        if (probe.get("terminationReason") or probe.get("managedExceptions") or probe.get("exceptions")
                or probe.get("diagnosticErrors") or native.get("phase") != "probe"
                or native.get("status") != "failed" or native.get("blockedNetworkCalls") != 0):
            return None
        error = (native.get("details") or {}).get("error")
        match = _TICK_BUDGET_DIAGNOSTIC.search(error) if isinstance(error, str) else None
        if not match:
            return None
        ticks, elapsed = int(match[1]), float(match[2])
        if ticks != max_ticks or abs(elapsed - ticks * FIXED_STEP) >= .001:
            return None
        return {"reason": "tick-limit", "tickLimit": max_ticks, "timeoutSeconds": timeout,
                "nativeTicks": ticks, "nativeSeconds": elapsed}
    result = {"reason": reason, "tickLimit": max_ticks, "timeoutSeconds": timeout}
    last = ((native.get("details") or {}).get("lastReport") or {}) if reason == "worker-timeout" else native
    if last.get("phase") == "probe" and last.get("status") == "running" and last.get("blockedNetworkCalls") == 0:
        progress = (last.get("details") or {}).get("progress")
        if isinstance(progress, list) and progress and isinstance(progress[0], str):
            match = re.fullmatch(r"native-battle-frame-(\d{1,6})", progress[0])
            if match and 1 <= int(match[1]) <= max_ticks:
                result["lastObservedNativeTicks"] = int(match[1])
    return result



def _context_input(request, artifact, request_sha, mode):
    _need(isinstance(artifact, dict)
          and set(artifact) == {"schemaVersion", "requestSha256", "resolvedLevelId", "gameMode", "nativeInput"}
          and _integer(artifact["schemaVersion"], 1, 1) and artifact["requestSha256"] == request_sha
          and artifact["resolvedLevelId"] == request["levelId"] and artifact["gameMode"] == mode,
          f"{mode} context does not match this request, level or game mode")
    data = artifact["nativeInput"]
    _need(isinstance(data, dict), f"{mode} context requires an explicit nativeInput object")
    return data


def _context_json(data):
    def plain(x, depth=0):
        _need(depth <= 32, "Native battle context exceeds nesting limit")
        if isinstance(x, dict):
            for k, v in x.items():
                _need(isinstance(k, str) and not k.startswith("$"), "Unsupported native serializer metadata")
                plain(v, depth + 1)
        elif isinstance(x, list):
            for v in x:
                plain(v, depth + 1)
        elif type(x) is int:
            _need(-(1 << 53) < x < (1 << 53), "Invalid native battle context integer")
        elif type(x) is float:
            _need(math.isfinite(x), "Invalid native battle context number")
    plain(data)
    payload = json.dumps(data, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)
    _need(len(payload.encode()) <= 192_000, "Native battle context exceeds byte budget")
    return payload


def roguelike_snapshot(request, artifact, request_sha):
    """Accept only effective, same-battle native inputs; Journal alone has no run modifiers."""
    match = re.fullmatch(r"ro([1-6])_[A-Za-z0-9_#-]+", request["stageId"])
    rogue_stage = match is not None or request["levelId"].lower().startswith("obt/roguelike/")
    if not rogue_stage:
        _need(artifact is None, "Roguelike context cannot be used for an ordinary battle")
        return None
    _need(match is not None and isinstance(artifact, dict),
          "Roguelike Journal lacks effective native start input (HP, shield, relics and topic effects)")
    data = _context_input(request, artifact, request_sha, "ROGUELIKE")
    _need(set(data) == {"hp", "maxHp", "shield", "outerBuffs", "relicBuffs", "extraBuffs", "meta"},
          "Incomplete native RoguelikeInput")
    _need(_integer(data["maxHp"], 1, 10_000) and _integer(data["hp"], 1, data["maxHp"])
          and _integer(data["shield"], 0, 10_000), "Invalid native Roguelike HP/shield")
    _need(all(isinstance(data[k], list) and len(data[k]) <= 512 for k in ("outerBuffs", "relicBuffs", "extraBuffs")),
          "All effective Roguelike buff sources must be explicit ordered arrays")
    meta = data["meta"]
    _need(isinstance(meta, dict) and meta.get("topicId") == "rogue_" + match[1]
          and _integer(meta.get("seed"), -(1 << 31), (1 << 31) - 1),
          "Native Roguelike topic/seed missing or mismatched")
    # Limit this first path to ordinary ROGUELIKE, with no resumed or injected combat snapshot.
    _need(not any(meta.get(k) for k in ("battleSnapshot", "enemyHpInfo", "exBattlePlayerData")),
          "Resumed or special-initial-state Roguelike battles are not supported")
    _need({"tmpCharList", "charBuffs", "diceRoll", "boxInfo", "san", "mode"} <= set(meta),
          "Roguelike input is missing explicit temporary operators, character buffs, dice, boxes, or mode")
    return _context_json(data)


def mode_snapshot(request, artifact, request_sha):
    level = request["levelId"].lower()
    stage = request["stageId"].lower()
    classic_crisis = level.startswith("obt/rune/") or stage.startswith("level_rune_")
    recal_rune = level.startswith("obt/recalrune/") or stage.startswith("level_recalrune_")
    _need(not re.match(r"(?:activities/)?act\d+autochess[/_]", level)
          and not re.match(r"act\d+autochess[/_]", stage),
          "AutoChess battles require the stronghold-lab worker and native multi-scene round input")
    if level.startswith("obt/legion/") or stage.startswith("lt_"):
        mode, key = "LEGION", "tower"
    elif recal_rune:
        mode, key = "RECAL_RUNE", "recalRune"
    elif classic_crisis or level.startswith("obt/crisis/") or stage.startswith(("crisis_", "level_crisis_")):
        mode, key = "CRISIS", "crisis"
    else:
        _need(artifact is None, "This battle does not accept a native mode context")
        return None, None, None
    _need(artifact is not None, f"{mode} Journal requires effective native start input via --mode-context")
    data = _context_input(request, artifact, request_sha, mode)
    fields = {"packedRunes", "legionInput" if key == "tower" else "stage"}
    _need(set(data) == fields, f"Incomplete native {mode} input")
    runes = data["packedRunes"]
    recorded = request["journal"]["runeList"] or []
    _need(isinstance(runes, list) and len(runes) == len(recorded)
          and all(isinstance(rune, dict) and rune.get("id") == rune_id
                  and isinstance(rune.get("runes"), list) and rune["runes"]
                  for rune, rune_id in zip(runes, recorded)),
          f"{mode} packed runes must match the Journal selections in order")
    if key == "tower":
        legion = data["legionInput"]
        _need(isinstance(legion, dict) and set(legion) == {"professionSkillPart", "trapInfos"}
              and all(isinstance(legion[k], list) for k in legion), "Incomplete native LegionInput")
    else:
        crisis = data["stage"]
        ids = {"stageId"} if classic_crisis or recal_rune else {"stageId", "mapId"}
        _need(isinstance(crisis, dict) and set(crisis) == ids | {"levelId"}
              and isinstance(crisis["levelId"], str) and crisis["levelId"].lower() == level
              and all(isinstance(crisis[k], str) and re.fullmatch(r"[A-Za-z0-9_#-]{1,128}", crisis[k]) for k in ids)
              and request["stageId"] in (crisis[k] for k in ids), "Invalid native Crisis stage mapping")
        if recal_rune:
            _need(level == "obt/recalrune/" + stage and stage.startswith("level_recalrune_") and recorded
                  and len(set(recorded)) == len(recorded), "Invalid RecalRune stage or rune selections")
    return mode, key, _context_json(data)


def simulate(stage, request_bytes, output, timeout=None, max_ticks=None, batch_ticks=120, db_profile="full",
             presentation_profile="full", *, experimental=False, native_auto_deploy=False,
             predict_tick=None, observe_tick=None, checkpoint_proof=None, rewind_operation=None,
             roguelike_context=None, mode_context=None, low_latency=False, tick_policy=None, capture_journal=False):
    job = _replay_job(stage, request_bytes, output, timeout, max_ticks, batch_ticks, db_profile,
                      presentation_profile, experimental=experimental, native_auto_deploy=native_auto_deploy,
                      predict_tick=predict_tick, observe_tick=observe_tick, checkpoint_proof=checkpoint_proof,
                      rewind_operation=rewind_operation, roguelike_context=roguelike_context,
                      mode_context=mode_context, tick_policy=tick_policy, capture_journal=capture_journal)
    task = next(job)
    probe_dir = task["output"] / "probe"
    probe = RUNNER.run(task["stage"], probe_dir, task["output"] / "replay-task.lua", task["timeout"], False, True,
                       max_unity_log=task["logLimit"], resource_failure_tokens=RESOURCE_FAILURES, low_latency=low_latency)
    return _finish_replay(job, probe, probe_dir, 0)


def _finish_replay(job, probe, probe_dir, index):
    try:
        job.send((probe, probe_dir, index))
    except StopIteration as done:
        return done.value
    raise RuntimeError("Replay unexpectedly requested a second execution")


def _verify_presentation_stage(stage, manifest, profile):
    if profile == "minimal":
        audio = manifest.get("audioSettingsProfile", {})
        _need(audio.get("profileName") == "stock-global-f1-worker-disable-audio-v1"
              and audio.get("targetDisableAudio") is True and audio.get("typedRoundtripVerified") is True
              and audio.get("metadataPreserved") is True and _integer(audio.get("fieldOffset"), 0, 16 * 1024 * 1024),
              "Minimal presentation requires an explicitly staged native audio-disabled profile")
        manager = _read(stage / "worker_Data/globalgamemanagers", 16 * 1024 * 1024)
        _need(audio["fieldOffset"] < len(manager) and manager[audio["fieldOffset"]] == 1,
              "Native audio-disable field differs from verified stage evidence")


def _replay_job(stage, request_bytes, output, timeout=None, max_ticks=None, batch_ticks=120, db_profile="full",
                presentation_profile="full", *, experimental=False, native_auto_deploy=False,
                predict_tick=None, observe_tick=None, checkpoint_proof=None, rewind_operation=None,
                roguelike_context=None, mode_context=None, stage_cache=None, tick_policy=None, capture_journal=False):
    _db_profile_names(db_profile)
    _need(isinstance(presentation_profile, str) and presentation_profile in PRESENTATION_PROFILES,
          "Unknown presentation profile")
    _need(type(experimental) is bool and (not experimental or (db_profile == "full" and presentation_profile == "minimal")),
          "Experimental multi-stage execution requires full DB and silent minimal presentation")
    _need(_integer(batch_ticks, 1, 240), "Invalid native tick batch size")
    request = parse_request(request_bytes, experimental=experimental)
    timeout, max_ticks = replay_limits(request, experimental, timeout, max_ticks)
    _need(type(native_auto_deploy) is bool, "Invalid native auto-deploy mode")
    if native_auto_deploy:
        _need(_integer(request["journal"]["metadata"].get("remainingLifePoint")),
              "Native auto-deploy needs a saved Journal with recorded remaining life points")
    boundary = predict_tick if predict_tick is not None else observe_tick
    observing = observe_tick is not None or rewind_operation is not None
    if rewind_operation is not None:
        _need(boundary is None and not native_auto_deploy
              and _integer(rewind_operation, 1, len(request["journal"]["logs"])),
              "Rewind operation must be an existing 1-based Journal operation")
    if boundary is not None:
        _need(_integer(boundary, 0, max_ticks - 1) and not native_auto_deploy
              and (predict_tick is None or observe_tick is None), "Invalid or conflicting replay checkpoint")
    src_hash = hashlib.sha256(request_bytes).hexdigest()
    rogue = roguelike_snapshot(request, roguelike_context, src_hash)
    game_mode, mode_key, mode_payload = mode_snapshot(request, mode_context, src_hash)
    mode_provenance = {}
    if rogue or mode_payload:
        _need(experimental and not native_auto_deploy,
              "Native mode context requires experimental replay without native auto-deploy")
        if rogue:
            game_mode = "ROGUELIKE"
            mode_provenance["roguelikeInputSha256"] = hashlib.sha256(rogue.encode()).hexdigest()
        else:
            mode_provenance.update(gameMode=game_mode, modeInputSha256=hashlib.sha256(mode_payload.encode()).hexdigest())
        if predict_tick is not None:
            _need(isinstance(checkpoint_proof, dict), "Mode-specific prediction requires an observed checkpoint")
            engine = checkpoint_proof.get("engine")
            _need(isinstance(engine, dict) and all(engine.get(k) == v for k, v in mode_provenance.items()),
                  "Checkpoint was observed with different native start inputs")
    _need(checkpoint_proof is None or predict_tick is not None, "Checkpoint proof requires prediction mode")
    working = request
    if predict_tick is not None:
        working = deepcopy(request)
        operations = working["journal"]["logs"]
        if checkpoint_proof is not None:
            _need(isinstance(checkpoint_proof, dict) and checkpoint_proof.get("requestSha256") == src_hash,
                  "Checkpoint proof does not match the original replay")
            witness = checkpoint_proof.get("checkpoint")
            _need(isinstance(witness, dict) and witness.get("tick") == predict_tick
                  and _integer(witness.get("operationsThroughTick"), 0, len(operations)),
                  "Checkpoint proof is missing a native operation boundary")
            working["journal"]["logs"] = operations[:witness["operationsThroughTick"]]
        else:
            cutoff = struct.unpack("<f", struct.pack("<f", predict_tick * FIXED_STEP))[0]
            working["journal"]["logs"] = [op for op in operations if predict_tick > 0 and
                                          struct.unpack("<f", struct.pack("<f", op["timestamp"]))[0] <= cutoff]
    bindings = build_bindings(working, experimental=experimental)
    if tick_policy is not None:
        limits = {"tickUs": (1, 30000), "work": (1, 4096), "decisions": (0, 108000), "actions": (0, 1024)}
        _need(isinstance(tick_policy, dict) and tick_policy.keys() == limits.keys()
              and all(_integer(tick_policy[key], *bounds) for key, bounds in limits.items()),
              "Invalid realtime solver budget")
        _need(not request["journal"]["logs"] and not any((native_auto_deploy, observing, predict_tick is not None,
              mode_context, roguelike_context, request.get("squadSource") == "level.predefines")),
              "Realtime policy requires an empty player Journal in an ordinary manual battle")
        bindings["tickPolicy"] = tick_policy
    bindings["captureJournal"] = capture_journal or tick_policy is not None
    if rogue:
        bindings["roguelike"] = rogue
    if mode_payload:
        bindings[mode_key] = mode_payload
    if observe_tick is not None:
        bindings["observeTick"] = observe_tick
    if rewind_operation is not None:
        bindings["rewindOperation"] = rewind_operation
    if predict_tick is not None:
        bindings["predictTick"] = predict_tick
    bindings["nativeAutoDeploy"] = native_auto_deploy
    stage, output = Path(stage).absolute(), Path(output).absolute()
    _no_reparse(stage)
    _no_reparse(output)
    stage = stage.resolve(strict=True)
    manifest, source = _stage(stage, stage_cache)
    release = NATIVE_RELEASES[manifest["localResources"]["manifestVersion"]]
    if "stageId" in release:
        _need(experimental and (request["stageId"], request["levelId"]) == (release["stageId"], release["levelId"]),
              "This release requires its verified experimental stage and level")
    scene_provenance = _experimental_scene(stage, request) if experimental else None
    if scene_provenance:
        if "stageId" in release:
            _need(scene_provenance["sceneSha256"] == release["scene"], "Experimental stage differs from validated release scene")
        bindings["sceneKey"] = scene_provenance["sceneKey"]
    _verify_presentation_stage(stage, manifest, presentation_profile)
    output = output.resolve(strict=False)
    _need(output != source and source not in output.parents, "Output must not enter installed client")
    _need(output != stage and output not in stage.parents and stage not in output.parents,
          "Native output must be separate from the staged worker")
    _need(not output.exists(), "Native output directory must not already exist")
    destination = output / "native-result.json"
    script = make_script(bindings, destination, max_ticks, batch_ticks, db_profile, presentation_profile)
    output.mkdir(parents=True)
    _no_reparse(output)
    (output / "replay-task.lua").write_text(script, encoding="utf8", newline="\n")
    unity_log_limit = RUNNER.MAX_LOG
    if experimental:
        # Dense long battles can exceed 32 MiB before natural settlement.
        unity_log_limit = RUNNER.MAX_UNITY_LOG if timeout > 120 else 32 * 1024 * 1024
    probe, probe_dir, probe_index = yield {
        "stage": stage, "output": output, "bindings": bindings, "timeout": timeout, "ticks": max_ticks,
        "logLimit": unity_log_limit, "requestSha256": src_hash,
    }
    result = {"schemaVersion": 1, "source": "native-il2cpp", "status": "blocked", "completed": False,
              "battleStatsProduced": False, "probeReport": str(probe_dir / "result.json")}
    budget = replay_budget_diagnostic(probe, timeout, max_ticks)
    if budget is not None:
        result["replayBudget"] = budget
    queues = replay_queue_diagnostic(probe, max_ticks)
    if queues is not None:
        result["replayQueue"] = queues
    if probe.get("resourceFailure") is not None:
        result["resourceFailure"] = probe["resourceFailure"]
    try:
        _need(probe.get("resourceFailure") is None,
              "Native resource load failed; incomplete resources cannot produce an accepted result")
        _need(probe.get("status") == "probe-passed" and type(probe.get("exitCode")) is int
              and probe["exitCode"] == 0 and probe.get("taskPassed") is True
              and probe.get("terminationReason") is None and not probe.get("managedExceptions")
              and not probe.get("exceptions") and not probe.get("diagnosticErrors"),
              "Owned native worker failed; inspect retained probe report")
        raw = probe.get("nativeReport", {})
        _need(raw.get("phase") == "probe" and raw.get("status") == "passed",
              "Native task did not report a completed successful phase")
        _need(raw.get("blockedNetworkCalls") == 0, "Native task attempted a network operation")
        details = raw.get("details", {})
        marker = "native-replay-checkpoint-v1" if observing else "native-replay-stats-v1"
        reports = details.get("results") or []
        _need(len(reports) > probe_index and reports[probe_index].startswith(marker + "\n"),
              "Native task did not finish the expected battle/stats pipeline")
        if game_mode:
            _need("nativeGameMode=" + game_mode in reports[probe_index].splitlines(),
                  "Native battle did not confirm the requested game mode")
        if release.get("stageId") == "act56side_01":
            _need("disabledShellGrass=1" in reports[probe_index].splitlines(),
                  "DS-1 native worker did not confirm its Null graphics scene setting")
        if probe_dir != output / "probe":
            _need("sessionRequestSha256=" + src_hash in reports[probe_index].splitlines(),
                  "Native batch case differs from the prepared request")
        native_bytes = _read(destination, MAX_RESULT_BYTES)
        raw_result = _json(native_bytes)
        witness_engine = {"gameAssemblySha256": release["assembly"], "resourceIndexSha256": release["index"],
                          "scene": scene_provenance, "dbProfile": db_profile, "presentationProfile": presentation_profile,
                          **mode_provenance}
        if observing:
            observed = raw_result.get("checkpoint")
            _need(raw_result.get("schemaVersion") == 1 and raw_result.get("source") == "native-il2cpp"
                  and all(raw_result.get(k) == request[k] for k in ("stageId", "levelId"))
                  and isinstance(observed, dict) and _integer(observed.get("tick"), 0, max_ticks)
                  and (rewind_operation is not None or observed["tick"] == boundary)
                  and _integer(observed.get("operationsThroughTick"), 0, len(working["journal"]["logs"])),
                  "Native run did not establish the requested checkpoint")
            if rewind_operation is not None:
                group = raw_result.get("operationBoundary")
                total = observed["operationsThroughTick"]
                _need(isinstance(group, dict) and group.get("requested") == rewind_operation
                      and _integer(group.get("from"), 1, rewind_operation)
                      and group.get("through") == total and total >= rewind_operation,
                      "Native operation boundary could not be verified")
                result["rewind"] = {**group, "tick": observed["tick"], "policy": "after-native-tick",
                                    "operation": request["journal"]["logs"][rewind_operation - 1]}
            result.update(status="checkpoint-observed", completed=True, scoreEligible=False,
                          checkpointProof={"requestSha256": src_hash, "checkpoint": observed, "engine": witness_engine})
            (output / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False) + "\n", encoding="utf8")
            return result
        native = validate_result(raw_result, request, max_ticks, db_profile, presentation_profile,
                                 native_auto_deploy=native_auto_deploy)
        if predict_tick is not None:
            observed = native.get("checkpoint")
            _need(isinstance(observed, dict) and observed.get("tick") == boundary
                  and native["diagnostics"]["nativeTicks"] > boundary
                  and observed.get("operationsThroughTick") == len(working["journal"]["logs"]),
                  "Native replay did not consume its prefix at the checkpoint")
            if checkpoint_proof is not None:
                _need(checkpoint_proof.get("engine") == witness_engine
                      and observed == checkpoint_proof["checkpoint"], "Native checkpoint differs from witness")
        validate_db_profile(native["diagnostics"], db_profile)
        validate_presentation(native["diagnostics"], presentation_profile)
        if experimental:
            presentation = native["diagnostics"]["presentationProfile"]
            selected_runes = request["journal"].get("runeList") or []
            _need(presentation.get("selectedOptionalRuneCount") == len(selected_runes),
                  "Native selected rune count differs from original Journal")
            _need(_integer(presentation.get("appliedOptionalRuneCount"), len(selected_runes))
                  and _integer(presentation.get("nativeRuneCount"))
                  and (not selected_runes or presentation["nativeRuneCount"] > 0),
                  "Original selected runes were not applied natively")
        accepted = dict(native)
        accepted.update(status="completed", battleStatsProduced=True,
                      provenance={"gameAssemblySha256": release["assembly"],
                                  "resourceIndexSha256": release["index"],
                                  "resourceVersion": manifest["localResources"]["manifestVersion"],
                                  "requestSha256": src_hash,
                                  "nativeOutputSha256": hashlib.sha256(native_bytes).hexdigest(),
                                  "statsSource": "BattleLogger.AchieveStats + official SERIALIZE_SETTINGS"})
        accepted.update(mode_provenance)
        if game_mode:
            accepted["gameMode"] = game_mode
        if game_mode == "RECAL_RUNE":
            score = native["diagnostics"]["presentationProfile"].get("recalRuneScore")
            _need(_integer(score), "Native RecalRune score was not calculated")
            accepted["recalRuneScore"] = score
            _need(native["stats"].get("packedRuneDataList") == selected_runes,
                  "Applied RecalRune selections differ from this battle's Journal")
        recorded = request["journal"]["metadata"]
        comparisons = (("standardPlayTime", native["completeTime"]),
                       ("killedEnemiesCnt", native["outcome"]["killedEnemiesCnt"]),
                       ("remainingLifePoint", native["outcome"]["remainingLifePoint"]))
        accepted["recordedDifferences"] = {key: {"recorded": recorded[key], "native": actual}
                                           for key, actual in comparisons if key in recorded
                                           and (abs(recorded[key] - actual) > 0.001 if _finite(recorded[key])
                                                else recorded[key] != actual)}
        if native_auto_deploy:
            accepted.update(status="auto-deploy-finished", scoreEligible=False)
        if predict_tick is not None:
            accepted.update(status="native-predicted", scoreEligible=False, battleStatsProduced=False)
            accepted.pop("recordedDifferences")
            accepted.pop("stats")
            accepted.pop("finishOutcome")
            if mode_provenance:
                accepted["predictionScope"] = "single-battle-not-run-settlement"
            accepted["prediction"] = {"method": "native-replay-prefix", "fromTick": predict_tick,
                                      "futureInput": "none", "witnessMatched": checkpoint_proof is not None,
                                      "omittedCommands": len(request["journal"]["logs"]) - len(working["journal"]["logs"]),
                                      "finishTick": native["diagnostics"]["nativeTicks"]}
        accepted["sessionFieldsReady"] = False
        accepted["sessionNote"] = ("Offline empty session: protocol access/beginTs/endTs/battleId remain consumer-owned. "
                                 "Native hash/packageName are retained exactly; no network settlement was attempted.")
        if experimental:
            accepted["experimental"] = True
            accepted["sceneProvenance"] = scene_provenance
        result.update(accepted)
    except (NativeReplayError, ValueError, OSError, KeyError, TypeError, RecursionError) as error:
        result["error"] = ("Native replay budget exceeded: " + budget["reason"]) if budget else str(error)[:1000]
    (output / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False) + "\n", encoding="utf8")
    return result


def simulate_batch(stage, requests, output, **options):
    import replay_batch
    return replay_batch.run(sys.modules.get(__name__) or importlib.import_module("simulate-replay"),
                            stage, requests, output, **options)


def simulate_prewarmed(stage, request_file, output, **options):
    import prewarm_replay
    return prewarm_replay.run(sys.modules.get(__name__) or importlib.import_module("simulate-replay"),
                              stage, request_file, output, **options)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", type=Path, required=True)
    parser.add_argument("--request", type=Path, action="append", required=True,
                        help="Prepared Journal. Repeat for sequential strict replays with a fresh scene for each")
    parser.add_argument("--output", type=Path, required=True, help="New isolated result directory")
    parser.add_argument("--timeout", type=int, help="Explicit wall limit; experimental defaults scale to the tick budget")
    parser.add_argument("--max-ticks", type=int, help="Explicit tick limit; experimental defaults scale to the Journal duration")
    parser.add_argument("--batch-ticks", type=int, default=120)
    parser.add_argument("--low-latency", action="store_true", help="Request Windows HighQoS for each native worker")
    parser.add_argument("--prewarm", action="store_true", help="Boot one native player and wait for one prepared JSON file after ready.json")
    parser.add_argument("--prewarm-wait", type=int, help="Seconds to wait for input after readiness, within --timeout (default 30)")
    parser.add_argument("--db-profile", choices=tuple(DB_PROFILES), default="full",
                        help="Opt-in experimental DB omissions for the verified 1-7 fixture; default full")
    parser.add_argument("--presentation-profile", choices=PRESENTATION_PROFILES, default="full",
                        help="minimal requires --disable-audio stage; retains animation events/bones and skips mesh updates")
    parser.add_argument("--experimental", action="store_true",
                        help="Explicit multi-stage experiment; requires a profiled scene catalog, full DB, and silent minimal presentation")
    parser.add_argument("--native-auto-deploy", action="store_true",
                        help="Report the game's natural auto-deploy outcome separately from strict scoring")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--observe-at-tick", "--rewind-to-tick", type=int, help="Observe a native boundary while retaining the original Journal")
    modes.add_argument("--rewind-to-operation", type=int, help="Observe the end of the native tick consuming this 1-based operation")
    modes.add_argument("--predict-from-tick", type=int, help="Rebuild the native prefix and continue without future input")
    parser.add_argument("--checkpoint-proof", type=Path, help="Observation result to verify the rebuilt prefix against")
    context = parser.add_mutually_exclusive_group()
    context.add_argument("--roguelike-context", type=Path, help="Same-battle native effective RoguelikeInput sidecar")
    context.add_argument("--mode-context", type=Path, help="Same-battle Crisis, RecalRune or Legion native start input")
    args = parser.parse_args()
    try:
        proof = None
        if args.checkpoint_proof:
            doc = _json(_read(args.checkpoint_proof, MAX_RESULT_BYTES))
            _need(isinstance(doc, dict) and isinstance(doc.get("checkpointProof"), dict),
                  "Invalid native checkpoint proof")
            proof = doc["checkpointProof"]
        options = dict(timeout=args.timeout, max_ticks=args.max_ticks, batch_ticks=args.batch_ticks,
                       db_profile=args.db_profile, presentation_profile=args.presentation_profile,
                       experimental=args.experimental, low_latency=args.low_latency)
        _need(args.prewarm or args.prewarm_wait is None, "--prewarm-wait requires --prewarm")
        special = (args.predict_from_tick, args.observe_at_tick, args.rewind_to_operation,
                   args.roguelike_context, args.mode_context, proof)
        if args.prewarm:
            _need(len(args.request) == 1 and not args.native_auto_deploy and all(value is None for value in special),
                  "Prewarm requires one ordinary strict replay")
            result = simulate_prewarmed(args.stage, args.request[0], args.output, **options,
                                        wait_seconds=30 if args.prewarm_wait is None else args.prewarm_wait)
        elif len(args.request) == 1:
            result = simulate(args.stage, _read(args.request[0], MAX_REQUEST_BYTES), args.output, **options,
                              native_auto_deploy=args.native_auto_deploy,
                              predict_tick=args.predict_from_tick, observe_tick=args.observe_at_tick,
                              checkpoint_proof=proof, rewind_operation=args.rewind_to_operation,
                              roguelike_context=_json(_read(args.roguelike_context, MAX_CONTEXT_BYTES)) if args.roguelike_context else None,
                              mode_context=_json(_read(args.mode_context, MAX_CONTEXT_BYTES)) if args.mode_context else None)
        else:
            _need(not args.native_auto_deploy and all(value is None for value in special),
                  "Multiple requests require ordinary strict replay mode")
            result = simulate_batch(args.stage, [_read(path, MAX_REQUEST_BYTES) for path in args.request], args.output, **options)
    except (NativeReplayError, ReplayInputError, ValueError, OSError, KeyError, RecursionError) as error:
        print(json.dumps({"status": "invalid", "completed": False, "battleStatsProduced": False,
                          "error": str(error)[:1000]}, ensure_ascii=False))
        return 2
    print(json.dumps({"status": result["status"], "completed": result["completed"],
                      "battleStatsProduced": result.get("battleStatsProduced", result["completed"]),
                      "report": str(args.output.resolve() / "result.json")}, ensure_ascii=False))
    return 0 if result["completed"] else 3


if __name__ == "__main__":
    raise SystemExit(main())
