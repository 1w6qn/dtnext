"""Disable native audio in an explicitly isolated stock-f1 worker asset.

Format reference: pinned UnityPy 1.25.4 SerializedFile/SerializedType,
ObjectReader.from_reader and the release AudioManager type tree. Format-22
object offsets are relative to dataOffset; object records are <qqIi. The
48-byte AudioManager has two empty aligned plugin strings, m_DisableAudio at
relative byte 40, m_VirtualizeEffects, alignment and the final DSP integer.

Only that verified bool changes. Metadata, object records, other settings and
every unrelated byte remain intact. This pure function performs no file I/O,
game execution, runtime initialization or resource-readiness assertion.
"""
from __future__ import annotations

import hashlib
import json
import struct
from typing import Any

import player_settings


UNITY_VERSION = player_settings.UNITY_VERSION
UNITYPY_VERSION = player_settings.UNITYPY_VERSION
SCHEMA_SHA256 = "557cb80021fca2cbb6494f9f8c0cfff86a307dae644f6c037fc17659ec61a6db"
# The observed global manager asset is below 1 MiB with a 48-byte AudioManager.
# These caps match the existing stock PlayerSettings reader's bounded headroom.
MAX_ASSET_BYTES = 16 * 1024 * 1024
MAX_METADATA_BYTES = 1024 * 1024
MAX_TYPES = 256
MAX_OBJECTS = 4096
MAX_SETTINGS_BYTES = 4096
AUDIO_BYTES = 48
DISABLE_AUDIO_OFFSET = 40


class AudioSettingsError(ValueError):
    pass


def _ensure(condition: bool, message: str) -> None:
    if not condition:
        raise AudioSettingsError(message)


def _hash(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _libraries():
    return player_settings._libraries()


def _layout(asset: bytes) -> dict[str, Any]:
    """Bound the stripped v22 tables before passing bytes to UnityPy."""
    _ensure(isinstance(asset, bytes), "Audio settings input must be immutable bytes")
    _ensure(48 <= len(asset) <= MAX_ASSET_BYTES, "Audio settings asset must be 48 bytes to 16 MiB")
    _ensure(struct.unpack_from(">I", asset, 8)[0] == 22 and asset[16:20] == bytes(4),
            "Audio settings require little-endian serialized format 22")
    metadata_size, file_size, data_offset, unknown = struct.unpack_from(">IQQQ", asset, 20)
    end = 48 + metadata_size
    _ensure(file_size == len(asset) and 0 < metadata_size <= MAX_METADATA_BYTES
            and end <= data_offset <= len(asset) and data_offset % 4 == 0 and unknown == 0,
            "Invalid audio settings file/metadata/data-offset bounds")
    reader = player_settings._Metadata(asset, end)
    _ensure(reader.cstring(64) == UNITY_VERSION.encode("ascii"),
            f"Audio settings require exact global {UNITY_VERSION}")
    _ensure(reader.unpack("<i")[0] == 19, "Audio settings require StandaloneWindows64 (19)")
    _ensure(reader.take(1) == bytes(1), "Embedded type trees are not supported")
    types = []
    for _ in range(reader.count(MAX_TYPES, "serialized type")):
        class_id, stripped, script_index = reader.unpack("<iBh")
        _ensure(class_id >= 0 and stripped in (0, 1) and script_index >= -1,
                "Unsupported serialized type record")
        if class_id == 114:
            reader.take(16)
        reader.take(16)
        types.append(class_id)
    _ensure(bool(types), "Serialized type table is empty")
    objects, path_ids = [], set()
    for _ in range(reader.count(MAX_OBJECTS, "serialized object")):
        reader.align()
        record = reader.position
        path_id, relative, size, type_id = reader.unpack("<qqIi")
        _ensure(path_id > 0 and path_id not in path_ids, "Duplicate or nonpositive serialized path ID")
        path_ids.add(path_id)
        _ensure(0 <= type_id < len(types), "Serialized object type index is out of range")
        _ensure(0 <= relative <= len(asset) - data_offset
                and size <= len(asset) - data_offset - relative, "Serialized object extends outside asset")
        _ensure(types[type_id] != 142, "AssetBundle containers are not supported")
        objects.append({"pathId": path_id, "start": data_offset + relative, "size": size,
                        "typeId": type_id, "classId": types[type_id], "recordOffset": record})
    ordered = sorted((o for o in objects if o["size"]), key=lambda o: o["start"])
    _ensure(all(a["start"] + a["size"] <= b["start"] for a, b in zip(ordered, ordered[1:])),
            "Serialized object ranges overlap")
    for _ in range(reader.count(MAX_OBJECTS, "script")):
        reader.take(4)
        reader.align()
        reader.take(8)
    for _ in range(reader.count(MAX_TYPES, "external")):
        reader.cstring()
        reader.take(20)
        reader.cstring()
    _ensure(reader.count(MAX_TYPES, "reference type") == 0, "Reference-type metadata is not supported")
    reader.cstring()
    _ensure(reader.position == end, "Serialized metadata was not fully consumed")
    settings = [o for o in objects if o["classId"] == 129]
    _ensure(len(settings) == 1 and 68 <= settings[0]["size"] <= MAX_SETTINGS_BYTES,
            "Exactly one bounded independent worker PlayerSettings is required")
    setting = settings[0]
    player_settings._prefix(asset[setting["start"]:setting["start"] + 68], "DTNextLab_", "DTWorker_")
    audio = [o for o in objects if o["classId"] == 11]
    _ensure(len(audio) == 1 and audio[0]["size"] == AUDIO_BYTES,
            "Exactly one 48-byte AudioManager is required")
    _ensure(asset[audio[0]["start"] + DISABLE_AUDIO_OFFSET] in (0, 1),
            "m_DisableAudio has a noncanonical bool value")
    return {"objects": objects, "audio": audio[0], "dataOffset": data_offset, "metadataEnd": end}


def disable_worker_audio(asset: bytes) -> tuple[bytes, dict[str, Any]]:
    """Return the verified one-bool worker transform and JSON evidence."""
    try:
        layout = _layout(asset)
        entry = layout["audio"]
        start = entry["start"]
        raw = asset[start:start + AUDIO_BYTES]
        UnityPy, helper, Reader, Writer = _libraries()
        file = UnityPy.load(asset).file
        _ensure(set(file.objects) == {o["pathId"] for o in layout["objects"]},
                "UnityPy object table differs from bounded metadata")
        obj = file.objects[entry["pathId"]]
        root = obj._get_typetree_node(None)
        schema_hash = _hash(json.dumps(player_settings._schema(root), sort_keys=True,
                                       separators=(",", ":")).encode())
        _ensure(len(root.m_Children) == 13 and schema_hash == SCHEMA_SHA256,
                "AudioManager release tree differs from the pinned schema")
        reader = Reader(raw, endian="<")
        values, positions = {}, {}
        config = helper.TypeTreeConfig(True, file, False)
        for child in root.m_Children:
            positions[child.m_Name] = reader.Position
            values[child.m_Name] = helper.read_value(child, reader, config)
        _ensure(reader.Position == AUDIO_BYTES and positions.get("m_DisableAudio") == DISABLE_AUDIO_OFFSET,
                "AudioManager field layout or object length differs")
        _ensure(values == obj.read_typetree() and type(values.get("m_DisableAudio")) is bool,
                "AudioManager full typed decode disagrees")
        writer = Writer(endian="<")
        helper.write_typetree(values, root, writer, file)
        _ensure(writer.bytes == raw, "AudioManager source failed exact typed roundtrip")
        before = values["m_DisableAudio"]
        values["m_DisableAudio"] = True
        writer = Writer(endian="<")
        helper.write_typetree(values, root, writer, file)
        body = writer.bytes
        _ensure(len(body) == AUDIO_BYTES, "AudioManager typed transform changed its size")
        changed = [i for i, (old, new) in enumerate(zip(raw, body)) if old != new]
        _ensure(changed == ([] if before else [DISABLE_AUDIO_OFFSET]),
                "AudioManager transform changed fields outside m_DisableAudio")
        offset = start + DISABLE_AUDIO_OFFSET
        if before:
            result = asset
        else:
            result = asset[:offset] + bytes([1]) + asset[offset + 1:]
        _ensure(result[start:start + AUDIO_BYTES] == body and len(result) == len(asset)
                and result[:offset] == asset[:offset] and result[offset + 1:] == asset[offset + 1:],
                "AudioManager transform changed unrelated bytes")
        _ensure(_layout(result) == layout and result[:layout["dataOffset"]] == asset[:layout["dataOffset"]],
                "AudioManager transform changed serialized metadata or object records")
        after = UnityPy.load(result).file
        _ensure(set(after.objects) == set(file.objects), "AudioManager transform changed object IDs")
        for row in layout["objects"]:
            old, new = file.objects[row["pathId"]], after.objects[row["pathId"]]
            _ensure(old.byte_start == new.byte_start == row["start"]
                    and old.byte_size == new.byte_size == row["size"]
                    and old.class_id == new.class_id == row["classId"],
                    "AudioManager transform changed object offsets, sizes or types")
            if row["pathId"] != entry["pathId"]:
                _ensure(old.get_raw_data() == new.get_raw_data(), "AudioManager transform changed another object")
        _ensure(after.objects[entry["pathId"]].read_typetree() == values,
                "AudioManager output failed full typed roundtrip")
        return result, {
            "schemaVersion": 1, "profileName": "stock-global-f1-worker-disable-audio-v1",
            "unityVersion": UNITY_VERSION, "unityPyVersion": UNITYPY_VERSION,
            "serializedFormatVersion": 22, "targetPlatform": 19, "stockSchemaSha256": schema_hash,
            "workerIdentity": {"companyName": "DTNextLab_", "productName": "DTWorker_"},
            "audioObjectPathId": entry["pathId"], "audioObjectStart": start, "audioObjectBytes": AUDIO_BYTES,
            "fieldName": "m_DisableAudio", "fieldRelativeOffset": DISABLE_AUDIO_OFFSET, "fieldOffset": offset,
            "sourceDisableAudio": before, "targetDisableAudio": True, "changedSerializedBytes": len(changed),
            "sourceFileSha256": _hash(asset), "outputFileSha256": _hash(result),
            "sourceObjectSha256": _hash(raw), "outputObjectSha256": _hash(body),
            "metadataPreserved": True, "allOtherObjectsPreserved": True, "allObjectOffsetsPreserved": True,
            "fileBytesOutsideFieldPreserved": True, "typedRoundtripVerified": True,
            "note": "Owned worker configuration only; no claim that animation or audio assets are unloaded.",
        }
    except AudioSettingsError:
        raise
    except Exception as error:
        raise AudioSettingsError(f"Cannot disable worker audio: {type(error).__name__}: {error}") from error
