"""Export the real, decoded local manifest with an owned Null-graphics worker.

Requires a stage produced by --local-resources. The official manifest converter
runs in the isolated worker, not in a replacement Python decoder. No battle,
official Lua entry, account config, SDK initializer or GameFlow is executed.
The result can be fed to select-resources.py to prepare an explicit bundle list.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import stat


MAX_MANIFEST_BYTES = 64 * 1024 * 1024  # Actual decoded manifest: 27,134,716 B.
MAX_STAGE_MANIFEST_BYTES = 4 * 1024 * 1024


def _module(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


RUNNER = _module("worker_resource_export_runner", "run-probe.py")


def _no_reparse(path):
    for part in (path, *path.parents):
        if part.exists() or part.is_symlink():
            attributes = part.lstat()
            if stat.S_ISLNK(attributes.st_mode) or getattr(attributes, "st_file_attributes", 0) & 0x400:
                raise ValueError(f"Reparse points are not allowed: {part}")


def lua_string(value):
    # Decimal byte escapes work in Lua 5.3, including quotes, brackets and UTF8;
    # JSON's Unicode escapes and naive long-string delimiters are unsuitable.
    return '"' + "".join(f"\\{byte:03d}" for byte in value.encode("utf8")) + '"'


def make_script(destination):
    probe = Path(__file__).parent.parent / "lua/worker/resource_probe.lua"
    source = probe.read_text("utf8")
    marker = "return 'local-resource-probe-v1'"
    if source.count(marker) != 1:
        raise ValueError("Resource probe export anchor changed")
    source = source.split(marker)[0]
    return source + "\nlocal exportPath=" + lua_string(destination.as_posix()) + "\n" + """
local json=CS.Newtonsoft.Json.JsonConvert.SerializeObject(manifest)
assert(type(json)=='string' and #json>0 and #json<=64*1024*1024,'decoded manifest exceeds export limit')
local stream=assert(io.open(exportPath..'.partial','wb'))
assert(stream:write(json));assert(stream:close())
assert(os.rename(exportPath..'.partial',exportPath))
return 'local-resource-export-v1','bundleCount='..bundles.Count,
 'assetCount='..assets.Count,'manifestBytes='..#json,'battleStatsProduced=false'
"""


def export(stage, output, timeout=20):
    stage, output = Path(stage).absolute(), Path(output).absolute()
    for path in (stage, output):
        _no_reparse(path)
    stage = stage.resolve(strict=True)
    path = stage / "stage-manifest.json"
    _no_reparse(path)
    if not 0 < path.stat().st_size <= MAX_STAGE_MANIFEST_BYTES:
        raise ValueError("Stage manifest exceeds export bounds")
    stage_manifest = json.loads(path.read_text("utf-8-sig"))
    source = Path(stage_manifest["gameDir"]).resolve(strict=True)
    if (stage_manifest.get("schemaVersion") != 1 or stage_manifest.get("engineReady") is not False
            or Path(stage_manifest["output"]).resolve(strict=True) != stage
            or not isinstance(stage_manifest.get("localResources"), dict)):
        raise ValueError("An explicit --local-resources isolated stage is required")
    output = output.resolve(strict=False)
    if stage == source or source in stage.parents or output == source or source in output.parents:
        raise ValueError("Export must not execute or write into the installed client")
    if output == stage or output in stage.parents or stage in output.parents:
        raise ValueError("Export output must be separate from the staged worker")
    if output.exists():
        raise ValueError("Export output directory must not already exist")
    if type(timeout) is not int or not 2 <= timeout <= 120:
        raise ValueError("Timeout must be 2 to 120 seconds")
    output.mkdir(parents=True)
    _no_reparse(output)
    destination = output / "resource-manifest.json"
    script = output / "export-probe.lua"
    script.write_text(make_script(destination), encoding="utf8", newline="\n")
    result = RUNNER.run(stage, output / "probe", script, timeout, False, True)
    if result["status"] != "probe-passed":
        raise ValueError("Native manifest export blocked; inspect the retained probe/result.json")
    if not destination.is_file() or not 0 < destination.stat().st_size <= MAX_MANIFEST_BYTES:
        raise ValueError("Native export did not produce a bounded manifest")
    _no_reparse(destination)
    data = destination.read_bytes()
    manifest = json.loads(data.decode("utf8"))
    if (not isinstance(manifest, dict) or not isinstance(manifest.get("bundles"), list)
            or not 0 < len(manifest["bundles"]) <= 32768
            or not isinstance(manifest.get("assetToBundleList"), list)
            or not 0 < len(manifest["assetToBundleList"]) <= 262144):
        raise ValueError("Native export has invalid bundle/asset collections")
    values = result.get("nativeReport", {}).get("details", {}).get("results", [])
    if (not values or values[0] != "local-resource-export-v1"
            or f"bundleCount={len(manifest['bundles'])}" not in values
            or f"assetCount={len(manifest['assetToBundleList'])}" not in values
            or f"manifestBytes={len(data)}" not in values):
        raise ValueError("Export contents disagree with the real native probe")
    summary = {"schemaVersion": 1, "status": "exported-local-manifest",
               "engineReady": False, "battleStatsProduced": False,
               "stage": str(stage), "manifest": str(destination),
               "manifestBytes": len(data), "manifestSha256": hashlib.sha256(data).hexdigest(),
               "bundleCount": len(manifest["bundles"]), "assetCount": len(manifest["assetToBundleList"]),
               "streamingVersionId": stage_manifest["localResources"]["streamingVersionId"],
               "sourceIndexSha256": stage_manifest["localResources"]["indexSha256"],
               "probeReport": str(output / "probe/result.json")}
    (output / "result.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf8")
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--timeout", type=int, default=20)
    args = parser.parse_args()
    try:
        result = export(args.stage, args.output, args.timeout)
    except (OSError, ValueError, KeyError, RecursionError) as error:
        print(json.dumps({"status": "blocked", "engineReady": False, "error": str(error)}))
        return 1
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
