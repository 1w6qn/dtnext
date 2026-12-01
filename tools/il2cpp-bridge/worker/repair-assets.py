"""Clone an isolated replay worker and repair verified missing local AssetBundles."""
from __future__ import annotations

import argparse
import hashlib
import importlib
import json
from pathlib import Path
import shutil
import stat
import subprocess
import sys

from bundle_codec import standardize_bundle
from local_resources import parse_hot_update, resource_name, verify_resource, MAX_INDEX_BYTES, MAX_RESOURCE_BYTES

STREAM = Path("worker_Data/StreamingAssets/AB/Windows")
MAX_ADDITIONS = 64
MAX_ADDED_BYTES = 256 * 1024 * 1024
MARKER = "Unable to open archive file: "


def need(condition, message):
    if not condition:
        raise ValueError(message)


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


def missing_assets(lines, original):
    prefix = (original / STREAM).as_posix().rstrip("/") + "/"
    found = set()
    for line in lines:
        candidate = line.removeprefix(MARKER).strip().replace("\\", "/")
        if line.startswith(MARKER) and candidate.casefold().startswith(prefix.casefold()):
            try:
                name = resource_name(candidate[len(prefix):])
            except ValueError:
                continue
            if name.endswith(".ab"):
                found.add(name)
    return found


def stage_tree_safe(root):
    for path in root.rglob("*"):
        info = path.lstat()
        need(not stat.S_ISLNK(info.st_mode) and not getattr(info, "st_file_attributes", 0) & 0x400,
             f"Stage contains a reparse point: {path}")
        need(path.is_file() or path.is_dir(), f"Stage contains an unsupported filesystem item: {path}")


def repair(input_stage, output, reports, resources=None, *, inspect=False):
    runner = importlib.import_module("simulate-replay")
    runner._no_reparse(input_stage.absolute())
    original = input_stage.resolve(strict=True)
    manifest, installed = runner._stage(original)
    index = parse_hot_update(runner._read(original / STREAM / "hot_update_list.json", MAX_INDEX_BYTES))
    evidence = manifest["localResources"]
    need(index["indexSha256"] == evidence["indexSha256"], "Staged resource index hash does not match manifest")
    names = set()
    for report in reports:
        runner._no_reparse(report.absolute())
        info = report.stat()
        need(stat.S_ISREG(info.st_mode) and 0 < info.st_size <= runner.RUNNER.MAX_UNITY_LOG,
             "Repair requires a retained Unity log within the worker diagnostic size limit")
        with report.open(encoding="utf-8", errors="replace") as stream:
            names.update(missing_assets(stream, original))
    need(0 < len(names) <= MAX_ADDITIONS, f"Found {len(names)} missing bundles; expected 1..{MAX_ADDITIONS}")
    need(not (names - set(index["entries"])),
         "Worker requested unindexed assets: " + ", ".join(sorted(names - set(index["entries"]))))
    source = resources or installed / "Arknights_Data/StreamingAssets/AB/Windows"
    source = source.absolute()
    runner._no_reparse(source)
    source = source.resolve(strict=True)
    need(sha(runner._read(source / "hot_update_list.json", MAX_INDEX_BYTES)) == index["indexSha256"],
         "Local source has a different resource index; use resources for the exact same build")
    packed_files = []
    total = 0
    for name in sorted(names):
        original_file = original / STREAM / name
        need(not original_file.exists(), f"Existing staged bundle cannot be overwritten: {name}")
        original_source = source / name
        data = runner._read(original_source, min(MAX_ADDED_BYTES - total, MAX_RESOURCE_BYTES))
        info = verify_resource(data, index["entries"][name], unpacked=evidence.get("unpackedResources", False))
        packed, codec = standardize_bundle(data)
        total += max(len(data), len(packed))
        need(total <= MAX_ADDED_BYTES, "Verified bundle additions exceed 256 MiB")
        packed_files.append((name, original_source, packed, dict(info, containerTransform=codec)))
    report = {"bundles": sorted(names), "verifiedBytes": total, "resourceIndexSha256": index["indexSha256"]}
    if inspect:
        return dict(report, status="inspected")

    need(output is not None, "--output is required to create the new staging directory")
    runner._no_reparse(output.absolute())
    destination = output.resolve()
    for forbidden in (original, installed, source):
        need(destination != forbidden and destination not in forbidden.parents and forbidden not in destination.parents,
             "Output must be separate from the input worker, client installation and resource source")
    need(not destination.exists(), "Output directory already exists")
    stage_tree_safe(original)
    paths = [Path(row["destination"]).resolve().relative_to(original) for row in manifest["files"]]
    shutil.copytree(original, destination)
    if sys.platform == "win32":
        # Ensure cloning does not drop or weaken the low-integrity executable label.
        subprocess.run(["icacls", str(destination / "worker.exe"), "/setintegritylevel", "L"],
                       check=True, capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)
    manifest["output"] = str(destination)
    for row, relative in zip(manifest["files"], paths):
        row["destination"] = str(destination / relative)
    for name, original_source, packed, info in packed_files:
        target = destination / STREAM / name
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as dst:
            dst.write(packed)
        manifest["files"].append({"source": str(original_source), "destination": str(target),
                                  "sourceSha256": info["sourceSha256"], "stagedSha256": sha(packed),
                                  "sourceBytes": info["sourceBytes"], "stagedBytes": len(packed), "changed": True})
        evidence["files"].append(info)
    evidence["selectedBundleCount"] += len(packed_files)
    evidence["standardizedBundleCount"] += len(packed_files)
    evidence["repairSourceSelectionSha256"] = evidence.get("selectionSha256")
    evidence["selectionSha256"] = sha(json.dumps(sorted(item["name"] for item in evidence["files"]),
                                                 separators=(",", ":")).encode("utf-8"))
    manifest["sourceFileCount"] = len(manifest["files"])
    manifest["sourceTotalBytes"] = sum(row["sourceBytes"] for row in manifest["files"])
    temporary = destination / "stage-manifest.repaired.json"
    with temporary.open("x", encoding="utf-8", newline="\n") as dst:
        json.dump(manifest, dst, ensure_ascii=False, separators=(",", ":"))
    temporary.replace(destination / "stage-manifest.json")
    runner._stage(destination)
    return dict(report, status="staged", output=str(destination))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", type=Path, required=True)
    parser.add_argument("--unity-log", type=Path, action="append", required=True)
    parser.add_argument("--resource-root", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--inspect", action="store_true")
    args = parser.parse_args()
    try:
        result = repair(args.stage, args.output, args.unity_log, args.resource_root, inspect=args.inspect)
    except (OSError, subprocess.CalledProcessError, KeyError, ValueError, TypeError, RuntimeError) as error:
        print(json.dumps({"status": "blocked", "error": str(error)}, ensure_ascii=False))
        return 2
    print(json.dumps(result, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
