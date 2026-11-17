"""Expose verified local options in an independent worker asset.

Format reference: installed UnityPy 1.25.4 SerializedFile/SerializedType,
ObjectReader.from_reader, and stock ResourceManager/MonoScript release trees.
Only global 2021.3.39f1, little-endian serialized format 22, Windows64, and
stripped type trees are supported. Object offsets are relative to data_offset;
v22 object records are <qqIi. Aligned strings count UTF-8 bytes, not characters.

The native GlobalOptionsHolder field sequence is pinned by its MonoScript
properties hash, not its path ID. By default only resource/db/lua options are
exported. Explicit include_audio_options also exposes the typed _audioOptions
reference. Its original AudioMixerHolder/mixer PPtrs remain in the unmodified
source asset; no audio configuration or graph is reconstructed. Explicit
include_avg_controller exports the original complete AVGController prefab
reference after checking its native AVG source, script hash and root identity.
Neither optional graph is reconstructed or modified. The manager
blob is appended, then only its object record and header fileSize are updated.
No file is written and no game is executed.
"""
from __future__ import annotations

import hashlib
import importlib.metadata
import json
import struct
from typing import Any


UNITY_VERSION = "2021.3.39f1"
UNITYPY_VERSION = "1.25.4"
# Current real files: <=9.6 MiB, <=17,501 objects, <=420,281 metadata bytes.
# Caps leave bounded headroom without feeding unchecked counts to UnityPy.
MAX_ASSET_BYTES = 64 * 1024 * 1024
MAX_METADATA_BYTES = 4 * 1024 * 1024
MAX_OBJECTS = 65536
MAX_TYPES = 4096
MAX_STRING_BYTES = 4096
MAX_CONTAINER_ENTRIES = 16384
MAX_DEPENDENCIES = 32768
MAX_MANAGER_BYTES = 4 * 1024 * 1024
HOLDER_PROPERTIES_HASH = "475510841ae222c09f1cbae0d1c79e01"
HOLDER_TYPE = ("Torappu", "GlobalOptionsHolder", "Assembly-CSharp.dll")
HOLDER_FIELDS = (
    "_globalOptions", "_logOptions", "_resourceOptions", "_dbOptions",
    "_audioOptions", "_networkOptions", "_sdkOptions", "_luaOptions",
    "_basicUIOptions", "_gradingOptions",
)
OPTIONS = (
    ("_resourceOptions", "dtnext-worker/resource-options",
     ("Torappu.Resource", "ResourceOptions", "Torappu.Common.dll")),
    ("_dbOptions", "dtnext-worker/db-options", ("Torappu.DB", "DBOptions", "Assembly-CSharp.dll")),
    ("_luaOptions", "dtnext-worker/lua-options", ("Torappu.Lua", "LuaOptions", "Assembly-CSharp.dll")),
)
AUDIO_OPTION = (
    "_audioOptions", "dtnext-worker/audio-options",
    ("Torappu.Audio", "AudioOptions", "Assembly-CSharp.dll"),
)
GRADING_OPTION = (
    "_gradingOptions", "dtnext-worker/grading-options",
    ("Torappu.Grading", "GradingOptions", "Assembly-CSharp.dll"),
)
AVG_CONTROLLER_ALIAS = "dtnext-worker/avg-controller"
AVG_TYPE = ("Torappu.AVG", "AVG", "Assembly-CSharp.dll")
AVG_PROPERTIES_HASH = "2953142c5aea2c4247aec3615db16202"
AVG_CONTROLLER_TYPE = ("Torappu.AVG", "AVGController", "Assembly-CSharp.dll")


class LocalOptionsError(ValueError):
    pass


def _ensure(condition: bool, message: str) -> None:
    if not condition:
        raise LocalOptionsError(message)


def _hash(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class _Reader:
    def __init__(self, data: bytes, start: int = 0, end: int | None = None):
        self.data, self.position = data, start
        self.end = len(data) if end is None else end

    def take(self, size: int) -> bytes:
        _ensure(0 <= size <= self.end - self.position, "Truncated local options serialized data")
        start = self.position
        self.position += size
        return self.data[start:self.position]

    def unpack(self, fmt: str):
        return struct.unpack(fmt, self.take(struct.calcsize(fmt)))

    def align(self, boundary: int = 4) -> None:
        size = (-self.position) % boundary
        _ensure(self.take(size) == bytes(size), "Nonzero serialized alignment padding")

    def count(self, cap: int, label: str) -> int:
        value, = self.unpack("<i")
        _ensure(0 <= value <= cap, f"Unsupported {label} count: {value}")
        return value

    def cstring(self, cap: int = MAX_STRING_BYTES) -> str:
        end = self.data.find(b"\0", self.position, min(self.end, self.position + cap + 1))
        _ensure(end >= self.position, "Missing or oversized serialized metadata string")
        raw = self.take(end - self.position + 1)[:-1]
        return raw.decode("utf-8", errors="strict")

    def string(self) -> str:
        size = self.count(MAX_STRING_BYTES, "string byte")
        value = self.take(size).decode("utf-8", errors="strict")
        self.align()
        return value

    def pointer(self, external_count: int) -> dict[str, int]:
        file_id, path_id = self.unpack("<iq")
        _ensure(0 <= file_id <= external_count and path_id >= 0
                and (path_id != 0 or file_id == 0), "Invalid serialized PPtr")
        return {"m_FileID": file_id, "m_PathID": path_id}


def _layout(data: bytes, label: str) -> dict[str, Any]:
    _ensure(isinstance(data, bytes), f"{label} must be immutable bytes")
    _ensure(48 <= len(data) <= MAX_ASSET_BYTES, f"{label} must be 48 bytes to 64 MiB")
    _ensure(struct.unpack_from(">I", data, 8)[0] == 22 and data[16:20] == bytes(4),
            f"{label} requires little-endian serialized format 22")
    size, file_size, offset, unknown = struct.unpack_from(">IQQQ", data, 20)
    end = 48 + size
    _ensure(file_size == len(data) and 0 < size <= MAX_METADATA_BYTES
            and end <= offset <= len(data) and offset % 4 == 0 and unknown == 0,
            f"{label} has invalid file/metadata/data-offset bounds")
    reader = _Reader(data, 48, end)
    _ensure(reader.cstring(64) == UNITY_VERSION, f"{label} requires exact global {UNITY_VERSION}")
    _ensure(reader.unpack("<i")[0] == 19, f"{label} requires StandaloneWindows64 (19)")
    _ensure(reader.take(1) == b"\0", f"{label} embedded type trees are not supported")
    types = []
    for _ in range(reader.count(MAX_TYPES, "serialized type")):
        class_id, stripped, script_index = reader.unpack("<iBh")
        _ensure(class_id >= 0 and stripped in (0, 1) and script_index >= -1,
                "Unsupported serialized type record")
        if class_id == 114:
            reader.take(16)
        reader.take(16)
        types.append(class_id)
    _ensure(bool(types), f"{label} serialized type table is empty")
    objects = {}
    for _ in range(reader.count(MAX_OBJECTS, "serialized object")):
        reader.align()
        record = reader.position
        path_id, relative, count, type_id = reader.unpack("<qqIi")
        _ensure(path_id > 0 and path_id not in objects, "Duplicate or nonpositive serialized path ID")
        _ensure(0 <= type_id < len(types), "Serialized object type index is out of range")
        _ensure(0 <= relative <= len(data) - offset and count <= len(data) - offset - relative,
                "Serialized object extends outside the asset")
        _ensure(types[type_id] != 142, "AssetBundle containers are not supported")
        objects[path_id] = {"pathId": path_id, "start": offset + relative, "size": count,
                            "typeId": type_id, "classId": types[type_id], "recordOffset": record}
    ranges = sorted((o for o in objects.values() if o["size"]), key=lambda o: o["start"])
    _ensure(all(a["start"] + a["size"] <= b["start"] for a, b in zip(ranges, ranges[1:])),
            "Serialized object ranges overlap")
    for _ in range(reader.count(MAX_OBJECTS, "script")):
        reader.take(4)
        reader.align()
        reader.take(8)
    externals = []
    for _ in range(reader.count(MAX_TYPES, "external")):
        reader.cstring()
        reader.take(20)
        externals.append(reader.cstring())
    _ensure(reader.count(MAX_TYPES, "reference type") == 0, "Reference-type metadata is not supported")
    reader.cstring()
    _ensure(reader.position == end, f"{label} metadata was not fully consumed")
    return {"name": label, "data": data, "objects": objects,
            "externals": externals, "dataOffset": offset}


def _raw(file, obj):
    return file["data"][obj["start"]:obj["start"] + obj["size"]]


def _external(file, file_id: int) -> str:
    _ensure(1 <= file_id <= len(file["externals"]), "External PPtr file ID is out of range")
    name = file["externals"][file_id - 1]
    _ensure(name in ("globalgamemanagers.assets", "sharedassets1.assets"),
            f"Local options PPtr references an unsupported external: {name!r}")
    return name


def _resolve(file, pointer, files):
    name = file["name"] if pointer["m_FileID"] == 0 else _external(file, pointer["m_FileID"])
    _ensure(name in files, f"Missing explicit local options asset bytes: {name}")
    target = files[name]
    obj = target["objects"].get(pointer["m_PathID"])
    _ensure(obj is not None, f"Local options PPtr path ID is missing in {name}")
    return target, obj


def _mono_script(file, obj, files):
    _ensure(obj["classId"] == 114 and obj["size"] >= 32, "Expected a MonoBehaviour option object")
    raw = _raw(file, obj)
    reader = _Reader(raw)
    game_object = reader.pointer(len(file["externals"]))
    _ensure(reader.take(1) in (b"\0", b"\1"), "Invalid MonoBehaviour enabled flag")
    reader.align()
    script_ref = reader.pointer(len(file["externals"]))
    name = reader.string()
    script_file, script_obj = _resolve(file, script_ref, files)
    _ensure(script_obj["classId"] == 115, "MonoBehaviour m_Script does not target a MonoScript")
    script_reader = _Reader(_raw(script_file, script_obj))
    script_name = script_reader.string()
    execution_order, = script_reader.unpack("<i")
    properties_hash = script_reader.take(16).hex()
    class_name, namespace, assembly = (script_reader.string() for _ in range(3))
    _ensure(script_reader.position == script_reader.end, "MonoScript has an unsupported trailing layout")
    return {"type": (namespace, class_name, assembly), "name": name,
            "gameObject": game_object, "customOffset": reader.position,
            "scriptPPtr": script_ref,
            "scriptFile": script_file["name"], "scriptPathId": script_obj["pathId"],
            "scriptName": script_name, "propertiesHash": properties_hash,
            "executionOrder": execution_order}


def _resource_tree(raw: bytes, external_count: int) -> dict:
    _ensure(len(raw) <= MAX_MANAGER_BYTES, "ResourceManager blob exceeds 4 MiB")
    reader = _Reader(raw)
    container = []
    for _ in range(reader.count(MAX_CONTAINER_ENTRIES, "resource container")):
        container.append((reader.string(), reader.pointer(external_count)))
    dependencies, total = [], 0
    for _ in range(reader.count(MAX_DEPENDENCIES, "dependent asset")):
        pointer = reader.pointer(external_count)
        count = reader.count(MAX_DEPENDENCIES, "dependency")
        total += count
        _ensure(total <= MAX_DEPENDENCIES, "Resource dependency total exceeds the limit")
        dependencies.append({"m_Object": pointer,
                             "m_Dependencies": [reader.pointer(external_count) for _ in range(count)]})
    _ensure(reader.position == reader.end, "ResourceManager has an unsupported trailing layout")
    return {"m_Container": container, "m_DependentAssets": dependencies}


def _encode_resource_tree(tree) -> bytes:
    body = bytearray(struct.pack("<i", len(tree["m_Container"])))

    def pointer(value):
        body.extend(struct.pack("<iq", value["m_FileID"], value["m_PathID"]))

    for name, value in tree["m_Container"]:
        encoded = name.encode("utf8")
        body.extend(struct.pack("<i", len(encoded)) + encoded)
        body.extend(bytes((-len(body)) % 4))
        pointer(value)
    body.extend(struct.pack("<i", len(tree["m_DependentAssets"])))
    for row in tree["m_DependentAssets"]:
        pointer(row["m_Object"])
        body.extend(struct.pack("<i", len(row["m_Dependencies"])))
        for value in row["m_Dependencies"]:
            pointer(value)
    return bytes(body)


def _unitypy():
    try:
        import UnityPy
        version = importlib.metadata.version("UnityPy")
    except (ImportError, importlib.metadata.PackageNotFoundError) as error:
        raise LocalOptionsError("Local options export requires existing optional UnityPy==1.25.4") from error
    _ensure(version == UNITYPY_VERSION, f"Local options export requires UnityPy=={UNITYPY_VERSION}; found {version}")
    return UnityPy


def _avg_prefab(scene, options, files, candidates):
    _ensure(len(candidates) == 1, f"Expected exactly one typed Torappu.AVG.AVG; found {len(candidates)}")
    source, source_info = candidates[0]
    _ensure(source_info["propertiesHash"] == AVG_PROPERTIES_HASH,
            "AVG properties hash differs from the verified _prefab layout")
    _ensure(source["size"] == source_info["customOffset"] + 12,
            "AVG field layout differs from the verified single _prefab PPtr")
    reader = _Reader(_raw(scene, source), source_info["customOffset"])
    reference = reader.pointer(len(scene["externals"]))
    root_file, root = _resolve(scene, reference, files)
    _ensure(root_file is options, "AVG _prefab must reference explicit sharedassets1.assets")
    _ensure(root["classId"] == 1, "AVG _prefab must reference a native UnityEngine.GameObject")
    reader = _Reader(_raw(root_file, root))
    components = [{"component": reader.pointer(len(root_file["externals"]))}
                  for _ in range(reader.count(MAX_OBJECTS, "GameObject component"))]
    layer, = reader.unpack("<i")
    name, tag = reader.string(), reader.unpack("<H")[0]
    active = reader.take(1)
    _ensure(active in (b"\0", b"\1") and reader.position == reader.end,
            "AVG GameObject has an unsupported field layout")
    _ensure(name == "AVGController", "AVG prefab GameObject name differs from AVGController")
    tree = {"m_Component": components, "m_Layer": layer, "m_Name": name,
            "m_Tag": tag, "m_IsActive": active == b"\1"}
    component_ids, transforms, controllers = set(), [], []
    for row in components:
        pointer = row["component"]
        _ensure(pointer["m_FileID"] == 0 and pointer["m_PathID"] not in component_ids,
                "AVG root must have distinct local component references")
        component_ids.add(pointer["m_PathID"])
        component_file, component = _resolve(root_file, pointer, files)
        _ensure(component_file is root_file, "AVG root component escaped the original prefab asset")
        if component["classId"] == 4:
            transforms.append(component)
        elif component["classId"] == 114:
            info = _mono_script(component_file, component, files)
            if info["type"] == AVG_CONTROLLER_TYPE:
                controllers.append((component, info))
    _ensure(len(transforms) == 1, "AVG prefab root must have exactly one native Transform")
    _ensure(len(controllers) == 1, "AVG prefab root must have exactly one typed Torappu.AVG.AVGController")
    controller, controller_info = controllers[0]
    root_pointer = {"m_FileID": 0, "m_PathID": root["pathId"]}
    _ensure(controller_info["gameObject"] == root_pointer,
            "AVGController component does not belong to the original prefab root")
    transform = transforms[0]
    reader = _Reader(_raw(root_file, transform))
    transform_tree = {"m_GameObject": reader.pointer(len(root_file["externals"])),
                      "m_LocalRotation": dict(zip(("x", "y", "z", "w"), reader.unpack("<4f"))),
                      "m_LocalPosition": dict(zip(("x", "y", "z"), reader.unpack("<3f"))),
                      "m_LocalScale": dict(zip(("x", "y", "z"), reader.unpack("<3f")))}
    children = [reader.pointer(len(root_file["externals"]))
                for _ in range(reader.count(MAX_OBJECTS, "Transform child"))]
    father = reader.pointer(len(root_file["externals"]))
    transform_tree.update(m_Children=children, m_Father=father)
    _ensure(reader.position == reader.end and transform_tree["m_GameObject"] == root_pointer,
            "AVG root Transform has an unsupported layout or GameObject reference")
    _ensure(father == {"m_FileID": 0, "m_PathID": 0}, "AVG prefab Transform must have no parent")
    for child in children:
        _ensure(child["m_FileID"] == 0, "AVG prefab root child must stay in the original sharedassets1 asset")
        _, child_object = _resolve(root_file, child, files)
        _ensure(child_object["classId"] in (4, 224), "AVG root child does not target a Transform")
    exported = {"field": "_prefab", "alias": AVG_CONTROLLER_ALIAS, "pathId": root["pathId"],
                "type": "UnityEngine.GameObject", "assembly": "UnityEngine.CoreModule.dll",
                "nativeClassId": 1, "name": name, "sourcePPtr": reference,
                "objectSha256": _hash(_raw(root_file, root)),
                "sourceComponentPathId": source["pathId"],
                "sourceComponentType": ".".join(AVG_TYPE[:2]),
                "sourceComponentMonoScriptPathId": source_info["scriptPathId"],
                "sourceComponentPropertiesHash": source_info["propertiesHash"],
                "rootControllerType": ".".join(AVG_CONTROLLER_TYPE[:2]),
                "rootControllerAssembly": AVG_CONTROLLER_TYPE[2],
                "rootControllerPathId": controller["pathId"],
                "rootControllerMonoScriptPathId": controller_info["scriptPathId"],
                "rootTransformPathId": transform["pathId"], "rootChildCount": len(children)}
    verification = {"source": source, "sourceInfo": source_info, "root": root, "rootTree": tree,
                    "transform": transform, "transformTree": transform_tree,
                    "controller": controller, "controllerInfo": controller_info}
    return exported, verification


def _verify_avg_prefab(UnityPy, files, verification):
    decoded = {}

    def native(file, obj):
        if file["name"] not in decoded:
            decoded[file["name"]] = UnityPy.load(file["data"]).file
        result = decoded[file["name"]].objects[obj["pathId"]]
        _ensure(result.byte_start == obj["start"] and result.byte_size == obj["size"]
                and result.get_raw_data() == _raw(file, obj),
                "AVG source object failed independent UnityPy metadata/raw-byte verification")
        return result

    scene, options = files["level4"], files["sharedassets1.assets"]
    root = native(options, verification["root"])
    transform = native(options, verification["transform"])
    _ensure(root.type.name == "GameObject" and root.read_typetree() == verification["rootTree"],
            "AVG prefab root failed independent UnityPy GameObject verification")
    _ensure(transform.type.name == "Transform" and transform.read_typetree() == verification["transformTree"],
            "AVG prefab root failed independent UnityPy Transform verification")
    for file, key, info_key in ((scene, "source", "sourceInfo"),
                                (options, "controller", "controllerInfo")):
        obj, info = verification[key], verification[info_key]
        component = native(file, obj)
        # Custom game fields are decoded by the explicitly pinned layout, not
        # by pretending UnityPy's stock MonoBehaviour tree describes them.
        base = component.read_typetree(check_read=False)
        _ensure(component.type.name == "MonoBehaviour" and base["m_GameObject"] == info["gameObject"]
                and base["m_Script"] == info["scriptPPtr"] and base["m_Name"] == info["name"],
                "AVG native component failed independent UnityPy base-field verification")
        script_file = files[info["scriptFile"]]
        script_obj = script_file["objects"][info["scriptPathId"]]
        script = native(script_file, script_obj)
        values = script.read_typetree()
        _ensure(script.type.name == "MonoScript"
                and (values["m_Namespace"], values["m_ClassName"], values["m_AssemblyName"]) == info["type"]
                and bytes(values["m_PropertiesHash"][f"bytes[{i}]"] for i in range(16)).hex() == info["propertiesHash"],
                "AVG native script failed independent UnityPy identity/hash verification")


def build_local_options_aliases(globalgamemanagers: bytes, level4: bytes,
                                sharedassets1: bytes, script_assets: bytes, *,
                                include_audio_options: bool = False,
                                include_avg_controller: bool = False,
                                include_grading_options: bool = False) -> tuple[bytes, dict[str, Any]]:
    """Return patched managers and evidence. Inputs are explicit, immutable bytes.

    script_assets is globalgamemanagers.assets: all relevant m_Script references
    point there in this build. It is required to verify actual class identity.
    Audio export is explicit and does not enable an audio engine or change its
    configuration. The source ScriptableObject and all transitive PPtrs remain
    byte-for-byte in the explicitly supplied, unmodified sharedassets1 asset.
    AVG export references the original full GameObject prefab from the pinned
    native AVG._prefab field; no camera, button, component or child is rebuilt.
    """
    try:
        _ensure(type(include_audio_options) is bool, "include_audio_options must be a bool")
        _ensure(type(include_avg_controller) is bool, "include_avg_controller must be a bool")
        _ensure(type(include_grading_options) is bool, "include_grading_options must be a bool")
        selected_options = (OPTIONS + ((AUDIO_OPTION,) if include_audio_options else ())
                            + ((GRADING_OPTION,) if include_grading_options else ()))
        files = {name: _layout(data, name) for name, data in (
            ("globalgamemanagers", globalgamemanagers), ("level4", level4),
            ("sharedassets1.assets", sharedassets1), ("globalgamemanagers.assets", script_assets))}
        managers, scene, options = (files[n] for n in ("globalgamemanagers", "level4", "sharedassets1.assets"))
        holders, avg_sources = [], []
        for obj in scene["objects"].values():
            if obj["classId"] == 114:
                info = _mono_script(scene, obj, files)
                if info["type"] == HOLDER_TYPE:
                    holders.append((obj, info))
                if include_avg_controller and info["type"] == AVG_TYPE:
                    avg_sources.append((obj, info))
        _ensure(len(holders) == 1, f"Expected exactly one typed GlobalOptionsHolder; found {len(holders)}")
        holder, info = holders[0]
        _ensure(info["propertiesHash"] == HOLDER_PROPERTIES_HASH,
                "GlobalOptionsHolder properties hash differs from the verified field layout")
        _ensure(holder["size"] == info["customOffset"] + 12 * len(HOLDER_FIELDS),
                "GlobalOptionsHolder field count/layout differs from the verified ten PPtrs")
        reader = _Reader(_raw(scene, holder), info["customOffset"])
        refs = {field: reader.pointer(len(scene["externals"])) for field in HOLDER_FIELDS}
        exported = []
        for field, alias, identity in selected_options:
            target_file, target = _resolve(scene, refs[field], files)
            _ensure(target_file is options, f"{field} must reference explicit sharedassets1.assets")
            target_info = _mono_script(target_file, target, files)
            _ensure(target_info["type"] == identity,
                    f"{field} actual MonoScript type differs: {target_info['type']!r}")
            _ensure(target_info["gameObject"] == {"m_FileID": 0, "m_PathID": 0},
                    f"{field} is attached to a scene object, not a local ScriptableObject")
            exported.append({"field": field, "alias": alias, "pathId": target["pathId"],
                             "type": ".".join(identity[:2]), "assembly": identity[2],
                             "sourcePPtr": refs[field], "objectSha256": _hash(_raw(options, target)),
                             "monoScriptPathId": target_info["scriptPathId"],
                             "monoScriptPropertiesHash": target_info["propertiesHash"]})
        _ensure(len({row["pathId"] for row in exported}) == len(selected_options),
                "Options must reference distinct objects")
        avg_verification = None
        if include_avg_controller:
            avg_export, avg_verification = _avg_prefab(scene, options, files, avg_sources)
            exported.append(avg_export)
        matches = [o for o in managers["objects"].values() if o["classId"] == 147]
        _ensure(len(matches) == 1, f"Expected exactly one ResourceManager object; found {len(matches)}")
        manager = matches[0]
        file_ids = [i + 1 for i, name in enumerate(managers["externals"]) if name == "sharedassets1.assets"]
        _ensure(len(file_ids) == 1, "Expected one exact sharedassets1.assets external in globalgamemanagers")
        file_id = file_ids[0]
        old_raw = _raw(managers, manager)
        tree = _resource_tree(old_raw, len(managers["externals"]))
        _ensure(_encode_resource_tree(tree) == old_raw, "ResourceManager failed exact original byte roundtrip")
        aliases = {row["alias"].casefold() for row in exported}
        _ensure(not any(name.casefold() in aliases for name, _ in tree["m_Container"]),
                "ResourceManager already contains a requested local options alias")
        _ensure(len(tree["m_Container"]) + len(exported) <= MAX_CONTAINER_ENTRIES,
                "Resource container has no room for the requested aliases")
        for row in exported:
            tree["m_Container"].append((row["alias"], {"m_FileID": file_id, "m_PathID": row["pathId"]}))
        body = _encode_resource_tree(tree)
        _ensure(len(body) <= MAX_MANAGER_BYTES, "Patched ResourceManager blob exceeds 4 MiB")
        start = (len(globalgamemanagers) + 7) // 8 * 8
        result = bytearray(globalgamemanagers) + bytes(start - len(globalgamemanagers)) + body
        struct.pack_into("<qI", result, manager["recordOffset"] + 8, start - managers["dataOffset"], len(body))
        struct.pack_into(">Q", result, 24, len(result))
        result = bytes(result)
        _ensure(len(result) <= MAX_ASSET_BYTES, "Patched managers asset exceeds 64 MiB")
        after = _layout(result, "globalgamemanagers")
        _ensure(set(after["objects"]) == set(managers["objects"]), "Local options export changed object IDs")
        expected = bytearray(globalgamemanagers)
        struct.pack_into(">Q", expected, 24, len(result))
        struct.pack_into("<qI", expected, manager["recordOffset"] + 8,
                         start - managers["dataOffset"], len(body))
        _ensure(result[:len(globalgamemanagers)] == bytes(expected), "Local options export changed unrelated original bytes")
        for path_id, old in managers["objects"].items():
            new = after["objects"][path_id]
            if path_id != manager["pathId"]:
                _ensure(old == new and _raw(managers, old) == _raw(after, new), "Local options export changed another object")
        UnityPy = _unitypy()
        if avg_verification is not None:
            _verify_avg_prefab(UnityPy, files, avg_verification)
        decoded = UnityPy.load(result).file
        _ensure(len(decoded.objects) == len(after["objects"]), "UnityPy object table differs from bounded metadata")
        _ensure(decoded.objects[manager["pathId"]].type.name == "ResourceManager"
                and decoded.objects[manager["pathId"]].read_typetree() == tree,
                "Patched ResourceManager failed independent UnityPy typed roundtrip")
        evidence = {
            "schemaVersion": 1, "name": "verified-local-options-aliases-v1", "experimental": True,
            "unityVersion": UNITY_VERSION, "serializedFormatVersion": 22, "unityPyVersion": UNITYPY_VERSION,
            "sourceFiles": {name: {"bytes": len(f["data"]), "sha256": _hash(f["data"])} for name, f in files.items()},
            "sourceHolderPathId": holder["pathId"], "holderMonoScriptPathId": info["scriptPathId"],
            "holderPropertiesHash": info["propertiesHash"], "holderFieldLayout": list(HOLDER_FIELDS),
            "resourceManagerPathId": manager["pathId"], "sharedAssetsFileId": file_id,
            "aliases": exported, "appendedBlobOffset": start, "appendedBlobBytes": len(body),
            "resourceManagerSourceSha256": _hash(old_raw), "resourceManagerPatchedSha256": _hash(body),
            "patchedFileSha256": _hash(result), "patchedFileBytes": len(result),
            "allOtherObjectBytesPreserved": True, "allOtherObjectOffsetsPreserved": True,
            "originalBytesExceptManagerRecordAndFileSizePreserved": True,
            "audioOptionsExported": include_audio_options,
            "gradingOptionsExported": include_grading_options,
            "gradingOptionsSource": next((dict(row, sourceFile="sharedassets1.assets",
                                                sourceFileSha256=_hash(sharedassets1),
                                                originalTransitivePPtrsPreserved=True)
                                          for row in exported if row["field"] == "_gradingOptions"), None),
            "avgControllerPrefabExported": include_avg_controller,
            "avgControllerPrefabSource": (dict(avg_export, sourceFile="sharedassets1.assets",
                                               sourceFileSha256=_hash(sharedassets1),
                                               originalTransitivePPtrsPreserved=True,
                                               unityPyIdentityAndRootVerified=True,
                                               prefabGraphReconstructed=False,
                                               nativeExecutionTested=False)
                                           if include_avg_controller else None),
            "audioOptionsSource": next((dict(row, sourceFile="sharedassets1.assets",
                                              sourceFileSha256=_hash(sharedassets1),
                                              originalTransitivePPtrsPreserved=True)
                                        for row in exported if row["field"] == "_audioOptions"), None),
            "sdkOrNetworkOptionsExported": False, "engineReady": False,
            "note": ("Exports verified local configuration references and, when requested, the original AVG prefab reference; "
                     "no prefab is reconstructed, no native execution, AB/DB/Lua initialization, comprehensive safety audit or battle readiness is asserted."),
        }
        json.dumps(evidence)
        return result, evidence
    except LocalOptionsError:
        raise
    except Exception as error:
        raise LocalOptionsError(f"Cannot export local options: {type(error).__name__}: {error}") from error
