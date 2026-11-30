"""Select explicit local AB files using the same-version streaming index.

The owned native worker's StreamingHotUpdateInfo reads hot_update_list.json,
then BundleRouter resolves its manifestName under StreamingAssets/AB/Windows.
Observed in the 2026-11-15 native probe and callgraph; the encrypted/signed idx
is copied unchanged. This module does not decrypt the manifest, initialize
Unity, or discover private persistent data. Bundle selections are explicit.

Some local entries use a four-digit `md5` field (meta=1). That is not an MD5
digest: preserve the field as evidence, verify size and our own SHA256, and
never claim an official MD5 match for it. Full 32-digit fields are verified.
"""
from __future__ import annotations

import hashlib
import json
import re
from typing import Any


MAX_INDEX_BYTES = 4 * 1024 * 1024  # Installed index: 2,434,686 bytes, 13,597 rows.
MAX_INDEX_ROWS = 32768
MAX_SELECTION_BYTES = 1024 * 1024
MAX_SELECTION_FILES = 2048
MAX_RESOURCE_BYTES = 512 * 1024 * 1024
RESERVED = {"con", "prn", "aux", "nul", *(f"com{i}" for i in range(1, 10)),
            *(f"lpt{i}" for i in range(1, 10))}


class LocalResourceError(ValueError):
    pass


def _ensure(condition: bool, message: str) -> None:
    if not condition:
        raise LocalResourceError(message)


def resource_name(value: Any) -> str:
    _ensure(isinstance(value, str) and 0 < len(value) <= 240,
            "Resource names must be nonempty relative paths of at most 240 characters")
    _ensure(value.isascii() and not any(ord(c) < 32 or c in '\\:<>"|?*' for c in value),
            "Resource path contains an unsupported character")
    parts = value.split("/")
    _ensure(all(p and p not in (".", "..") and not p.endswith((".", " "))
                and p.split(".")[0].casefold() not in RESERVED for p in parts),
            "Resource path is not a safe relative Windows path")
    return value


def _json(data: bytes, limit: int, label: str):
    _ensure(isinstance(data, bytes) and 0 < len(data) <= limit, f"{label} exceeds input size bounds")
    try:
        def pairs(items):
            result = {}
            for key, value in items:
                _ensure(key not in result, f"{label} has duplicate JSON keys")
                result[key] = value
            return result
        return json.loads(data.decode("utf-8-sig"), object_pairs_hook=pairs)
    except (ValueError, UnicodeError, RecursionError) as error:
        raise LocalResourceError(f"Cannot read {label}: {error}") from error


def parse_hot_update(data: bytes) -> dict[str, Any]:
    value = _json(data, MAX_INDEX_BYTES, "hot_update_list.json")
    _ensure(isinstance(value, dict), "Streaming hot-update index must be an object")
    manifest = resource_name(value.get("manifestName"))
    _ensure("/" not in manifest and manifest.endswith(".idx"),
            "Streaming manifestName must be one local .idx filename")
    version = value.get("versionId")
    _ensure(isinstance(version, str) and 0 < len(version) <= 128, "Missing streaming versionId")
    rows = value.get("abInfos")
    _ensure(isinstance(rows, list) and 0 < len(rows) <= MAX_INDEX_ROWS, "Invalid streaming abInfos count")
    entries = {}
    folded = set()
    for row in rows:
        _ensure(isinstance(row, dict), "Streaming abInfos entries must be objects")
        name = resource_name(row.get("name"))
        _ensure(name.casefold() not in folded, f"Duplicate streaming resource: {name}")
        folded.add(name.casefold())
        size = row.get("totalSize")
        _ensure(type(size) is int and 0 < size <= MAX_RESOURCE_BYTES,
                f"Invalid totalSize for streaming resource: {name}")
        checksum = row.get("md5")
        _ensure(isinstance(checksum, str) and re.fullmatch(r"(?:[0-9a-fA-F]{4}|[0-9a-fA-F]{32})", checksum) is not None,
                f"Unsupported streaming checksum for {name}")
        entries[name] = dict(row)
    _ensure(manifest in entries, "Manifest is missing from streaming abInfos")
    return {"manifestName": manifest, "versionId": version,
            "manifestVersion": value.get("manifestVersion"), "entries": entries,
            "indexSha256": hashlib.sha256(data).hexdigest()}


def parse_bundle_selection(data: bytes, index: dict[str, Any]) -> list[str]:
    rows = _json(data, MAX_SELECTION_BYTES, "local bundle selection")
    _ensure(isinstance(rows, list) and len(rows) <= MAX_SELECTION_FILES,
            "Bundle selection must be an array of at most 2048 explicit names")
    result = []
    folded = set()
    for value in rows:
        name = resource_name(value)
        _ensure(name.casefold() not in folded, f"Duplicate selected resource: {name}")
        folded.add(name.casefold())
        _ensure(name in index["entries"], f"Selected bundle is absent from streaming index: {name}")
        _ensure(name != index["manifestName"] and name.endswith((".ab", ".bin")),
                f"Selected resource is not an AB bundle: {name}")
        result.append(name)
    return result


def resource_size(info: dict[str, Any], *, unpacked: bool = False) -> int:
    size = info.get("abSize" if unpacked else "totalSize")
    _ensure(type(size) is int and 0 < size <= MAX_RESOURCE_BYTES, f"Invalid resource size: {info['name']}")
    return size


def verify_resource(data: bytes, info: dict[str, Any], *, unpacked: bool = False) -> dict[str, Any]:
    _ensure(isinstance(data, bytes) and len(data) == resource_size(info, unpacked=unpacked),
            f"Resource size mismatch: {info['name']}")
    checksum = info["md5"].lower()
    verified = len(checksum) == 32
    if verified:
        _ensure(hashlib.md5(data).hexdigest() == checksum,
                f"Streaming resource MD5 mismatch: {info['name']}")
    return {"name": info["name"], "sourceBytes": len(data),
            "sourceSha256": hashlib.sha256(data).hexdigest(),
            "officialChecksumField": info["md5"], "officialMd5Verified": verified}
