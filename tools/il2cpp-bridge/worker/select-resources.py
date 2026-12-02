#!/usr/bin/env python3
"""Select explicit local bundle names from an exported resource manifest.

Offline only: no Unity/native execution, decryption, network or stage mutation.
The manifest's literal asset keys select roots; integer allDependencies indexes
select their transitive closure. Filenames are validated against the explicit
hot_update_list with local_resources. Asset keys are not filesystem paths:
real manifests contain trailing spaces/dots, which are preserved, never fixed.
"""
from __future__ import annotations

import argparse
from bisect import bisect_left
import hashlib
import json
import math
from pathlib import Path
import sys
from typing import Any

from local_resources import (
    LocalResourceError, MAX_INDEX_BYTES, MAX_INDEX_ROWS,
    MAX_SELECTION_BYTES, MAX_SELECTION_FILES,
    parse_bundle_selection, parse_hot_update, resource_name,
)


# Observed export: 27,134,716 bytes, 13,596 bundles, 132,134 assets,
# 81,782 dependency indexes. These bounds leave finite headroom.
MAX_MANIFEST_BYTES = 64 * 1024 * 1024
MAX_BUNDLES = MAX_INDEX_ROWS
MAX_ASSETS = 262144
MAX_DEPENDENCY_INDEXES = 524288
MAX_SELECTORS = 256
MAX_KEY_BYTES = 512
MAX_JSON_DEPTH = 64


class SelectionError(ValueError):
    pass


def _ensure(condition: bool, message: str) -> None:
    if not condition:
        raise SelectionError(message)


def _json(data: bytes, limit: int, label: str):
    _ensure(isinstance(data, bytes) and 0 < len(data) <= limit,
            f"{label} must be nonempty immutable bytes within the {limit}-byte limit")
    try:
        text = data.decode("utf-8-sig", errors="strict")
        depth, quoted, escaped = 0, False, False
        for char in text:
            if quoted:
                if escaped:
                    escaped = False
                elif char == "\\":
                    escaped = True
                elif char == '"':
                    quoted = False
            elif char == '"':
                quoted = True
            elif char in "[{":
                depth += 1
                _ensure(depth <= MAX_JSON_DEPTH, f"{label} exceeds the JSON nesting limit")
            elif char in "]}":
                depth -= 1

        def pairs(items):
            result = {}
            for key, value in items:
                _ensure(key not in result, f"{label} has duplicate JSON keys: {key}")
                result[key] = value
            return result

        def constant(value):
            raise SelectionError(f"{label} contains a non-finite JSON constant: {value}")

        def number(value):
            parsed = float(value)
            _ensure(math.isfinite(parsed), f"{label} contains a non-finite JSON number")
            return parsed

        return json.loads(text, object_pairs_hook=pairs, parse_constant=constant, parse_float=number)
    except SelectionError:
        raise
    except (UnicodeError, ValueError, RecursionError) as error:
        raise SelectionError(f"Cannot read {label}: {error}") from error


def _key(value: Any, *, prefix: bool = False) -> str:
    _ensure(isinstance(value, str) and 0 < len(value) <= MAX_KEY_BYTES and value.isascii(),
            "Asset keys/prefixes must be nonempty ASCII strings of at most 512 bytes")
    _ensure(not any(ord(char) < 32 or ord(char) == 127 or char in '\\:<>"|?*' for char in value),
            "Asset key/prefix contains an unsupported character")
    body = value[:-1] if prefix and value.endswith("/") else value
    _ensure(bool(body) and all(part and part not in (".", "..") for part in body.split("/")),
            "Asset key/prefix must be a literal relative resource key")
    return value


def _selectors(values, label: str, *, prefix: bool = False) -> list[str]:
    _ensure(type(values) is list and len(values) <= MAX_SELECTORS,
            f"{label} must be a list of at most {MAX_SELECTORS} explicit selectors")
    result, folded = [], set()
    for value in values:
        key = _key(value, prefix=prefix)
        _ensure(key.casefold() not in folded, f"Duplicate {label} selector: {key!r}")
        folded.add(key.casefold())
        result.append(key)
    return result


def select_bundles(manifest_bytes: bytes, hot_update_bytes: bytes,
                   prefixes: list[str], assets: list[str], *, silent_battle: bool = False) -> tuple[list[str], dict[str, Any]]:
    """Return sorted explicit names and evidence; never read or write a file.

    All rows, including unselected rows, are checked before graph traversal.
    Names and selectors are literal/case-sensitive; no hash suffix is guessed.
    Cyclic edges are valid, repeated dependency indexes in one row are not.
    """
    prefixes = _selectors(prefixes, "prefix", prefix=True)
    assets = _selectors(assets, "asset")
    _ensure(bool(prefixes or assets), "Supply at least one explicit prefix or exact asset")
    manifest = _json(manifest_bytes, MAX_MANIFEST_BYTES, "resource manifest")
    # Reject JSON constants/depth before delegating the actual index contract.
    _json(hot_update_bytes, MAX_INDEX_BYTES, "hot-update index")
    try:
        index = parse_hot_update(hot_update_bytes)
        _ensure(isinstance(manifest, dict), "Resource manifest must be an object")
        bundles = manifest.get("bundles")
        rows = manifest.get("assetToBundleList")
        _ensure(isinstance(bundles, list) and 0 < len(bundles) <= MAX_BUNDLES,
                "Invalid manifest bundles count")
        _ensure(isinstance(rows, list) and 0 < len(rows) <= MAX_ASSETS,
                "Invalid manifest assetToBundleList count")
        if "rawCount" in manifest:
            _ensure(type(manifest["rawCount"]) is int and 0 <= manifest["rawCount"] <= MAX_ASSETS,
                    "Invalid manifest rawCount")
        names, dependencies, folded, total_edges = [], [], set(), 0
        for position, row in enumerate(bundles):
            _ensure(isinstance(row, dict), "Manifest bundles entries must be objects")
            name = resource_name(row.get("name"))
            _ensure(name.casefold() not in folded, f"Duplicate manifest bundle name: {name}")
            folded.add(name.casefold())
            _ensure(name in index["entries"] and name != index["manifestName"],
                    f"Manifest bundle is absent from streaming index: {name}")
            for declared in ("index", "bundleIndex"):
                if declared in row:
                    _ensure(type(row[declared]) is int and row[declared] == position,
                            f"Manifest bundle {declared} differs from array position {position}")
            edges = row.get("allDependencies")
            _ensure(isinstance(edges, list) and len(edges) <= len(bundles),
                    f"Invalid allDependencies count for bundle: {name}")
            seen_edges = set()
            for edge in edges:
                _ensure(type(edge) is int and 0 <= edge < len(bundles),
                        f"Dependency index is out of bounds for bundle: {name}")
                _ensure(edge not in seen_edges, f"Duplicate dependency index for bundle: {name}")
                seen_edges.add(edge)
            total_edges += len(edges)
            _ensure(total_edges <= MAX_DEPENDENCY_INDEXES, "Manifest dependency total exceeds the limit")
            names.append(name)
            dependencies.append(edges)
        asset_map, folded_assets = {}, set()
        clip_bundles, mixed_bundles = set(), set()
        for row in rows:
            _ensure(isinstance(row, dict), "Manifest asset mappings must be objects")
            key = _key(row.get("assetName"))
            _ensure(key.casefold() not in folded_assets, f"Duplicate manifest asset key: {key!r}")
            folded_assets.add(key.casefold())
            bundle = row.get("bundleIndex")
            _ensure(type(bundle) is int and 0 <= bundle < len(bundles),
                    f"Asset bundleIndex is out of bounds: {key!r}")
            asset_map[key] = bundle
            if silent_battle and names[bundle].startswith("audio/"):
                path = row.get("path")
                if (key.startswith("audio/") and isinstance(path, str)
                        and path.lower().endswith((".wav", ".ogg", ".aif", ".aiff", ".mp3"))):
                    clip_bundles.add(bundle)
                else:
                    mixed_bundles.add(bundle)

        sorted_keys = sorted(asset_map)
        intervals, prefix_evidence = [], []
        for prefix in prefixes:
            low = bisect_left(sorted_keys, prefix)
            high = bisect_left(sorted_keys, prefix + "\x7f")
            _ensure(low < high, f"Prefix matches no exact manifest asset keys: {prefix!r}")
            intervals.append((low, high))
            prefix_evidence.append({"prefix": prefix, "assetMatches": high - low})
        # Merge overlapping prefix ranges so many broad selectors do not cause
        # repeated scans of all assets. No selector is implicitly rewritten.
        merged = []
        for low, high in sorted(intervals):
            if merged and low <= merged[-1][1]:
                merged[-1] = (merged[-1][0], max(high, merged[-1][1]))
            else:
                merged.append((low, high))
        roots, selected_assets = set(), set()
        for low, high in merged:
            for key in sorted_keys[low:high]:
                selected_assets.add(key)
                roots.add(asset_map[key])
        exact_evidence = []
        for key in assets:
            _ensure(key in asset_map, f"Exact manifest asset is missing: {key!r}")
            selected_assets.add(key)
            roots.add(asset_map[key])
            exact_evidence.append({"asset": key, "bundleIndex": asset_map[key], "bundle": names[asset_map[key]]})
        audio_roots = roots.intersection(clip_bundles - mixed_bundles)
        roots.difference_update(audio_roots)
        closed, pending = set(), list(roots)
        while pending:
            current = pending.pop()
            if current in closed:
                continue
            closed.add(current)
            _ensure(len(closed) <= MAX_SELECTION_FILES,
                    f"Selected closure exceeds the stager limit of {MAX_SELECTION_FILES} bundles")
            pending.extend(edge for edge in dependencies[current] if edge not in closed)
        selected = sorted(names[position] for position in closed)
        encoded = (json.dumps(selected, ensure_ascii=False, indent=2) + "\n").encode("utf8")
        # This also rejects selected media such as .usm, instead of silently
        # producing a list that the existing AB/bin stager cannot consume.
        _ensure(len(encoded) <= MAX_SELECTION_BYTES, "Selection JSON exceeds the stager byte limit")
        _ensure(parse_bundle_selection(encoded, index) == selected, "Selection differs from the stager contract")
    except LocalResourceError as error:
        raise SelectionError(str(error)) from error
    evidence = {
        "schemaVersion": 1, "operation": "selectLocalResourceClosure",
        "manifestSha256": hashlib.sha256(manifest_bytes).hexdigest(),
        "manifestBytes": len(manifest_bytes), "hotUpdateListSha256": index["indexSha256"],
        "hotUpdateVersionId": index["versionId"], "manifestName": index["manifestName"],
        "manifestBundleCount": len(bundles), "manifestAssetCount": len(rows),
        "manifestDependencyIndexCount": total_edges, "prefixes": prefix_evidence,
        "exactAssets": exact_evidence, "matchedAssetCount": len(selected_assets),
        "rootBundleCount": len(roots), "selectedBundleCount": len(selected),
        "selectedDependencyOnlyCount": len(closed - roots),
        "selectedDeclaredBytes": sum(index["entries"][name]["totalSize"] for name in selected),
        "selectionJsonSha256": hashlib.sha256(encoded).hexdigest(),
        "allManifestBundleNamesPresentInIndex": True, "bundlePayloadsReadOrVerified": False,
        "manifestAuthenticationVerified": False, "selectorSemantics": "literal-case-sensitive",
        "sortOrder": "bundle-name-ascending", "assetKeysUsedAsFilesystemPaths": False,
        "engineReady": False, "battleStatsProduced": False,
    }
    if silent_battle:
        evidence["omittedAudioOnlyBundles"] = sorted(names[i] for i in audio_roots - closed)
    return selected, evidence


def _read_file(path: Path, limit: int, label: str) -> bytes:
    _ensure(path.is_file(), f"{label} must be an explicit regular file: {path}")
    _ensure(0 < path.stat().st_size <= limit, f"{label} exceeds the input byte limit")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    _ensure(0 < len(data) <= limit, f"{label} exceeds the input byte limit")
    return data


def _output_path(path: Path, inputs: set[Path]) -> Path:
    resolved = path.resolve()
    _ensure(resolved not in inputs and not path.exists() and not path.is_symlink(),
            f"Output must be a new file: {path}")
    _ensure(path.parent.is_dir(), f"Output parent directory must already exist: {path.parent}")
    return resolved


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, required=True, help="Explicit native-exported manifest JSON")
    parser.add_argument("--hot-update-list", type=Path, required=True, help="Explicit same-version streaming hot_update_list.json")
    parser.add_argument("--prefix", action="append", default=[], help="Literal asset-key prefix; repeat as needed, usually ending in /")
    parser.add_argument("--asset", action="append", default=[], help="Exact literal asset key; repeat as needed")
    parser.add_argument("--silent-battle", action="store_true",
                        help="Omit roots containing only indexed audio clips; retain the full dependencies of every remaining root")
    parser.add_argument("--out", type=Path, required=True, help="New JSON file containing only explicit bundle-name strings")
    parser.add_argument("--evidence", type=Path, help="Optional separate new evidence JSON file")
    args = parser.parse_args(argv)
    try:
        inputs = {args.manifest.resolve(), args.hot_update_list.resolve()}
        output = _output_path(args.out, inputs)
        evidence_path = _output_path(args.evidence, inputs | {output}) if args.evidence else None
        names, evidence = select_bundles(
            _read_file(args.manifest, MAX_MANIFEST_BYTES, "Manifest"),
            _read_file(args.hot_update_list, MAX_INDEX_BYTES, "Hot-update list"), args.prefix, args.asset,
            silent_battle=args.silent_battle)
        encoded_names = (json.dumps(names, ensure_ascii=False, indent=2) + "\n").encode("utf8")
        encoded_evidence = (json.dumps(evidence, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode("utf8")
        with output.open("xb") as stream:
            stream.write(encoded_names)
        if evidence_path:
            with evidence_path.open("xb") as stream:
                stream.write(encoded_evidence)
        print(json.dumps({"status": "selected", "bundles": len(names), "matchedAssets": evidence["matchedAssetCount"],
                          "manifestSha256": evidence["manifestSha256"], "out": str(output),
                          "evidence": str(evidence_path) if evidence_path else None,
                          "engineReady": False}, ensure_ascii=False))
        return 0
    except (SelectionError, LocalResourceError, OSError) as error:
        print(json.dumps({"status": "invalid", "error": str(error), "engineReady": False}, ensure_ascii=False), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
