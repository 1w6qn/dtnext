
"""Run isolated native Unity checks for Regulation and its teaching battle."""

import base64
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import tempfile

from train import digest, write_once
from wave_eval import connect, enter_battle, source_receipts

BRIDGE = Path(__file__).resolve().parents[1] / "il2cpp-bridge"
TASK = BRIDGE / "lua" / "worker" / "stronghold_offline_input.lua"
M01_TASK = TASK.with_name("stronghold_m01_scene_probe.lua")
PRESENTATION = TASK.with_name("presentation.lua")
SCHEMA = "dtnext-offline-stronghold-input-v1"
M01_SCHEMA = "stronghold-m01-bootstrap-v1"
ASSEMBLY = "cf7956bf88a61986859ef55c026d231713e2d12cf69ffd9a19779ab491cf76ff"
MAX_STAGE_MANIFEST_BYTES = 8 * 1024 * 1024
M01_RESOURCE_INDEX_SHA256 = "f5d0009a16adadf90d27e6a211af5716ae34c7eea982ce6dfc23dbaf9cc6103d"
RESOURCE_FAILURES = ("can not load assetbundle:", "failed to read data for the assetbundle",
                     "; failed to load asset:", "[objectpool] failed to create new object:")
MAX_SCENE_INPUT_BYTES = 256 * 1024


def need(condition, message):
    if not condition:
        raise ValueError(message)


def native_runner():
    spec = importlib.util.spec_from_file_location("dtnext_isolated_unity_probe", BRIDGE / "worker" / "run-probe.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.run


def verify_stage(stage, output):
    manifest_path = stage / "stage-manifest.json"
    with manifest_path.open("rb") as stream:
        content = stream.read(MAX_STAGE_MANIFEST_BYTES + 1)
    need(len(content) <= MAX_STAGE_MANIFEST_BYTES, "stage manifest exceeds 8 MiB")
    manifest = json.loads(content.decode("utf-8-sig"))
    source = Path(manifest["gameDir"]).resolve(strict=True)
    need(manifest.get("schemaVersion") == 1 and manifest.get("engineReady") is False
         and Path(manifest["output"]).resolve(strict=True) == stage
         and stage != source and stage not in source.parents and source not in stage.parents,
         "expected an isolated staged worker, not the installed client")
    need(source != output and source not in output.parents and stage not in output.parents,
         "output must be separate from the installed client and worker stage")
    need(digest(stage / "GameAssembly.dll") == ASSEMBLY, "unsupported worker GameAssembly")
    return hashlib.sha256(content).hexdigest()


def audit_resources(stage, reference):
    """Compare resource revision and presence of the fixed M01 scene dependencies."""
    root = stage / "worker_Data" / "StreamingAssets" / "AB" / "Windows"

    def index(path):
        with path.open("rb") as stream:
            raw = stream.read(16 * 1024 * 1024 + 1)
        need(len(raw) <= 16 * 1024 * 1024, "hot update list exceeds 16 MiB")
        value = json.loads(raw.decode("utf-8-sig"))
        name = value.get("manifestName")
        need(isinstance(name, str) and re.fullmatch("[a-f0-9]{32}\\.idx", name),
             "invalid Windows manifest name")
        return value, hashlib.sha256(raw).hexdigest()

    expected, expected_hash = index(reference)
    staged, staged_hash = index(root / "hot_update_list.json")
    base = "activities/act3autochess/level_act3autochess_m01"
    required = [
        expected["manifestName"],
        "activity/[uc]act3autochess.ab",
        "battle/prefabs/[uc]skills.ab",
        f"scenes/{base}/level_act3autochess_m01.ab",
        *(f"battle/prefabs/levelprefabs/{base}/level_act3autochess_m01_sub_{n:02}/"
          f"level_act3autochess_m01_sub_{n:02}.ab" for n in range(1, 4)),
    ]
    reference_names = {row["name"] for row in expected["abInfos"]}
    need(set(required).issubset(reference_names), "reference does not describe the V3_1 M01 resource set")
    missing = [name for name in required if not (root / name).is_file()]
    matched = expected_hash == staged_hash
    return {"revisionMatched": matched, "missing": missing,
            "referenceVersionId": expected.get("versionId"), "stagedVersionId": staged.get("versionId"),
            "referenceManifestName": expected["manifestName"], "stagedManifestName": staged["manifestName"],
            "referenceListSha256": expected_hash, "stagedListSha256": staged_hash}


def regulation_snapshot(path, *, run_battle):
    with path.open("rb") as stream:
        raw = stream.read(MAX_SCENE_INPUT_BYTES + 1)
    need(0 < len(raw) <= MAX_SCENE_INPUT_BYTES, "invalid Regulation scene input size")
    value = json.loads(raw.decode("utf-8-sig"))
    bodies = ("allStateSync", "sceneStatus", "prepareStatus") if run_battle else ("allStateSync", "sceneStatus")
    need(isinstance(value, dict) and {"sceneId", *bodies} <= set(value) <= {"sceneId", *bodies, "prepareStatus"},
         "Regulation scene input requires sceneId and the same scene's 300 and 302 message bodies")
    need(isinstance(value["sceneId"], str) and re.fullmatch(r"[A-Za-z0-9_-]{1,128}", value["sceneId"]),
         "invalid Regulation scene ID")
    for name in bodies:
        encoded = value[name]
        need(isinstance(encoded, str) and encoded.isascii() and bool(base64.b64decode(encoded, validate=True)),
             f"{name} must contain an explicit Base64 message body")
    return value, hashlib.sha256(raw).hexdigest()


def probe_m01_scene(stage, output, *, training=True, run_battle=False, resource_index=None, snapshot=None):
    need(snapshot is None or not training, "Regulation scene input requires regulation mode")
    need(not run_battle or training or snapshot is not None, "Regulation self battle requires a scene snapshot")
    stage, output = stage.resolve(strict=True), output.resolve()
    need(not output.exists(), "output already exists")
    manifest_hash = verify_stage(stage, output)
    index = stage / "worker_Data" / "StreamingAssets" / "AB" / "Windows" / "hot_update_list.json"
    resources = audit_resources(stage, resource_index or index)
    mode = "training" if training else "regulation"
    result = {"schema": M01_SCHEMA, "status": "blocked", "mode": mode, "sceneReady": False,
              "battleStatsProduced": False, "stageManifestSha256": manifest_hash, "resourceAudit": resources}
    scene_input = None
    if snapshot is not None:
        scene_input, result["sceneInputSha256"] = regulation_snapshot(snapshot, run_battle=run_battle)
    if not resources["revisionMatched"] or resources["stagedListSha256"] != M01_RESOURCE_INDEX_SHA256:
        result["blockedAt"] = "resource-revision-mismatch"
    elif resources["missing"]:
        result["blockedAt"] = "missing-core-assets"
    elif not training and not scene_input:
        result["blockedAt"] = "regulation-scene-data-required"
    else:
        run_dir = Path(tempfile.mkdtemp(prefix="stronghold-m01-", dir=output.parent))
        task = run_dir / "task.lua"
        script = f"local workerStrongholdProbeMode='{mode}'\n".encode()
        if run_battle:
            script += (b"local workerStrongholdRunBattle=true\nlocal workerPresentation=(function()\n"
                       + PRESENTATION.read_bytes() + b"\nend)()\n")
        if scene_input:
            bindings = [("SceneId", "sceneId"), ("AllStateSync", "allStateSync"), ("SceneStatus", "sceneStatus")]
            if run_battle:
                bindings.append(("PrepareStatus", "prepareStatus"))
            for name, key in bindings:
                script += f"local workerStronghold{name}={json.dumps(scene_input[key])}\n".encode("ascii")
        task.write_bytes(script + M01_TASK.read_bytes())
        diagnostic = run_dir / "unity"
        native = native_runner()(stage, diagnostic, task, 65 if run_battle else 40, False, True,
                                 resource_failure_tokens=RESOURCE_FAILURES)
        report = native.get("nativeReport") or {}
        details = report.get("details") or {}
        rows = details.get("results") or []
        ready = (native["status"] == "probe-passed" and report.get("blockedNetworkCalls") == 0
                 and isinstance(rows, list) and rows and rows[0] == M01_SCHEMA
                 and (training or "regulationSnapshotConsumed=true" in rows)
                 and "sceneReady=true" in rows and "battleStatsProduced=false" in rows)
        result.update(diagnostic=str(diagnostic / "result.json"), observations=rows)
        if ready:
            result.update(status="scene-ready", sceneReady=True)
            if run_battle:
                receipt = next((row.removeprefix("selfBattle=") for row in rows if row.startswith("selfBattle=")), None)
                if receipt is None:
                    result.update(status="blocked", blockedAt="native-self-battle-not-finished")
                else:
                    result.update(status="self-battle-completed", selfBattle=json.loads(receipt))
        elif native.get("resourceFailure") is not None:
            result.update(blockedAt="missing-native-resource", detail=native["resourceFailure"]["details"])
        else:
            result["blockedAt"] = "native-self-battle-not-finished" if run_battle else "native-scene-not-ready"
    write_once(output, result)
    return {key: result[key] for key in ("status", "mode", "sceneReady", "battleStatsProduced",
                                        "selfBattle", "blockedAt")
            if key in result}


def native_spawns(plan, route_count):
    groups = plan.split(";")
    need(1 <= len(groups) <= 32, "invalid native action list")
    spawns = []
    for index, raw in enumerate(groups):
        action, key, count, route, delay, interval = raw.split(",")
        count, route = int(count), int(route)
        delay, interval = float(delay), float(interval)
        need(int(action) == index and re.fullmatch(r"enemy_[a-zA-Z0-9_]{1,80}", key) is not None
             and 1 <= count <= 32 and 0 <= route < route_count
             and 0 <= delay <= 180 and 0 <= interval <= 180, "invalid native action fields")
        for nth in range(count):
            spawns.append((len(spawns) + 1, key, route, delay + nth * interval))
    return spawns


def probe(stage, env, package, wave_dir, seed, output, timeout=20, resource_index=None):
    need(type(seed) is int and 0 <= seed < 2**64, "seed must be an unsigned 64-bit integer")
    stage, output = stage.resolve(strict=True), output.resolve()
    need(not output.exists(), "output already exists")
    manifest_hash = verify_stage(stage, output)
    resources = audit_resources(stage, resource_index) if resource_index is not None else None
    source = source_receipts(wave_dir)[0]
    wave = (wave_dir / source["name"]).read_bytes()
    need(hashlib.sha256(wave).hexdigest() == source["sha256"] and b"]====]" not in wave,
         "wave bytes changed or cannot be embedded")
    with connect(env, package, wave_dir) as (call, _):
        battle = enter_battle(call, call("reset", seed=seed))
        need(battle["round"] == 1 and not battle["roster"] and not battle["equipment"],
             "expected empty first round")
    expected = [(e["id"], e["enemyKey"], e["routeIndex"], e["spawnSeconds"]) for e in battle["spawns"]]

    # Use a private run directory; reports never share a name with caller-controlled artifacts.
    run_dir = Path(tempfile.mkdtemp(prefix="stronghold-offline-", dir=output.parent))
    task = run_dir / "task.lua"
    body = TASK.read_bytes()
    task.write_bytes(b"local waveJson=[====[" + wave + b"]====]\n" + body)
    native = native_runner()(stage, run_dir / "unity", task, timeout, False, True)
    result = {"schema": SCHEMA, "status": "blocked", "source": "offline-unity-autochess",
              "trainingReady": False, "battleStatsProduced": False, "reportBattleCalled": False,
              "battleKey": battle["battleKey"], "round": battle["round"], "initialLife": battle["life"],
              "fixture": source, "stageManifestSha256": manifest_hash, "gameAssemblySha256": ASSEMBLY,
              "taskSha256": hashlib.sha256(body).hexdigest(),
              "diagnostic": str(run_dir / "unity" / "result.json"), "resourceAudit": resources}
    if native.get("status") == "probe-passed":
        try:
            details = native["nativeReport"]["details"]["results"]
            need(isinstance(details, list) and len(details) == 5 and details[0] == SCHEMA,
                 "unexpected native input receipt")
            _, reason, detail, count, plan = details
            route_count = int(count)
            actual = native_spawns(plan, route_count)
            need(route_count == len(battle["routes"]) and len(actual) == len(expected)
                 and all(a[:3] == b[:3] and abs(a[3] - b[3]) <= 0.00001
                         for a, b in zip(actual, expected, strict=True)),
                 "native fixture and Rust lab spawn plan differ")
            result.update(fixtureInputMatched=True, nativeDecodedSpawnCount=len(actual), nativeRouteCount=route_count,
                          blockedAt=reason, detail=detail)
        except (ValueError, KeyError, TypeError, AttributeError) as error:
            result.update(fixtureInputMatched=False, blockedAt="native-receipt-mismatch", detail=str(error)[:300])
    else:
        result.update(fixtureInputMatched=False, blockedAt="offline-worker-failed",
                      workerExitCode=native.get("exitCode"))
    write_once(output, result)
    summary = {key: result[key] for key in ("status", "blockedAt", "fixtureInputMatched", "trainingReady")}
    if resources is not None:
        summary.update(resourceRevisionMatched=resources["revisionMatched"], missingCoreAssets=len(resources["missing"]))
    return summary
