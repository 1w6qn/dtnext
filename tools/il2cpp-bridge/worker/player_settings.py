"""Build a new stock-f1 worker PlayerSettings, not a client-settings converter.

Format references are the installed UnityPy 1.25.4 implementations of
SerializedFile/SerializedType and ObjectReader.from_reader.  This intentionally
supports only little-endian serialized format 22, global 2021.3.39f1, Windows64,
without embedded type trees.  The 24-byte object record stores an offset relative
to data_offset; its byteSize is at record+16.  Strings use UTF-8 byte lengths and
four-byte alignment.  Only that byteSize and Object 1's reserved blob change.

The source's unparsed settings after the verified 68-byte prefix are discarded
for this separate worker.  They are never claimed to match the stock schema.
UnityPy is optional and is imported only when this explicit profile is built.
"""
from __future__ import annotations

import hashlib
import importlib.metadata
import json
import struct
from typing import Any


UNITY_VERSION = "2021.3.39f1"
UNITYPY_VERSION = "1.25.4"
SCHEMA_SHA256 = "e83030b3b05eb26727d143fd223de71d0db0fced31a565ba1bfd734b8fbfcc57"
MAX_ASSET_BYTES = 16 * 1024 * 1024
MAX_METADATA_BYTES = 1024 * 1024
MAX_TYPES = 256
MAX_OBJECTS = 4096
MAX_STRING_BYTES = 4096
SOURCE_OBJECT_BYTES = 772
PREFIX_BYTES = 68
OVERRIDES = {
    "defaultScreenWidth": 64, "defaultScreenHeight": 64,
    "defaultScreenWidthWeb": 64, "defaultScreenHeightWeb": 64,
    "runInBackground": True, "fullscreenMode": 3,
    # ScriptOnly for Error/Warning/Log retains messages and managed frames.
    # Assert and Exception keep Full native stacks. No log level is disabled.
    "bundleVersion": "worker-f1", "m_StackTraceTypes": [1, 2, 1, 1, 2],
    "targetPixelDensity": 30, "androidMaxAspectRatio": 2.0,
    # Repeating the product name here would break the worker identity check.
    "projectName": "WorkerLab",
}


class PlayerSettingsError(ValueError):
    pass


def _ensure(condition: bool, message: str) -> None:
    if not condition:
        raise PlayerSettingsError(message)


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class _Metadata:
    def __init__(self, data: bytes, end: int):
        self.data, self.end, self.position = data, end, 48

    def take(self, size: int) -> bytes:
        _ensure(0 <= size <= self.end - self.position, "Truncated serialized metadata")
        begin = self.position
        self.position += size
        return self.data[begin:self.position]

    def unpack(self, fmt: str):
        return struct.unpack(fmt, self.take(struct.calcsize(fmt)))

    def count(self, maximum: int, label: str) -> int:
        value, = self.unpack("<i")
        _ensure(0 <= value <= maximum, f"Unsupported {label} count: {value}")
        return value

    def cstring(self, maximum=MAX_STRING_BYTES) -> bytes:
        end = self.data.find(b"\0", self.position, min(self.end, self.position + maximum + 1))
        _ensure(end >= self.position, "Missing or oversized serialized metadata string")
        return self.take(end - self.position + 1)[:-1]

    def align(self) -> None:
        padding = (-self.position) % 4
        _ensure(self.take(padding) == bytes(padding), "Nonzero metadata alignment padding")


def _layout(data: bytes) -> dict[str, Any]:
    """Bound every variable-length metadata table before invoking UnityPy."""
    _ensure(isinstance(data, bytes), "PlayerSettings input must be immutable bytes")
    _ensure(48 <= len(data) <= MAX_ASSET_BYTES, "PlayerSettings asset must be 48 bytes to 16 MiB")
    _, _, version, _ = struct.unpack_from(">4I", data)
    _ensure(version == 22 and data[16:20] == b"\0" * 4,
            "Stock profile requires little-endian serialized format 22")
    metadata_size, file_size, data_offset, unknown = struct.unpack_from(">IQQQ", data, 20)
    end = 48 + metadata_size
    _ensure(file_size == len(data) and 0 < metadata_size <= MAX_METADATA_BYTES
            and end <= data_offset <= len(data) and data_offset % 4 == 0 and unknown == 0,
            "Invalid serialized file/metadata/data-offset bounds")
    reader = _Metadata(data, end)
    _ensure(reader.cstring(64) == UNITY_VERSION.encode("ascii"),
            f"Stock PlayerSettings supports only global {UNITY_VERSION}")
    platform, = reader.unpack("<i")
    _ensure(platform == 19, "Stock profile requires StandaloneWindows64 (19)")
    _ensure(reader.take(1) == b"\0", "Embedded type trees are not supported by this profile")
    type_count = reader.count(MAX_TYPES, "serialized type")
    _ensure(type_count > 0, "Serialized type table is empty")
    types = []
    for _ in range(type_count):
        class_id, stripped, script_index = reader.unpack("<iBh")
        _ensure(0 <= class_id and stripped in (0, 1) and script_index >= -1,
                "Unsupported serialized type record")
        if class_id == 114:
            reader.take(16)
        reader.take(16)
        types.append(class_id)
    objects = []
    path_ids = set()
    for _ in range(reader.count(MAX_OBJECTS, "serialized object")):
        reader.align()
        record_offset = reader.position
        path_id, relative, size, type_id = reader.unpack("<qqIi")
        _ensure(path_id > 0 and path_id not in path_ids, "Duplicate or nonpositive serialized path ID")
        path_ids.add(path_id)
        _ensure(0 <= type_id < len(types), "Serialized object type index is out of range")
        _ensure(0 <= relative <= len(data) - data_offset
                and size <= len(data) - data_offset - relative,
                "Serialized object extends outside the asset")
        _ensure(types[type_id] != 142, "AssetBundle containers are not supported by this profile")
        objects.append({"pathId": path_id, "start": data_offset + relative,
                        "size": size, "typeId": type_id, "classId": types[type_id],
                        "recordOffset": record_offset})
    nonempty = sorted((item for item in objects if item["size"]), key=lambda item: item["start"])
    _ensure(all(a["start"] + a["size"] <= b["start"] for a, b in zip(nonempty, nonempty[1:])),
            "Serialized object ranges overlap")
    for _ in range(reader.count(MAX_OBJECTS, "script")):
        reader.take(4)
        reader.align()
        reader.take(8)
    for _ in range(reader.count(MAX_TYPES, "external")):
        reader.cstring()
        reader.take(20)
        reader.cstring()
    _ensure(reader.count(MAX_TYPES, "reference type") == 0,
            "Reference-type metadata is not supported by this profile")
    reader.cstring()
    _ensure(reader.position == end, "Serialized metadata was not fully consumed")
    matches = [item for item in objects if item["classId"] == 129]
    _ensure(len(matches) == 1 and matches[0]["pathId"] == 1
            and matches[0]["size"] == SOURCE_OBJECT_BYTES,
            "Expected exactly PlayerSettings Object 1 with the verified 772-byte source layout")
    return {"objects": objects, "settings": matches[0], "dataOffset": data_offset}


def _prefix(raw: bytes, company: str, product: str) -> None:
    _ensure(len(raw) >= PREFIX_BYTES and all(raw[i] in (0, 1) for i in (16, 17, 18, 28)),
            "Invalid PlayerSettings prefix boolean/layout")
    _ensure(raw[19] == 0 and raw[29:32] == b"\0" * 3,
            "Invalid PlayerSettings prefix alignment")
    orientation, target = struct.unpack_from("<ii", raw, 20)
    frequency, = struct.unpack_from("<i", raw, 32)
    _ensure(0 <= orientation <= 5 and 0 <= target <= 3 and 0 <= frequency <= 1000,
            "Unsupported PlayerSettings prefix scalar range")
    for start, end, expected in ((36, 52, company), (52, 68, product)):
        encoded = expected.encode("utf8")
        size, = struct.unpack_from("<I", raw, start)
        _ensure(size == len(encoded) and raw[start + 4:start + 4 + size] == encoded
                and raw[start + 4 + size:end] == bytes(end - start - 4 - size),
                "PlayerSettings identity is not at the verified prefix offsets")


def _libraries():
    try:
        import UnityPy
        from UnityPy.helpers import TypeTreeHelper
        from UnityPy.streams import EndianBinaryReader, EndianBinaryWriter
        version = importlib.metadata.version("UnityPy")
    except (ImportError, importlib.metadata.PackageNotFoundError) as error:
        raise PlayerSettingsError(
            "--stock-player-settings requires optional UnityPy==1.25.4; "
            "install tools/il2cpp-bridge/worker/requirements.txt"
        ) from error
    _ensure(version == UNITYPY_VERSION,
            f"Stock PlayerSettings requires UnityPy=={UNITYPY_VERSION}; found {version}")
    return UnityPy, TypeTreeHelper, EndianBinaryReader, EndianBinaryWriter


def _schema(node):
    return {"type": node.m_Type, "name": node.m_Name, "size": node.m_ByteSize,
            "version": node.m_Version, "flags": node.m_MetaFlag,
            "children": [_schema(child) for child in node.m_Children]}


def build_stock_profile(source: bytes, isolated: bytes) -> tuple[bytes, dict[str, Any]]:
    """Return an in-memory worker asset and evidence; perform no filesystem writes."""
    layout = _layout(source)
    entry = layout["settings"]
    start, size = entry["start"], entry["size"]
    raw = source[start:start + size]
    _prefix(raw, "HyperGryph", "Arknights")
    _ensure(isinstance(isolated, bytes) and len(isolated) == len(source),
            "Isolated identity asset size differs from the source")
    isolated_raw = isolated[start:start + size]
    _prefix(isolated_raw, "DTNextLab_", "DTWorker_")
    expected = bytearray(source)
    expected[start + 40:start + 50] = b"DTNextLab_"
    expected[start + 56:start + 65] = b"DTWorker_"
    _ensure(bytes(expected) == isolated, "Identity input changes bytes outside the verified identity values")
    UnityPy, helper, Reader, Writer = _libraries()
    try:
        file = UnityPy.load(isolated).file
        _ensure(len(file.objects) == len(layout["objects"]), "UnityPy object table differs from bounded metadata")
        obj = file.objects[1]
        root = obj._get_typetree_node(None)
        schema_hash = _sha256(json.dumps(_schema(root), sort_keys=True, separators=(",", ":")).encode())
        _ensure(len(root.m_Children) == 154 and schema_hash == SCHEMA_SHA256,
                "Installed stock PlayerSettings release schema differs from the pinned schema")

        def defaults(node):
            if node.m_Type == "string":
                return ""
            if node.m_Type == "bool":
                return False
            if node.m_Children and node.m_Children[0].m_Type == "Array":
                return []
            if node.m_Type in helper.FUNCTION_WRITE_MAP:
                return 0
            _ensure(bool(node.m_Children), f"Unsupported stock schema type: {node.m_Type}")
            return {child.m_Name: defaults(child) for child in node.m_Children}

        values = defaults(root)
        reader = Reader(isolated_raw, endian="<")
        config = helper.TypeTreeConfig(True, file, False)
        preserved = []
        for child in root.m_Children:
            if child.m_Name == "defaultCursor":
                break
            values[child.m_Name] = helper.read_value(child, reader, config)
            preserved.append(child.m_Name)
        _ensure(reader.Position == PREFIX_BYTES, "Stock schema prefix is not the verified 68 bytes")
        _ensure(all(key in values for key in OVERRIDES), "Stock schema lacks a worker recipe field")
        values.update(OVERRIDES)
        writer = Writer(endian="<")
        helper.write_typetree(values, root, writer, file)
        body = writer.bytes
        _ensure(PREFIX_BYTES <= len(body) <= size and body[:PREFIX_BYTES] == isolated_raw[:PREFIX_BYTES],
                "Stock worker profile does not fit or changes the preserved prefix")
        check = Reader(body, endian="<")
        decoded = helper.read_typetree(root, check, byte_size=len(body), assetsfile=file)
        _ensure(check.Position == len(body) and decoded == values,
                "Stock worker profile failed full typed roundtrip")
        patched = bytearray(isolated)
        size_offset = entry["recordOffset"] + 16
        struct.pack_into("<I", patched, size_offset, len(body))
        patched[start:start + size] = body + bytes(size - len(body))
        result = bytes(patched)
        _ensure(result[:size_offset] == source[:size_offset]
                and result[size_offset + 4:start] == source[size_offset + 4:start]
                and result[start + size:] == source[start + size:],
                "Stock profile changed bytes outside Object 1 and its byteSize")
        after = UnityPy.load(result).file
        _ensure(set(after.objects) == set(file.objects), "Stock profile changed the object IDs")
        for item in layout["objects"]:
            old, new = file.objects[item["pathId"]], after.objects[item["pathId"]]
            _ensure(old.byte_start == new.byte_start == item["start"]
                    and old.class_id == new.class_id == item["classId"]
                    and old.byte_size == item["size"], "Stock profile changed an object offset/type")
            if item["pathId"] != 1:
                _ensure(old.byte_size == new.byte_size and old.get_raw_data() == new.get_raw_data(),
                        "Stock profile changed another object's bytes")
        _ensure(after.objects[1].byte_size == len(body)
                and after.objects[1].read_typetree() == values,
                "Stock profile asset did not decode to the worker recipe")
        for value in (b"DTNextLab_", b"DTWorker_"):
            _ensure(result.count(struct.pack("<I", len(value)) + value) == 1,
                    "Stock profile contains a duplicate serialized worker identity")
    except PlayerSettingsError:
        raise
    except Exception as error:
        raise PlayerSettingsError(f"Cannot build stock PlayerSettings: {type(error).__name__}: {error}") from error
    evidence = {
        "schemaVersion": 1, "name": "stock-global-f1-isolated-worker-v1", "experimental": True,
        "notLosslessClientSettingsConversion": True, "unityVersion": UNITY_VERSION,
        "serializedFormatVersion": 22, "targetPlatform": 19,
        "unityPyVersion": UNITYPY_VERSION, "stockSchemaSha256": schema_hash,
        "stockSchemaRoot": "ReleaseRootNode", "stockSchemaTopFieldCount": 154,
        "objectPathId": 1, "objectClassId": 129, "objectStart": start,
        "objectSizeMetadataOffset": size_offset,
        "sourceObjectBytes": size, "workerObjectBytes": len(body),
        "sourceObjectSha256": _sha256(raw), "identityPatchedObjectSha256": _sha256(isolated_raw),
        "workerObjectSha256": _sha256(body), "sourceFileSha256": _sha256(source),
        "workerFileSha256": _sha256(result), "wholeFileBytes": len(result),
        "preservedPrefixBytes": PREFIX_BYTES, "preservedPrefixFields": preserved,
        "fieldRecipe": {"baseline": "false/zero/empty stock release-tree fields",
                        "preservedPrefixValues": {key: values[key] for key in preserved},
                        "overrides": OVERRIDES},
        "allOtherObjectsPreserved": True, "allOtherObjectOffsetsPreserved": True,
        "fileBytesOutsideObjectAndSizeFieldPreserved": True,
        "note": "New settings for an independent worker; unparsed original settings are not converted or preserved. No ABI, Unity startup or battle execution success is asserted.",
    }
    return result, evidence
