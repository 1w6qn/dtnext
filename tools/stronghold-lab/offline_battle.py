
"""Pass the empty-board Regulation round 1 fixture into isolated native Unity."""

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
SCHEMA = "dtnext-offline-stronghold-input-v1"
ASSEMBLY = "cf7956bf88a61986859ef55c026d231713e2d12cf69ffd9a19779ab491cf76ff"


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
        content = stream.read(2 * 1024 * 1024 + 1)
    need(len(content) <= 2 * 1024 * 1024, "stage manifest exceeds 2 MiB")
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
        f"scenes/{base}/level_act3autochess_m01.ab",
        *(f"battle/prefabs/levelprefabs/{base}/level_act3autochess_m01_sub_{n:02}/"
          f"level_act3autochess_m01_sub_{n:02}.ab" for n in range(1, 4)),
    ]
    reference_names = {row["name"] for row in expected["abInfos"]}
    need(set(required).issubset(reference_names), "reference does not describe the V3_1 M01 resource set")
    missing = [name for name in required if not (root / name).is_file()]
    matched = all(expected.get(key) == staged.get(key)
                  for key in ("versionId", "manifestName", "manifestVersion"))
    return {"revisionMatched": matched, "missing": missing,
            "referenceVersionId": expected.get("versionId"), "stagedVersionId": staged.get("versionId"),
            "referenceManifestName": expected["manifestName"], "stagedManifestName": staged["manifestName"],
            "referenceListSha256": expected_hash, "stagedListSha256": staged_hash}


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
