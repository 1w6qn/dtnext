"""Stage a separate, graphics-off Unity bootstrap experiment.

This command only copies and patches data. It never launches Unity or the game.
An isolated data directory is not a successfully initialized battle engine.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import sys
from typing import Any


MAX_FILE_BYTES = 512 * 1024 * 1024
MAX_TOTAL_BYTES = 1024 * 1024 * 1024
MAX_FILES = 4096
MAX_JSON_BYTES = 4 * 1024 * 1024
MAX_UNITY_VERSION_BYTES = 64
MAX_PRODUCT_VERSION_CHARS = 128
MAX_VERSION_RESOURCE_BYTES = 4 * 1024 * 1024
UNITY_VERSION = re.compile(r"[0-9]{4}\.[0-9]+\.[0-9]+[abfp][0-9]+(?:[a-z][0-9]+)*\Z")
COMPANY = ("HyperGryph", "DTNextLab_")
PRODUCT = ("Arknights", "DTWorker_")
REQUIRED_DLLS = ("UnityPlayer.dll", "GameAssembly.dll", "baselib.dll")
OPTIONAL_DLLS = (
    "vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll",
    "msvcp140_1.dll", "msvcp140_2.dll", "msvcp140_atomic_wait.dll",
    "msvcp140_codecvt_ids.dll", "concrt140.dll", "ucrtbase.dll",
)
ROOT_NAMES = {
    "app.info", "boot.config", "globalgamemanagers",
    "globalgamemanagers.assets", "globalgamemanagers.assets.resS",
    "resources.assets", "resources.assets.resS",
    "RuntimeInitializeOnLoads.json", "ScriptingAssemblies.json",
}
ROOT_PATTERN = re.compile(r"(?:level[0-9]+|sharedassets[0-9]+\.assets(?:\.resS)?)\Z")
REQUIRED_DATA = (
    "app.info", "boot.config", "globalgamemanagers", "level0", "level6",
    "RuntimeInitializeOnLoads.json", "ScriptingAssemblies.json",
)


class StageError(ValueError):
    pass


def digest(path: Path) -> str:
    result = hashlib.sha256()
    with path.open("rb") as stream:
        for part in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(part)
    return result.hexdigest()


def bytes_digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def is_reparse(path: Path) -> bool:
    info = path.lstat()
    return stat.S_ISLNK(info.st_mode) or bool(
        getattr(info, "st_file_attributes", 0)
        & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)
    )


def no_reparse_ancestors(path: Path) -> None:
    """Reject junctions as well as symbolic links, including existing parents."""
    for part in (path, *path.parents):
        if part.exists() or part.is_symlink():
            if is_reparse(part):
                raise StageError(f"Reparse points are not allowed: {part}")


def regular(path: Path) -> None:
    no_reparse_ancestors(path)
    if not path.is_file():
        raise StageError(f"Required regular file is missing: {path}")
    if path.stat().st_size > MAX_FILE_BYTES:
        raise StageError(f"File exceeds {MAX_FILE_BYTES} bytes: {path}")


def inside(path: Path, parent: Path) -> bool:
    try:
        path.relative_to(parent)
        return True
    except ValueError:
        return False


def serialized_unity_version(path: Path) -> dict[str, Any]:
    """Read only the bounded serialized header and its first metadata string."""
    regular(path)
    file_size = path.stat().st_size
    with path.open("rb") as stream:
        prefix = stream.read(48 + MAX_UNITY_VERSION_BYTES + 1)
    if len(prefix) < 20:
        raise StageError(f"Serialized header is truncated: {path}")
    metadata_size, declared_size, format_version, data_offset = struct.unpack(
        ">4I", prefix[:16]
    )
    if not 9 <= format_version <= 22 or prefix[16] not in (0, 1):
        raise StageError(f"Unsupported serialized header format {format_version}: {path}")
    version_offset = 20
    if format_version == 22:
        if len(prefix) < 48:
            raise StageError(f"Extended serialized header is truncated: {path}")
        metadata_size, declared_size, data_offset, _ = struct.unpack(">IQQQ", prefix[20:48])
        version_offset = 48
    if (
        declared_size != file_size
        or data_offset < version_offset
        or data_offset > file_size
        or metadata_size <= 0
        or metadata_size > data_offset - version_offset
    ):
        raise StageError(f"Invalid serialized header size bounds: {path}")
    end = prefix.find(b"\0", version_offset,
                      min(len(prefix), version_offset + metadata_size,
                          version_offset + MAX_UNITY_VERSION_BYTES + 1))
    if end < 0 or end == version_offset or end - version_offset > MAX_UNITY_VERSION_BYTES:
        raise StageError(f"Serialized Unity version is missing or exceeds 64 bytes: {path}")
    try:
        version = prefix[version_offset:end].decode("ascii")
    except UnicodeDecodeError as error:
        raise StageError(f"Serialized Unity version is not ASCII: {path}") from error
    if not UNITY_VERSION.fullmatch(version):
        raise StageError(f"Invalid serialized Unity version {version!r}: {path}")
    return {"version": version, "formatVersion": format_version, "versionOffset": version_offset}


def normalize_product_version(value: str) -> str:
    """Remove only the optional trailing parenthesized revision, never c1 etc."""
    if not isinstance(value, str) or len(value) > MAX_PRODUCT_VERSION_CHARS:
        raise StageError("UnityPlayer ProductVersion must be at most 128 characters")
    # The channel/custom-build suffix remains part of the exact identity.
    match = re.fullmatch(
        r"([0-9]{4}\.[0-9]+\.[0-9]+[abfp][0-9]+(?:[a-z][0-9]+)*)"
        r"(?:[ \t]*\([^()\r\n]{1,80}\))?",
        value.strip(),
    )
    if not match:
        raise StageError(f"Unsupported UnityPlayer ProductVersion {value!r}")
    return match.group(1)


def dll_product_version(path: Path) -> str:
    """Read Windows version resources as data; never LoadLibrary the candidate."""
    regular(path)
    if os.name != "nt":
        raise StageError("Reading UnityPlayer ProductVersion requires Windows version APIs")
    import ctypes
    from ctypes import wintypes

    library = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "version.dll"
    version = ctypes.WinDLL(str(library), use_last_error=True)
    get_size = version.GetFileVersionInfoSizeW
    get_size.argtypes = (wintypes.LPCWSTR, ctypes.POINTER(wintypes.DWORD))
    get_size.restype = wintypes.DWORD
    get_info = version.GetFileVersionInfoW
    get_info.argtypes = (wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p)
    get_info.restype = wintypes.BOOL
    query = version.VerQueryValueW
    query.argtypes = (
        ctypes.c_void_p, wintypes.LPCWSTR,
        ctypes.POINTER(ctypes.c_void_p), ctypes.POINTER(wintypes.UINT),
    )
    query.restype = wintypes.BOOL
    unused = wintypes.DWORD()
    size = get_size(str(path), ctypes.byref(unused))
    if size == 0:
        raise StageError(f"Cannot read UnityPlayer version resource: {path} (WinError {ctypes.get_last_error()})")
    if size > MAX_VERSION_RESOURCE_BYTES:
        raise StageError(f"UnityPlayer version resource exceeds 4 MiB: {path}")
    buffer = ctypes.create_string_buffer(size)
    if not get_info(str(path), 0, size, buffer):
        raise StageError(f"Cannot read UnityPlayer version resource: {path} (WinError {ctypes.get_last_error()})")
    pointer, length = ctypes.c_void_p(), wintypes.UINT()
    if not query(buffer, r"\VarFileInfo\Translation", ctypes.byref(pointer), ctypes.byref(length)):
        raise StageError(f"UnityPlayer version resource has no translation table: {path}")
    if not pointer.value or length.value == 0 or length.value > 128 or length.value % 4:
        raise StageError(f"Invalid UnityPlayer version translation table: {path}")
    translations = ctypes.cast(pointer, ctypes.POINTER(ctypes.c_ushort))
    values = []
    for index in range(length.value // 4):
        language, codepage = translations[index * 2], translations[index * 2 + 1]
        key = f"\\StringFileInfo\\{language:04x}{codepage:04x}\\ProductVersion"
        text, characters = ctypes.c_void_p(), wintypes.UINT()
        if query(buffer, key, ctypes.byref(text), ctypes.byref(characters)):
            if not text.value or not 1 < characters.value <= MAX_PRODUCT_VERSION_CHARS + 1:
                raise StageError(f"Invalid UnityPlayer ProductVersion length: {path}")
            value = ctypes.wstring_at(text, characters.value)
            if not value.endswith("\0") or "\0" in value[:-1]:
                raise StageError(f"Invalid UnityPlayer ProductVersion terminator: {path}")
            values.append(value[:-1])
    if not values:
        raise StageError(f"UnityPlayer version resource has no ProductVersion: {path}")
    normalized = {normalize_product_version(value) for value in values}
    if len(normalized) != 1:
        raise StageError(f"Localized UnityPlayer ProductVersion values disagree: {path}")
    return values[0]


def runtime_version_check(data_path: Path, player_path: Path, explicit: bool) -> dict[str, Any]:
    evidence = {
        "sourceDataVersion": None, "sourceDataPath": str(data_path),
        "sourceDataVersionSource": "Unity serialized file header",
        "serializedFormatVersion": None, "serializedVersionOffset": None,
        "playerProductVersion": None, "playerVersion": None,
        "playerPath": str(player_path),
        "playerVersionSource": "Windows GetFileVersionInfoW / StringFileInfo.ProductVersion",
        "explicitOverride": explicit, "exactVersionMatch": None,
        "abiCompatibilityVerified": False, "diagnosticErrors": [],
        "note": "Exact version equality is only a preflight requirement, not ABI or battle-engine validation.",
    }
    try:
        data_version = serialized_unity_version(data_path)
        evidence["sourceDataVersion"] = data_version["version"]
        evidence["serializedFormatVersion"] = data_version["formatVersion"]
        evidence["serializedVersionOffset"] = data_version["versionOffset"]
    except (OSError, StageError) as error:
        if explicit:
            raise StageError(f"Cannot verify explicit UnityPlayer against source data: {error}") from error
        evidence["diagnosticErrors"].append(str(error))
    try:
        raw_version = dll_product_version(player_path)
        evidence["playerProductVersion"] = raw_version
        evidence["playerVersion"] = normalize_product_version(raw_version)
    except (OSError, StageError) as error:
        if explicit:
            raise StageError(f"Cannot verify explicit UnityPlayer ProductVersion: {error}") from error
        evidence["diagnosticErrors"].append(str(error))
    if evidence["sourceDataVersion"] is not None and evidence["playerVersion"] is not None:
        evidence["exactVersionMatch"] = evidence["sourceDataVersion"] == evidence["playerVersion"]
    if explicit and evidence["exactVersionMatch"] is not True:
        raise StageError(
            f"Explicit UnityPlayer version mismatch: source data {data_path} requires "
            f"{evidence['sourceDataVersion']!r}; candidate {player_path} reports "
            f"{evidence['playerProductVersion']!r} (normalized {evidence['playerVersion']!r}). "
            "Only a parenthesized revision is ignored; c1/custom-build suffixes are retained. "
            "Even matching versions do not prove ABI compatibility."
        )
    return evidence


def patch_identity(data: bytes) -> tuple[bytes, list[dict[str, Any]]]:
    """Patch only unique length-prefixed fields, keeping serialized lengths."""
    result = bytearray(data)
    changes = []
    for label, (old, new) in (("companyName", COMPANY), ("productName", PRODUCT)):
        old_bytes, new_bytes = old.encode("utf-8"), new.encode("utf-8")
        if len(old_bytes) != len(new_bytes):
            raise StageError(f"{label} replacement changes the serialized byte length")
        pattern = struct.pack("<I", len(old_bytes)) + old_bytes
        offsets = []
        start = 0
        while True:
            offset = data.find(pattern, start)
            if offset < 0:
                break
            offsets.append(offset)
            start = offset + 1
        if len(offsets) != 1:
            raise StageError(
                f"Expected exactly one length-prefixed {label}; found {len(offsets)}"
            )
        offset = offsets[0] + 4
        result[offset:offset + len(old_bytes)] = new_bytes
        changes.append({
            "field": label, "source": old, "staged": new,
            "lengthPrefixOffset": offsets[0], "valueOffset": offset,
            "byteLength": len(old_bytes),
        })
    if len(result) != len(data):
        raise StageError("Identity patch changed the serialized file size")
    return bytes(result), changes


def filter_initializers(data: bytes) -> tuple[bytes, list[dict], list[dict]]:
    if len(data) > MAX_JSON_BYTES:
        raise StageError("RuntimeInitializeOnLoads.json exceeds 4 MiB")
    try:
        root = json.loads(data.decode("utf-8-sig"))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise StageError(f"Invalid runtime initializer JSON: {error}") from error
    if not isinstance(root, dict) or not isinstance(root.get("root"), list):
        raise StageError("Runtime initializer JSON must contain a root array")
    kept, removed = [], []
    for entry in root["root"]:
        if not isinstance(entry, dict):
            raise StageError("Every runtime initializer entry must be an object")
        if any(not isinstance(entry.get(key), str) for key in (
            "assemblyName", "nameSpace", "className", "methodName"
        )):
            raise StageError("Runtime initializer entries require string identity fields")
        if not isinstance(entry.get("isUnityClass"), bool):
            raise StageError("Runtime initializer entries require isUnityClass")
        full_name = ".".join(part for part in (
            entry["nameSpace"], entry["className"]
        ) if part)
        engine_name = (
            entry["assemblyName"] == "UnityEngine"
            or entry["assemblyName"].startswith("UnityEngine.")
            or full_name == "UnityEngine"
            or full_name.startswith("UnityEngine.")
        )
        (kept if entry["isUnityClass"] and engine_name else removed).append(entry)
    output = dict(root)
    output["root"] = kept
    return (
        (json.dumps(output, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8"),
        kept, removed,
    )


def walk_regular(directory: Path):
    no_reparse_ancestors(directory)
    if not directory.is_dir():
        raise StageError(f"Required directory is missing: {directory}")
    for item in sorted(directory.iterdir()):
        if is_reparse(item):
            raise StageError(f"Reparse points are not allowed: {item}")
        if item.is_dir():
            yield from walk_regular(item)
        elif item.is_file():
            regular(item)
            yield item
        else:
            raise StageError(f"Unsupported filesystem object: {item}")


def prepare(game_dir: Path, worker_exe: Path, output: Path,
            unity_player: Path | None = None,
            stock_player_settings: bool = False,
            local_resources: bool = False,
            resource_bundle_list: Path | None = None,
            standardize_asset_bundles: bool = False,
            local_audio_options: bool = False,
            battle_scene_profile: str | None = None,
            local_avg_controller: bool = False,
            local_grading_options: bool = False,
            disable_audio: bool | None = None,
            resource_root: Path | None = None, expected_resource_version: str | None = None,
            unpacked_resources: bool = False) -> dict[str, Any]:
    if unpacked_resources and resource_root is None:
        raise StageError("--unpacked-resources requires an explicit --resource-root")
    if resource_root is not None and (not local_resources or not expected_resource_version):
        raise StageError("--resource-root requires --local-resources and --expected-resource-version")
    if expected_resource_version is not None and not local_resources:
        raise StageError("--expected-resource-version requires --local-resources")
    if disable_audio is None:
        # Multi-stage workers install the scene catalog after staging the battle options.
        battle_worker = battle_scene_profile is not None or (local_avg_controller and local_grading_options)
        disable_audio = stock_player_settings and battle_worker
    if disable_audio and not stock_player_settings:
        raise StageError("--disable-audio requires --stock-player-settings")
    if stock_player_settings and unity_player is None:
        raise StageError("--stock-player-settings requires an explicit --unity-player global 2021.3.39f1 override")
    if resource_bundle_list is not None and not local_resources:
        raise StageError("--resource-bundle-list requires --local-resources")
    if standardize_asset_bundles and (not local_resources or resource_bundle_list is None):
        raise StageError("--standardize-asset-bundles requires --local-resources and --resource-bundle-list")
    if local_audio_options and not local_resources:
        raise StageError("--local-audio-options requires --local-resources")
    if local_avg_controller and not local_resources:
        raise StageError("--local-avg-controller requires --local-resources")
    if local_grading_options and not local_resources:
        raise StageError("--local-grading-options requires --local-resources")
    if battle_scene_profile not in (None, "main-01-07"):
        raise StageError(f"Unsupported battle scene profile: {battle_scene_profile!r}")
    if battle_scene_profile is not None and not (local_resources and standardize_asset_bundles):
        raise StageError("--battle-scene-profile requires --local-resources and --standardize-asset-bundles")
    game_dir, worker_exe, output = (
        Path(os.path.abspath(path)) for path in (game_dir, worker_exe, output)
    )
    for path in (game_dir, worker_exe, output):
        no_reparse_ancestors(path)
    game_dir = game_dir.resolve(strict=True)
    worker_exe = worker_exe.resolve(strict=True)
    output = output.resolve(strict=False)
    if not game_dir.is_dir():
        raise StageError("game-dir is not a directory")
    if inside(output, game_dir):
        raise StageError("Output must not be the game directory or any child of it")
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise StageError("Output must be absent or an empty directory")
    regular(worker_exe)
    if worker_exe.stat().st_size == 0:
        raise StageError("worker-exe is empty")
    data_dir = game_dir / "Arknights_Data"
    no_reparse_ancestors(data_dir)
    if not data_dir.is_dir():
        raise StageError("Arknights_Data is missing")
    # Reject wrong explicit engine builds before hashing large files or creating output.
    player_path = game_dir / "UnityPlayer.dll"
    if unity_player is not None:
        unity_player = Path(os.path.abspath(unity_player))
        no_reparse_ancestors(unity_player)
        player_path = unity_player.resolve(strict=True)
    version_check = runtime_version_check(
        data_dir / "globalgamemanagers", player_path, unity_player is not None
    )
    if stock_player_settings and not (
        version_check["explicitOverride"] is True
        and version_check["exactVersionMatch"] is True
        and version_check["sourceDataVersion"] == "2021.3.39f1"
        and version_check["playerVersion"] == "2021.3.39f1"
    ):
        raise StageError("Stock PlayerSettings requires an explicit, exactly matched global 2021.3.39f1 runtime")

    plan: list[dict[str, Any]] = []
    destinations = set()

    def add(source: Path, relative: Path):
        regular(source)
        if relative.is_absolute() or ".." in relative.parts:
            raise StageError("Staged file paths must stay inside output")
        identity = relative.as_posix().casefold()
        if identity in destinations:
            raise StageError(f"Duplicate staged destination: {relative}")
        destinations.add(identity)
        plan.append({
            "source": source, "relative": relative,
            "sourceBytes": source.stat().st_size, "sourceSha256": digest(source),
        })
        if len(plan) > MAX_FILES:
            raise StageError(f"Staging exceeds {MAX_FILES} files")
        if sum(item["sourceBytes"] for item in plan) > MAX_TOTAL_BYTES:
            raise StageError(f"Staging exceeds {MAX_TOTAL_BYTES} bytes")

    add(worker_exe, Path("worker.exe"))
    for name in REQUIRED_DLLS:
        source = player_path if name == "UnityPlayer.dll" else game_dir / name
        add(source, Path(name))
    optional_missing = []
    for name in OPTIONAL_DLLS:
        source = game_dir / name
        if source.exists():
            add(source, Path(name))
        else:
            optional_missing.append(name)
    for name in REQUIRED_DATA:
        regular(data_dir / name)
    excluded_root_files = []
    for item in sorted(data_dir.iterdir()):
        if is_reparse(item):
            raise StageError(f"Reparse points are not allowed: {item}")
        if item.is_file():
            if item.name in ROOT_NAMES or ROOT_PATTERN.fullmatch(item.name):
                add(item, Path("worker_Data") / item.name)
            else:
                excluded_root_files.append(item.name)
    for folder in ("Resources", "il2cpp_data"):
        for item in walk_regular(data_dir / folder):
            add(item, Path("worker_Data") / item.relative_to(data_dir))
    regular(data_dir / "il2cpp_data" / "Metadata" / "global-metadata.dat")
    plugins = ["xlua.dll", "lib_burst_generated.dll"]
    if local_avg_controller:
        # Scheduled battle stories initialize the original VideoManager even with audio disabled.
        plugins.extend(("cri_ware_unity.dll", "cri_mana_vpx.dll"))
    for name in plugins:
        add(data_dir / "Plugins" / "x86_64" / name,
            Path("worker_Data") / "Plugins" / "x86_64" / name)

    resource_evidence = None
    resource_replacements = {}
    scene_profile_evidence = None
    if local_resources:
        try:
            from local_resources import (
                parse_hot_update, parse_bundle_selection, resource_size, verify_resource,
                LocalResourceError, MAX_INDEX_BYTES, MAX_SELECTION_BYTES,
            )
        except ImportError as error:
            raise StageError(f"Local resource module is unavailable: {error}") from error
        if standardize_asset_bundles:
            try:
                from bundle_codec import standardize_bundle, BundleCodecError
            except ImportError as error:
                raise StageError(f"AssetBundle codec module is unavailable: {error}") from error
        try:
            ab_root = data_dir / "StreamingAssets" / "AB" / "Windows"
            if resource_root is not None:
                external = Path(os.path.abspath(resource_root))
                no_reparse_ancestors(external)
                ab_root = external.resolve(strict=True)
                if not ab_root.is_dir() or inside(output, ab_root) or inside(ab_root, output):
                    raise StageError("Resource root must be a separate directory from the output")
            index_path = ab_root / "hot_update_list.json"
            regular(index_path)
            if index_path.stat().st_size > MAX_INDEX_BYTES:
                raise StageError("Streaming hot-update index exceeds 4 MiB")
            index = parse_hot_update(index_path.read_bytes())
            if expected_resource_version is not None and index["versionId"] != expected_resource_version:
                raise StageError(f"Expected resource version {expected_resource_version!r}, got {index['versionId']!r}")
            names = []
            selection_hash = None
            if resource_bundle_list is not None:
                selection_path = Path(resource_bundle_list).absolute()
                regular(selection_path)
                if selection_path.stat().st_size > MAX_SELECTION_BYTES:
                    raise StageError("Local bundle selection exceeds 1 MiB")
                selection_data = selection_path.read_bytes()
                names = parse_bundle_selection(selection_data, index)
                selection_hash = bytes_digest(selection_data)
            if battle_scene_profile is not None:
                try:
                    from battle_scene_profile import (
                        build_battle_scene_profile, BattleSceneProfileError,
                        SCENE_BUNDLE_NAME, SCRIPT_BUNDLE_NAME,
                    )
                except ImportError as error:
                    raise StageError(f"Battle scene profile module is unavailable: {error}") from error
                if not {SCENE_BUNDLE_NAME, SCRIPT_BUNDLE_NAME}.issubset(names):
                    raise StageError("Battle scene profile requires the exact scene bundle and MonoScript bundle in --resource-bundle-list")
            add(index_path, Path("worker_Data/StreamingAssets/AB/Windows/hot_update_list.json"))
            if plan[-1]["sourceSha256"] != index["indexSha256"]:
                raise StageError("Streaming hot-update index changed during preflight")
            verified = []
            for name in [index["manifestName"], *names]:
                path = ab_root / name
                regular(path)
                if path.stat().st_size != resource_size(index["entries"][name], unpacked=unpacked_resources):
                    raise StageError(f"Resource size mismatch: {name}")
                content = path.read_bytes()
                evidence = verify_resource(content, index["entries"][name], unpacked=unpacked_resources)
                relative = Path("worker_Data/StreamingAssets/AB/Windows") / name
                add(path, relative)
                if plan[-1]["sourceSha256"] != evidence["sourceSha256"]:
                    raise StageError(f"Streaming resource changed during preflight: {name}")
                if standardize_asset_bundles and name != index["manifestName"]:
                    try:
                        packed, transform = standardize_bundle(content)
                    except BundleCodecError as error:
                        raise StageError(f"Cannot standardize {name}: {error}") from error
                    resource_replacements[relative] = packed
                    if sum(len(x) for x in resource_replacements.values()) > MAX_TOTAL_BYTES:
                        raise StageError("Standardized AssetBundles exceed staging total size limit")
                    evidence["containerTransform"] = transform
                verified.append(evidence)
            if battle_scene_profile is not None:
                scene_relative = Path("worker_Data/StreamingAssets/AB/Windows") / SCENE_BUNDLE_NAME
                script_relative = Path("worker_Data/StreamingAssets/AB/Windows") / SCRIPT_BUNDLE_NAME
                try:
                    profiled, scene_profile_evidence = build_battle_scene_profile(
                        resource_replacements[scene_relative], resource_replacements[script_relative],
                        profile=battle_scene_profile, scene_bundle_name=SCENE_BUNDLE_NAME,
                        script_bundle_name=SCRIPT_BUNDLE_NAME,
                    )
                except BattleSceneProfileError as error:
                    raise StageError(f"Cannot apply battle scene profile: {error}") from error
                resource_replacements[scene_relative] = profiled
                scene_evidence = next(row for row in verified if row["name"] == SCENE_BUNDLE_NAME)
                scene_evidence["containerTransform"]["evidenceScope"] = (
                    "original source -> standardized bundle, before scene profile")
                scene_evidence["sceneProfile"] = scene_profile_evidence
            resource_evidence = {
                "schemaVersion": 1, "experimental": True,
                "streamingVersionId": index["versionId"],
                "externalResourceRoot": str(ab_root) if resource_root is not None else None,
                "unpackedResources": unpacked_resources,
                "manifestName": index["manifestName"], "manifestVersion": index["manifestVersion"],
                "indexSha256": index["indexSha256"], "selectionSha256": selection_hash,
                "selectedBundleCount": len(names), "files": verified,
                "standardizedBundleCount": len(resource_replacements),
                "persistentDataCopied": False, "engineReady": False,
                "note": "Only explicit same-version streaming inputs; dependencies must be included in the bundle selection. No initialization or battle readiness is asserted.",
            }
        except LocalResourceError as error:
            raise StageError(str(error)) from error

    originals = {
        name: (data_dir / name).read_bytes()
        for name in ("globalgamemanagers", "app.info", "RuntimeInitializeOnLoads.json", "level0", "level6")
    }
    identity_data, identity_changes = patch_identity(originals["globalgamemanagers"])
    settings_profile = None
    backups = [{
        "relative": Path("worker_Data/level0.original"), "bytes": originals["level0"],
        "source": data_dir / "level0", "role": "original entry-scene backup",
    }]
    if stock_player_settings:
        # No optional parser is imported for the default staging path. Build
        # and verify the entire profile in memory before output is created.
        try:
            from player_settings import build_stock_profile, PlayerSettingsError
        except ImportError as error:
            raise StageError(f"Stock PlayerSettings profile module is unavailable: {error}") from error
        try:
            identity_data, settings_profile = build_stock_profile(
                originals["globalgamemanagers"], identity_data
            )
        except PlayerSettingsError as error:
            raise StageError(str(error)) from error
        original_backup = Path("worker_Data/globalgamemanagers.original")
        backups.append({
            "relative": original_backup, "bytes": originals["globalgamemanagers"],
            "source": data_dir / "globalgamemanagers", "role": "original pre-identity/pre-profile asset backup",
        })
        settings_profile["sourceFileBackup"] = original_backup.as_posix()
        settings_profile["sourceObjectRangeInBackup"] = {
            "offset": settings_profile["objectStart"],
            "byteSize": settings_profile["sourceObjectBytes"],
        }
    audio_settings_profile = None
    if disable_audio:
        try:
            from audio_settings import disable_worker_audio, AudioSettingsError
        except ImportError as error:
            raise StageError(f"Audio settings profile module is unavailable: {error}") from error
        try:
            identity_data, audio_settings_profile = disable_worker_audio(identity_data)
        except AudioSettingsError as error:
            raise StageError(str(error)) from error
        settings_profile["evidenceScope"] = "PlayerSettings recipe operation before native audio settings transform"
        audio_settings_profile["evidenceScope"] = "AudioManager bool operation after stock PlayerSettings profile"
    local_options_evidence = None
    if local_resources:
        try:
            from local_options import build_local_options_aliases, LocalOptionsError
        except ImportError as error:
            raise StageError(f"Local options module is unavailable: {error}") from error
        option_sources = []
        for name in ("level4", "sharedassets1.assets", "globalgamemanagers.assets"):
            path = data_dir / name
            regular(path)
            option_sources.append(path.read_bytes())
        try:
            identity_data, local_options_evidence = build_local_options_aliases(
                identity_data, *option_sources,
                **({"include_audio_options": True} if local_audio_options else {}),
                **({"include_avg_controller": True} if local_avg_controller else {}),
                **({"include_grading_options": True} if local_grading_options else {})
            )
        except LocalOptionsError as error:
            raise StageError(str(error)) from error
        local_options_evidence["inputManagersState"] = (
            "after identity, stock PlayerSettings profile and native audio settings transform"
            if disable_audio else "after identity and optional stock PlayerSettings profile")
        if settings_profile is not None:
            settings_profile["evidenceScope"] = (
                "PlayerSettings recipe operation before native audio settings transform and local-options alias append"
                if disable_audio else "PlayerSettings recipe operation before local-options alias append")
        if audio_settings_profile is not None:
            audio_settings_profile["evidenceScope"] += " before local-options alias append"
    try:
        app_lines = originals["app.info"].decode("utf-8-sig").splitlines()
    except UnicodeDecodeError as error:
        raise StageError(f"app.info is not UTF-8: {error}") from error
    if app_lines != [COMPANY[0], PRODUCT[0]]:
        raise StageError("app.info does not contain the expected company/product pair")
    runtime_data, kept, removed = filter_initializers(originals["RuntimeInitializeOnLoads.json"])
    replacements = {
        Path("worker_Data/globalgamemanagers"): identity_data,
        Path("worker_Data/app.info"): (COMPANY[1] + "\n" + PRODUCT[1] + "\n").encode("utf-8"),
        Path("worker_Data/RuntimeInitializeOnLoads.json"): runtime_data,
        Path("worker_Data/level0"): originals["level6"],
        **resource_replacements,
    }
    # Backups are ordinary copies, never hardlinks, and count toward limits.
    if len(plan) + len(backups) > MAX_FILES:
        raise StageError("Staging including original backups exceeds file count limit")
    if sum(item["sourceBytes"] for item in plan) + sum(len(item["bytes"]) for item in backups) > MAX_TOTAL_BYTES:
        raise StageError("Staging including original backups exceeds total size limit")
    staged_total = sum(len(replacements[item["relative"]]) if item["relative"] in replacements
                       else item["sourceBytes"] for item in plan) + sum(len(item["bytes"]) for item in backups)
    if staged_total > MAX_TOTAL_BYTES:
        raise StageError("Staged replacements and backups exceed total size limit")
    if any(item["relative"].as_posix().casefold() in destinations for item in backups):
        raise StageError("An original backup would overwrite a staged source file")
    return {
        "gameDir": game_dir, "workerExe": worker_exe, "output": output,
        "plan": plan, "replacements": replacements,
        "backups": backups, "playerSettingsProfile": settings_profile,
        "audioSettingsProfile": audio_settings_profile,
        "identityChanges": identity_changes, "runtimeKept": kept,
        "runtimeRemoved": removed, "optionalDllsMissing": optional_missing,
        "excludedRootFiles": excluded_root_files,
        "runtimeVersionCheck": version_check,
        "localOptionsExport": local_options_evidence, "localResources": resource_evidence,
        "battleSceneProfile": scene_profile_evidence,
    }


def create_parent(path: Path, output: Path) -> None:
    if not inside(path.resolve(strict=False), output):
        raise StageError(f"Destination escaped output: {path}")
    path.mkdir(parents=True, exist_ok=True)
    no_reparse_ancestors(path)


def stage(game_dir: Path, worker_exe: Path, output: Path, dry_run=False,
          unity_player: Path | None = None,
          stock_player_settings: bool = False,
          local_resources: bool = False,
          resource_bundle_list: Path | None = None,
          standardize_asset_bundles: bool = False,
          local_audio_options: bool = False,
          battle_scene_profile: str | None = None,
          local_avg_controller: bool = False,
          local_grading_options: bool = False,
          disable_audio: bool | None = None,
          resource_root: Path | None = None, expected_resource_version: str | None = None,
          unpacked_resources: bool = False) -> dict[str, Any]:
    prepared = prepare(game_dir, worker_exe, output, unity_player, stock_player_settings,
                       local_resources, resource_bundle_list, standardize_asset_bundles,
                       local_audio_options, battle_scene_profile, local_avg_controller, local_grading_options,
                       disable_audio, resource_root, expected_resource_version, unpacked_resources)
    output = prepared["output"]
    public = {
        "schemaVersion": 1,
        "status": "preflight" if dry_run else "staged",
        "engineReady": False,
        "executed": False,
        "gameDir": str(prepared["gameDir"]),
        "workerExeSource": str(prepared["workerExe"]),
        "output": str(output),
        "sourceFileCount": len(prepared["plan"]),
        "sourceTotalBytes": sum(item["sourceBytes"] for item in prepared["plan"]),
        "companyName": COMPANY[1],
        "playerRuntimeOverride": str(unity_player.resolve(strict=True)) if unity_player else None,
        "runtimeCompatibilityVerified": False,
        "runtimeVersionCheck": prepared["runtimeVersionCheck"],
        "productName": PRODUCT[1],
        "identityChanges": prepared["identityChanges"],
        "runtimeInitializeKept": prepared["runtimeKept"],
        "runtimeInitializeRemoved": prepared["runtimeRemoved"],
        "optionalDllsMissing": prepared["optionalDllsMissing"],
        "excludedRootFiles": prepared["excludedRootFiles"],
        "entryScene": {"sourceBuildIndex": 6, "sourceFile": "level6",
                       "stagedFile": "worker_Data/level0",
                       "backupFile": "worker_Data/level0.original"},
        "excludedDirectories": ["StreamingAssets (explicit AB inputs only)" if local_resources
                                else "StreamingAssets (not copied)", "PersistentData (fresh empty)"],
        "limits": {"maxFileBytes": MAX_FILE_BYTES, "maxTotalBytes": MAX_TOTAL_BYTES,
                   "maxFiles": MAX_FILES},
        "files": [],
        "isolationNote": "Only staged copies are patched; engine readiness and battle execution are not asserted.",
    }
    if prepared["playerSettingsProfile"] is not None:
        public["playerSettingsProfile"] = prepared["playerSettingsProfile"]
    if prepared["audioSettingsProfile"] is not None:
        public["audioSettingsProfile"] = prepared["audioSettingsProfile"]
    if prepared["localOptionsExport"] is not None:
        public["localOptionsExport"] = prepared["localOptionsExport"]
        public["localResources"] = prepared["localResources"]
    if prepared["battleSceneProfile"] is not None:
        public["battleSceneProfile"] = prepared["battleSceneProfile"]
    if dry_run:
        return public
    output.mkdir(parents=True, exist_ok=True)
    no_reparse_ancestors(output)
    if any(output.iterdir()):
        raise StageError("Output became nonempty after preflight")
    for item in prepared["plan"]:
        destination = output / item["relative"]
        create_parent(destination.parent, output)
        with item["source"].open("rb") as source, destination.open("xb") as target:
            shutil.copyfileobj(source, target, length=1024 * 1024)
        if digest(destination) != item["sourceSha256"]:
            raise StageError(f"Copy hash mismatch: {destination}")
        replacement = prepared["replacements"].get(item["relative"])
        if replacement is not None:
            destination.write_bytes(replacement)
        public["files"].append({
            "source": str(item["source"]), "destination": str(destination),
            "sourceSha256": item["sourceSha256"],
            "stagedSha256": digest(destination),
            "sourceBytes": item["sourceBytes"],
            "stagedBytes": destination.stat().st_size,
            "changed": replacement is not None,
        })
    for backup in prepared["backups"]:
        backup_path = output / backup["relative"]
        create_parent(backup_path.parent, output)
        with backup_path.open("xb") as stream:
            stream.write(backup["bytes"])
        public["files"].append({
            "source": str(backup["source"]), "destination": str(backup_path),
            "sourceSha256": bytes_digest(backup["bytes"]), "stagedSha256": digest(backup_path),
            "sourceBytes": len(backup["bytes"]), "stagedBytes": len(backup["bytes"]),
            "changed": False, "role": backup["role"],
        })
    for folder in ("worker_Data/PersistentData", "worker_Data/StreamingAssets", "logs"):
        create_parent(output / folder, output)
    # Verify source inputs are unchanged before publishing a successful manifest.
    for item in prepared["plan"]:
        if digest(item["source"]) != item["sourceSha256"]:
            raise StageError(f"Source changed during staging: {item['source']}")
    manifest = output / "stage-manifest.json"
    with manifest.open("x", encoding="utf-8", newline="\n") as stream:
        json.dump(public, stream, ensure_ascii=False, indent=2)
        stream.write("\n")
    return public


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--game-dir", required=True, type=Path)
    parser.add_argument("--worker-exe", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--unity-player", type=Path,
                        help="Explicit local UnityPlayer.dll; exact serialized-data/ProductVersion match required, not ABI proof")
    parser.add_argument("--stock-player-settings", action="store_true",
                        help="Explicit global-f1 worker-only settings recipe; requires --unity-player and optional UnityPy, not a lossless client-settings conversion")
    audio = parser.add_mutually_exclusive_group()
    audio.add_argument("--disable-audio", dest="disable_audio", action="store_true",
                       help="Set native AudioManager.m_DisableAudio on a stock worker; default for battle staging")
    audio.add_argument("--keep-audio", dest="disable_audio", action="store_false",
                       help="Preserve the source AudioManager for diagnostics")
    parser.set_defaults(disable_audio=None)
    parser.add_argument("--local-resources", action="store_true",
                        help="Expose three typed local options and copy unchanged streaming index/manifest; does not initialize DB/Lua or assert battle readiness")
    parser.add_argument("--resource-root", type=Path,
                        help="Use a separate verified Windows resource snapshot; requires a pinned version")
    parser.add_argument("--expected-resource-version", help="Require this exact hot-update versionId")
    parser.add_argument("--unpacked-resources", action="store_true",
                        help="Use unpacked abSize instead of compressed totalSize; verify full official MD5 when available")
    parser.add_argument("--resource-bundle-list", type=Path,
                        help="Explicit JSON array of AB/Windows bundle names including dependencies; requires --local-resources")
    parser.add_argument("--standardize-asset-bundles", action="store_true",
                        help="Explicitly re-encode selected UnityFS v8 codec4/5 containers as standard LZ4/none, preserving all decoded node bytes; requires local resources and a bundle list")
    parser.add_argument("--local-audio-options", action="store_true",
                        help="Also expose the typed local AudioOptions and its original references for native scene audio-listener setup; requires --local-resources")
    parser.add_argument("--local-avg-controller", action="store_true",
                        help="Stage the original AVGController prefab and its CRI video plugins; requires --local-resources")
    parser.add_argument("--local-grading-options", action="store_true",
                        help="Expose the original typed GradingOptions used by native effects; requires --local-resources")
    parser.add_argument("--battle-scene-profile", choices=("main-01-07",),
                        help="Explicitly deactivate only the verified scene's native BattleLauncher and UILoader roots; requires local resources, standardized bundles, and both exact scene/script bundles in the selection")
    args = parser.parse_args(argv)
    try:
        result = stage(args.game_dir, args.worker_exe, args.output, args.dry_run,
                       args.unity_player, args.stock_player_settings,
                       args.local_resources, args.resource_bundle_list,
                       args.standardize_asset_bundles, args.local_audio_options,
                       args.battle_scene_profile, args.local_avg_controller, args.local_grading_options,
                       args.disable_audio, args.resource_root, args.expected_resource_version, args.unpacked_resources)
    except (OSError, StageError) as error:
        print(json.dumps({"status": "failed", "engineReady": False,
                          "error": str(error)}, ensure_ascii=False), file=sys.stderr)
        return 1
    print(json.dumps({
        "status": result["status"], "engineReady": False, "executed": False,
        "output": result["output"], "sourceFileCount": result["sourceFileCount"],
        "sourceTotalBytes": result["sourceTotalBytes"],
        "manifest": None if args.dry_run else str(Path(result["output"]) / "stage-manifest.json"),
    }, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
