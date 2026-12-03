"""Prepare native scene profiles and link their verified resources into idle V079 workers."""

import argparse
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
import hashlib
import importlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from mainline_inventory import load_inventory, normalized_fields, read_records

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "il2cpp-bridge" / "worker"))
from battle_scene_profile import build_battle_scene_profile, SCRIPT_BUNDLE_NAME
from bundle_codec import standardize_bundle
from local_resources import parse_hot_update, resource_name, verify_resource


STREAM = Path("worker_Data/StreamingAssets/AB/Windows")


def read(path):
    return json.loads(path.read_bytes())


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        tmp.write(data)
    Path(tmp.name).replace(path)


def write_json(path, value):
    write(path, json.dumps(value, ensure_ascii=False, indent=2).encode("utf-8"))


def candidate_stages(args):
    stages = {}

    def add(stage_id, level_id, battle_assets):
        if not isinstance(stage_id, str) or not re.fullmatch(r"[A-Za-z0-9_#-]{1,128}", stage_id):
            raise ValueError(f"Invalid stage ID: {stage_id!r}")
        if not isinstance(level_id, str) or not re.fullmatch(r"(?:[A-Za-z0-9_-]+/){1,8}level_[A-Za-z0-9_-]+", level_id):
            raise ValueError(f"Invalid LevelData ID for {stage_id}: {level_id!r}")
        row = stages.setdefault(stage_id, {"stageId": stage_id, "levelId": level_id})
        if row["levelId"].lower() != level_id.lower():
            raise ValueError(f"Conflicting LevelData IDs for {stage_id}: {row['levelId']} and {level_id}")
        if battle_assets:
            row["battleAssets"] = battle_assets

    def add_rows(rows, id_key, *, accept_map_id=False, battle_assets=()):
        for key, data in rows.items():
            row = normalized_fields(data)
            stage_id, level_id = row[id_key], row["levelId"]
            if key != stage_id and (not accept_map_id or key != row.get("mapId")):
                raise ValueError(f"Stage record {stage_id} does not match key {key}")
            add(stage_id, level_id, battle_assets)
            if key != stage_id:
                # Crisis V2 season map IDs (including rotations) share the
                # LevelData referenced by the native stage ID.
                add(key, level_id, battle_assets)

    if args.stage_table:
        for row in load_inventory(args.stage_table, args.zone_table, all_stages=args.all_stages):
            stages[row["stageId"]] = row
    if args.roguelike_topic_table:
        for topic_id, topic in read_records(args.roguelike_topic_table, "details").items():
            topic_root = "ui/rogueliketopic/topics/"
            add_rows(normalized_fields(topic)["stages"], "id", battle_assets=(
                topic_root + "rogue_battle_topic_holder", topic_root + topic_id + "/rogue_plugin",
            ))
    if args.climb_tower_table:
        add_rows(read_records(args.climb_tower_table, "levels"), "id", battle_assets=(
            "ui/legion/battle/legion_battle_ui_plugin",
        ))
    if args.matrix_inventory:
        for row in read(args.matrix_inventory)["stages"]:
            if not row["levelId"].lower().startswith("obt/recalrune/"):
                raise ValueError(f"Invalid holographic matrix level: {row['levelId']}")
            add(row["stageId"], row["levelId"], ())
    for source in args.crisis_season:
        season = read(source)
        if "info" in season:
            add_rows(season["info"]["mapStageDataMap"], "stageId", accept_map_id=True)
        else:
            data = season["data"]
            for group in data["seasonInfo"]:
                add_rows(group["stages"], "stageId")
            add_rows(data["trainingInfo"]["stages"], "stageId")
    return list(stages.values())


def prepare_bundle(job):
    name, sources, spec, cache, is_scene, scripts = job
    # Installation versions can differ. Only byte-identical V079 bundles can be reused.
    for source in sources:
        path = source / name
        if not path.is_file() or path.stat().st_size != spec["abSize"]:
            continue
        raw = path.read_bytes()
        if hashlib.md5(raw).hexdigest() != spec["md5"]:
            continue
        original = verify_resource(raw, spec, unpacked=True)
        packed, _ = standardize_bundle(raw)
        proof_path = None
        if is_scene:
            packed, proof = build_battle_scene_profile(
                packed, scripts.read_bytes(), profile="experimental-native-scene-v1",
                scene_bundle_name=name, script_bundle_name=SCRIPT_BUNDLE_NAME,
            )
            proof_path = Path("scene-profiles") / (digest(name.encode()) + ".json")
            write_json(cache / proof_path, proof)
        write(cache / STREAM / name, packed)
        return name, {"source": str(path), "sourceSha256": original["sourceSha256"],
                      "stagedSha256": digest(packed), "proof": proof_path and proof_path.as_posix()}
    return name, {"error": "No source matches the V079 size and MD5 for " + name}


def bundle_result(job):
    try:
        return prepare_bundle(job)
    except (ValueError, RuntimeError, OSError, ImportError) as error:
        return job[0], {"error": str(error)}


def closure(index, bundles):
    pending = [index]
    visited = set()
    while pending:
        current = pending.pop()
        if current not in visited:
            visited.add(current)
            pending.extend(bundles[current]["allDependencies"])
    return {resource_name(bundles[i]["name"]) for i in visited}


def link_file(source, target):
    target.parent.mkdir(parents=True, exist_ok=True)
    if target.exists():
        if not target.samefile(source) and digest(target.read_bytes()) != digest(source.read_bytes()):
            raise ValueError(f"Existing resource differs from prepared file: {target}")
    else:
        try:
            os.link(source, target)
        except PermissionError:
            # Managed Windows workspaces may allow a regular copy but deny hard links.
            write(target, source.read_bytes())


def install_worker_binary(worker, source, runner):
    if os.name != "nt":
        raise ValueError("Replacing a Windows worker requires Windows to apply its low-integrity label")
    from verify_native import low_integrity_temp

    runner._no_reparse(source)
    binary = source.read_bytes()
    if not binary.startswith(b"MZ"):
        raise ValueError(f"Expected a Windows worker executable: {source}")
    requested_sha = digest(binary)
    target = worker / "worker.exe"
    manifest_path = worker / "stage-manifest.json"
    original = manifest_path.read_bytes()
    manifest = json.loads(original)
    entries = [row for row in manifest["files"] if Path(row["destination"]).resolve() == target]
    if len(entries) != 1 or low_integrity_temp(target) is None:
        raise ValueError(f"Expected one low-integrity executable registered in {worker}")
    row = entries[0]
    current_sha = digest(target.read_bytes())
    # After an interrupted installation the new executable may already be in place.
    # The native verifier denies it until its matching manifest has been published.
    if current_sha not in (row["stagedSha256"], requested_sha):
        raise ValueError(f"Unexpected worker executable digest in {worker}")
    manifest["sourceTotalBytes"] += len(binary) - row["sourceBytes"]
    manifest["workerExeSource"] = str(source)
    row.update(source=str(source), sourceBytes=len(binary), stagedBytes=len(binary),
               sourceSha256=requested_sha, stagedSha256=requested_sha, changed=False)
    with tempfile.TemporaryDirectory(dir=worker, prefix="worker-update-") as scratch:
        scratch = Path(scratch)
        previous = scratch / "previous.exe"
        if current_sha != requested_sha:
            staged = scratch / "worker.exe"
            staged.write_bytes(binary)
            subprocess.run(["icacls", str(staged), "/setintegritylevel", "L"], check=True,
                           capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)
            if low_integrity_temp(staged) is None or digest(staged.read_bytes()) != requested_sha:
                raise ValueError(f"Worker copy failed its integrity or SHA256 check: {staged}")
            os.link(target, previous)
            os.replace(staged, target)
        try:
            # Native stages impose a byte limit on the complete resource manifest.
            write(manifest_path, json.dumps(manifest, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))
            runner._stage(worker)
        except Exception:
            if previous.exists():
                os.replace(previous, target)
            write(manifest_path, original)
            raise
    return requested_sha


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage-table", type=Path)
    parser.add_argument("--zone-table", type=Path)
    parser.add_argument("--all-stages", action="store_true",
                        help="Include activity, event and other non-mainline battle stages")
    parser.add_argument("--roguelike-topic-table", type=Path,
                        help="Decoded native roguelike_topic_table with topic stage mappings")
    parser.add_argument("--crisis-season", type=Path, action="append", default=[],
                        help="Crisis v1/v2 season response JSON with stage or map records (repeatable)")
    parser.add_argument("--climb-tower-table", type=Path,
                        help="Decoded native climb_tower_table with tower stage mappings")
    parser.add_argument("--matrix-inventory", type=Path,
                        help="battle-solver matrix-list JSON with holographic matrix stage mappings")
    parser.add_argument("--stage", action="append", help="Prepare only these exact stage IDs")
    parser.add_argument("--manifest-export", type=Path, required=True,
                        help="resource-manifest.json with its export result.json alongside")
    parser.add_argument("--scene-overrides", type=Path, required=True,
                        help="V079 BattleMiscData levelScenePairs JSON with levelId and sceneId per entry")
    parser.add_argument("--level-routes", type=Path,
                        help="Optional V079 native ResourceRouter TSV: level ID, success, data asset path")
    parser.add_argument("--source", type=Path, action="append", default=[],
                        help="Local raw AssetBundle root; each added file must have its full official V079 MD5")
    parser.add_argument("--template", type=Path, required=True, help="Existing V079 native worker")
    parser.add_argument("--worker", type=Path, action="append", required=True, help="Idle worker to extend")
    parser.add_argument("--worker-binary", type=Path, help="Install this Windows worker build into each idle slot")
    parser.add_argument("--output", type=Path, required=True, help="New shared cache on the workers' volume")
    parser.add_argument("--resume", action="store_true", help="Verify and reuse prepared bundles and retry missing files")
    parser.add_argument("--jobs", type=int, default=2)
    args = parser.parse_args()
    if bool(args.stage_table) != bool(args.zone_table) or (args.all_stages and not args.stage_table):
        parser.error("--stage-table and --zone-table must be supplied together for the ordinary stage inventory")
    stages = candidate_stages(args)
    if not stages:
        parser.error("Supply a stage table pair, a mode table, or a Crisis season")
    if args.stage:
        requested = set(args.stage)
        unknown = requested - {row["stageId"] for row in stages}
        if unknown:
            parser.error("Stage IDs outside the selected inventory: " + ", ".join(sorted(unknown)))
        stages = [row for row in stages if row["stageId"] in requested]
    runner = importlib.import_module("simulate-replay")
    template = args.template.resolve(strict=True)
    workers = [p.resolve(strict=True) for p in args.worker]
    cache = args.output.resolve()
    for root in {template, *workers}:
        runner._no_reparse(root)
        manifest, game = runner._stage(root)
        if manifest["localResources"]["manifestVersion"] != "V079":
            raise ValueError(f"Mainline scene preparation requires a V079 worker: {root}")
        if any(cache == reserved or reserved in cache.parents or cache in reserved.parents for reserved in (root, game)):
            raise ValueError("Shared output must be separate from the worker and installation")
        if not manifest.get("audioSettingsProfile", {}).get("targetDisableAudio"):
            raise ValueError(f"Worker requires disabled audio: {root}")
    cache.mkdir(parents=True, exist_ok=args.resume)
    index = parse_hot_update((template / STREAM / "hot_update_list.json").read_bytes())
    exported = read(args.manifest_export.parent / "result.json")
    data = args.manifest_export.read_bytes()
    if (index["indexSha256"] != runner.NATIVE_RELEASES["V079"]["index"]
            or exported["sourceIndexSha256"] != index["indexSha256"] or exported["manifestSha256"] != digest(data)):
        raise ValueError("Exported asset manifest must match the worker's V079 index")
    resource_manifest = json.loads(data)
    bundles = resource_manifest["bundles"]
    asset_indices = {row["assetName"]: row["bundleIndex"] for row in resource_manifest["assetToBundleList"]}
    existing = read(template / "scene-catalog.json")["byStage"]
    scene_proofs = {row["sceneKey"]: row for row in existing.values() if row.get("status") == "profiled"}
    existing_levels = {row["levelId"].lower(): row["sceneKey"] for row in existing.values() if row.get("status") == "profiled"}
    overrides = read(args.scene_overrides)
    overrides = {level.lower(): row for level, row in overrides.get("levelScenePairs", overrides).items()}
    routes = {}
    if args.level_routes:
        for line in args.level_routes.read_text(encoding="utf-8").splitlines():
            level_id, success, path = line.split("\t", 2)
            if success != "true":
                continue
            key = level_id.lower()
            path = path.lower()
            if not path.startswith("gamedata/levels/") or routes.setdefault(key, path) != path:
                raise ValueError(f"Invalid or conflicting native LevelData route for {level_id}")
    planned, skipped, deps, bundle_deps = {}, {}, {}, {}
    for row in stages:
        sid, level = row["stageId"], row["levelId"]
        level_lower = level.lower()
        override = overrides.get(level_lower)
        # LevelUtils uses LevelScenePair.levelId for the TextAsset, then restores
        # the requested level ID on LevelData. Rendering uses sceneId independently.
        if isinstance(override, dict):
            scene = (override.get("sceneId") or level).lower()
            data_level = override.get("levelId") or level
        else:
            scene = (override or level).lower()
            data_level = level
        level_key = routes.get(level_lower, "gamedata/levels/" + data_level.lower())
        key = existing_levels.get(level_lower) or f"scenes/{scene}/{scene.rsplit('/', 1)[-1]}"
        if key not in asset_indices or level_key not in asset_indices:
            skipped[sid] = "Level or scene is absent from the V079 manifest"
            continue
        mode_assets = row.get("battleAssets", ())
        missing_assets = [asset for asset in mode_assets if asset not in asset_indices]
        if missing_assets:
            skipped[sid] = "Mode assets absent from the V079 manifest: " + ", ".join(missing_assets)
            continue
        i = asset_indices[key]
        name = resource_name(bundles[i]["name"])
        if name != key + ".ab":
            raise ValueError(f"Scene key and bundle identity differ: {key}")
        planned[sid] = {"stageId": sid, "levelId": level, "sceneKey": key, "sceneName": key.rsplit("/", 1)[-1],
                        "bundleName": name, "bundleIndex": i}
        # Shared scenes do not imply shared LevelData or mode assets.
        roots = [i, *(asset_indices[asset] for asset in (level_key, *mode_assets))]
        deps[sid] = set()
        for bundle_index in roots:
            if bundle_index not in bundle_deps:
                bundle_deps[bundle_index] = closure(bundle_index, bundles)
            deps[sid].update(bundle_deps[bundle_index])

    all_files = set().union(*deps.values()) if deps else set()
    new_scene_names = {r["bundleName"] for r in planned.values() if r["sceneKey"] not in scene_proofs}
    to_prepare = {name for name in all_files if not (template / STREAM / name).is_file()} | new_scene_names
    results = {}
    if args.resume and (cache / "resources.json").is_file():
        for name, record in read(cache / "resources.json").items():
            if name not in all_files or "error" in record or (name in new_scene_names and not record.get("proof")):
                continue
            raw = Path(record["source"]).read_bytes()
            verify_resource(raw, index["entries"][name], unpacked=True)
            if digest(raw) != record["sourceSha256"] or digest((cache / STREAM / name).read_bytes()) != record["stagedSha256"]:
                raise ValueError(f"Shared resource changed: {name}")
            if record.get("proof"):
                proof = read(cache / record["proof"])
                if proof["outputSha256"] != record["stagedSha256"] or proof["sceneBundleName"] != name:
                    raise ValueError(f"Shared scene profile changed: {name}")
            results[name] = record
    jobs = [(n, args.source, index["entries"][n], cache, n in new_scene_names, template / STREAM / SCRIPT_BUNDLE_NAME)
            for n in sorted(to_prepare - results.keys())]
    with ProcessPoolExecutor(max_workers=max(1, min(args.jobs, 8))) as pool:
        results.update(pool.map(bundle_result, jobs))
    failures = {name: row["error"] for name, row in results.items() if "error" in row}
    write_json(cache / "resources.json", results)
    ready = {}
    for sid, row in planned.items():
        name, key = row["bundleName"], row["sceneKey"]
        missing = deps[sid].intersection(failures)
        if missing:
            skipped[sid] = "; ".join(failures[n] for n in sorted(missing))
            continue
        prior = scene_proofs.get(key)
        proof = {"evidence": prior["evidence"], "outputSha256": prior["outputSha256"]} if prior else {
            "evidence": results[name]["proof"], "outputSha256": results[name]["stagedSha256"],
        }
        ready[sid] = dict(row, status="profiled", **proof)
    selected = set().union(*(deps[sid] for sid in ready)) if ready else set()
    binary_hash = None
    for worker in workers:
        catalog = read(worker / "scene-catalog.json")
        for name in sorted(selected):
            source = cache if name in results else template
            link_file(source / STREAM / name, worker / STREAM / name)
        for row in ready.values():
            source = template if row["sceneKey"] in scene_proofs else cache
            link_file(source / row["evidence"], worker / row["evidence"])
        catalog["byStage"].update(ready)
        by_bundle = {row["bundleName"]: row["status"] for row in catalog["byStage"].values()}
        catalog["counts"] = dict(Counter(by_bundle.values()))
        catalog["missingScenes"] = [row for row in catalog["missingScenes"] if row["stageId"] not in ready]
        write_json(worker / "scene-catalog.json", catalog)
        if args.worker_binary is not None:
            binary_hash = install_worker_binary(worker, args.worker_binary.resolve(strict=True), runner)
    report = {"workerCount": len(workers), "mainlineStages": len(stages), "ready": len(ready), "skipped": skipped,
              "addedBundles": len(results) - len(failures), "bundleErrors": failures, "workers": [str(w) for w in workers]}
    if binary_hash:
        report["workerBinarySha256"] = binary_hash
    write_json(cache / "report.json", report)
    print(json.dumps({k: report[k] for k in ("workerCount", "mainlineStages", "ready", "addedBundles")}), flush=True)


if __name__ == "__main__":
    main()
