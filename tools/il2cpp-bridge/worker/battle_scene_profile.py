"""Opt-in, offline profile of the one verified 2021.3.39f1 battle scene.

Inputs are already-standardized immutable UnityFS bytes. Actual external
MonoScript identities select two GameObjects; path IDs are never guessed.
Only their m_IsActive bytes may change. No SerializedFile is saved, no source
path is opened, and no Unity/game process is started by this module.
"""
from __future__ import annotations

import copy
from dataclasses import replace
import hashlib
import importlib.metadata
from typing import Any

from bundle_codec import _parse, _pack, standardize_bundle, BundleCodecError


PROFILE_NAME = "main-01-07"
UNITY_VERSION = "2021.3.39f1"
SCENE_KEY = "scenes/obt/main/level_main_01-07/level_main_01-07"
SCENE_BUNDLE_NAME = SCENE_KEY + ".ab"
SCRIPT_BUNDLE_NAME = "anon/bac85f8fe65f27a2b7ea13fff6de62e8.bin"
TARGETS = frozenset(("Torappu.Battle.BattleLauncher", "Torappu.Battle.UI.UILoader"))
PROTECTED = frozenset(("Torappu.Battle.BattleController", "Torappu.Battle.Map",
                       "Torappu.Battle.BattleFactory", "Torappu.Battle.Scheduler"))
MAX_OBJECTS = 65536
UNITYPY_VERSION = "1.25.4"


class BattleSceneProfileError(ValueError):
    """Unknown scene/layout or a transformation outside the verified scope."""


def _need(value: bool, reason: str) -> None:
    if not value:
        raise BattleSceneProfileError(reason)


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _libraries():
    try:
        version = importlib.metadata.version("UnityPy")
        _need(version == UNITYPY_VERSION,
              f"Battle scene profile requires optional UnityPy=={UNITYPY_VERSION}; found {version}")
        import UnityPy
        from UnityPy.helpers import TypeTreeHelper
        from UnityPy.streams import EndianBinaryWriter
    except ImportError as error:
        raise BattleSceneProfileError(
            f"Battle scene profile requires optional UnityPy=={UNITYPY_VERSION}") from error
    return UnityPy, TypeTreeHelper, EndianBinaryWriter


def _files(environment):
    return {name: file for name, file in environment.file.files.items()
            if hasattr(file, "objects")}


def _supported_file(file) -> None:
    _need(str(file.unity_version) == UNITY_VERSION and file.header.version == 22
          and int(file.target_platform) == 19 and file.header.endian == "<",
          "Battle scene profile requires Windows format-22 2021.3.39f1 serialized files")
    _need(0 < len(file.objects) <= MAX_OBJECTS, "Serialized object count exceeds profile bounds")


def _node_data(bundle, row):
    return bundle.raw[row["offset"]:row["offset"] + row["size"]]


def build_battle_scene_profile(scene_bundle: bytes, script_bundle: bytes, *,
                               profile: str, scene_bundle_name: str,
                               script_bundle_name: str) -> tuple[bytes, dict[str, Any]]:
    """Return a profiled copy plus evidence, or fail without returning output.

    Exact explicit bundle names restrict this recipe to the previously proved
    main-01-07 scene and its script dependency. Container-standardization
    evidence belongs to an earlier operation; this operation changes two
    decoded bytes, so it never claims that every node's bytes were preserved.
    """
    _need(profile in (PROFILE_NAME, "experimental-native-scene-v1"), f"Unsupported battle scene profile: {profile!r}")
    if profile == PROFILE_NAME:
        _need(scene_bundle_name == SCENE_BUNDLE_NAME, "Battle scene profile requires the exact main-01-07 scene bundle")
    else:
        from local_resources import resource_name
        _need(resource_name(scene_bundle_name).startswith("scenes/") and scene_bundle_name.endswith(".ab"),
              "Experimental profile requires an explicit scene bundle")
    _need(script_bundle_name == SCRIPT_BUNDLE_NAME, "Battle scene profile requires its exact MonoScript bundle")
    try:
        base, scripts_base = _parse(scene_bundle), _parse(script_bundle)
        for bundle in (base, scripts_base):
            _need(bundle.engine_version == UNITY_VERSION, "Unsupported battle scene bundle Unity version")
            _need(bundle.flags & 63 in (0, 2, 3)
                  and all(flags & 63 in (0, 2, 3) for _, _, flags in bundle.blocks),
                  "Battle scene profile requires already-standardized bundles")
        UnityPy, TypeTreeHelper, EndianBinaryWriter = _libraries()
        scene_environment = UnityPy.load(scene_bundle)
        scene_files = _files(scene_environment)
        candidates = [(name, file) for name, file in scene_files.items()
                      if any(obj.type.name == "GameObject" for obj in file.objects.values())]
        _need(len(candidates) == 1, "Expected exactly one scene-object serialized node")
        scene_name, scene_file = candidates[0]
        _supported_file(scene_file)
        scene_row = next(row for row in base.nodes if row["name"] == scene_name)
        scene_raw = _node_data(base, scene_row)
        monos = [obj for obj in scene_file.objects.values() if obj.type.name == "MonoBehaviour"]
        _need(bool(monos), "Battle scene contains no native MonoBehaviour references")
        script_files = _files(UnityPy.load(script_bundle))
        script_identities = {}
        for file_name, file in script_files.items():
            _supported_file(file)
            for obj in file.objects.values():
                if obj.type.name == "MonoScript":
                    item = obj.read()
                    script_identities[(file_name, obj.path_id)] = {
                        "type": (item.m_Namespace + "." + item.m_ClassName).lstrip("."),
                        "assembly": item.m_AssemblyName,
                    }
        _need(bool(script_identities), "No original MonoScript definitions found")
        typed = []
        for obj in monos:
            tree = obj.read_typetree()
            ref, go = tree["m_Script"], tree["m_GameObject"]
            _need(0 < ref["m_FileID"] <= len(scene_file.externals),
                  "MonoScript must resolve through an original external")
            _need(go["m_FileID"] == 0 and go["m_PathID"] != 0,
                  "MonoBehaviour must refer to a local GameObject")
            file_name = scene_file.externals[ref["m_FileID"]-1].path.rsplit("/", 1)[-1]
            identity = script_identities.get((file_name, ref["m_PathID"]))
            _need(identity is not None, "Unresolved native MonoScript identity")
            typed.append({**identity, "pathId": obj.path_id, "gameObjectId": go["m_PathID"],
                          "monoScriptNode": file_name, "monoScriptPathId": ref["m_PathID"]})
        for name in TARGETS | PROTECTED:
            matches = [row for row in typed if row["type"] == name]
            _need(len(matches) == 1, "Target/protected component must be unique: " + name)
            _need(matches[0]["assembly"] == "Assembly-CSharp.dll",
                  "Actual MonoScript assembly differs: " + name)
        targets = sorted((row for row in typed if row["type"] in TARGETS), key=lambda row: row["type"])
        protected = [row for row in typed if row["type"] in PROTECTED]
        protected_ids = {row["gameObjectId"] for row in protected}
        go_objects = {obj.path_id: obj for obj in scene_file.objects.values() if obj.type.name == "GameObject"}
        transforms, go_transforms = {}, {}
        for obj in scene_file.objects.values():
            if obj.type.name in ("Transform", "RectTransform"):
                tree = obj.read_typetree()
                _need(tree["m_GameObject"]["m_FileID"] == 0 and tree["m_Father"]["m_FileID"] == 0,
                      "External transform hierarchy cannot be profiled")
                go = tree["m_GameObject"]["m_PathID"]
                _need(go in go_objects and go not in go_transforms, "Missing GameObject or multiple transforms")
                transforms[obj.path_id], go_transforms[go] = tree, obj.path_id
        parent = {}
        for tree in transforms.values():
            go, father = tree["m_GameObject"]["m_PathID"], tree["m_Father"]["m_PathID"]
            _need(father == 0 or father in transforms, "Missing transform parent")
            parent[go] = transforms[father]["m_GameObject"]["m_PathID"] if father else 0

        def ancestors(go):
            result, seen = [], {go}
            while parent.get(go, 0):
                go = parent[go]
                _need(go not in seen, "Transform hierarchy cycle")
                result.append(go)
                seen.add(go)
            return result

        for row in targets + protected:
            go = row["gameObjectId"]
            _need(go in go_objects and go in go_transforms, "Target/protected GameObject has no transform")
            components = go_objects[go].read_typetree()["m_Component"]
            local_components = [part["component"]["m_PathID"] for part in components
                                if part["component"]["m_FileID"] == 0]
            _need(local_components.count(row["pathId"]) == 1
                  and local_components.count(go_transforms[go]) == 1,
                  "Native component/GameObject references do not agree")
        for row in targets:
            go = row["gameObjectId"]
            above = ancestors(go)
            below = [other for other in parent if go in ancestors(other)]
            _need(not ({go} | set(above) | set(below)) & protected_ids,
                  "Target GameObject conflicts with a protected battle ancestor/descendant")
            row.update(ancestors=above, descendants=below, transformId=go_transforms[go])
        _need(len({row["gameObjectId"] for row in targets}) == 2, "Targets share a GameObject")
        modified = bytearray(scene_raw)
        edits = []
        for row in targets:
            obj = go_objects[row["gameObjectId"]]
            old = obj.get_raw_data()
            _need(0 <= obj.byte_start <= len(scene_raw)-obj.byte_size
                  and scene_raw[obj.byte_start:obj.byte_start+obj.byte_size] == old,
                  "Object byte offset does not address the serialized node")
            tree = obj.read_typetree()
            _need(tree["m_IsActive"] in (True, 1), "Target GameObject was not originally active")

            def encode(value):
                writer = EndianBinaryWriter(endian=scene_file.header.endian)
                TypeTreeHelper.write_typetree(value, obj._get_typetree_node(None), writer, scene_file)
                return writer.bytes

            _need(encode(tree) == old, "Actual GameObject typetree does not byte-roundtrip")
            changed = copy.deepcopy(tree)
            changed["m_IsActive"] = False
            new = encode(changed)
            _need(len(new) == len(old), "GameObject profile changed object length")
            differences = [i for i, (a, b) in enumerate(zip(old, new)) if a != b]
            _need(len(differences) == 1 and old[differences[0]] == 1 and new[differences[0]] == 0,
                  "GameObject profile must change exactly one active byte 1 -> 0")
            modified[obj.byte_start:obj.byte_start+obj.byte_size] = new
            edits.append({**row, "name": tree["m_Name"], "objectByteStart": obj.byte_start,
                          "objectByteSize": obj.byte_size, "relativeByteOffset": differences[0],
                          "serializedNodeByteOffset": obj.byte_start+differences[0],
                          "beforeSha256": _sha(old), "afterSha256": _sha(new),
                          "before": 1, "after": 0, "originalTypetreeRoundtripExact": True})
        differences = [i for i, (a, b) in enumerate(zip(scene_raw, modified)) if a != b]
        _need(len(differences) == 2, "Scene profile must change exactly two bytes")
        new_stream = bytearray(base.raw)
        new_stream[scene_row["offset"]:scene_row["offset"]+scene_row["size"]] = modified
        intermediate = _pack(replace(base, raw=bytes(new_stream)), 2)
        output, output_container = standardize_bundle(intermediate)
        checked = _parse(output)
        _need(checked.raw == bytes(new_stream), "Output changed bytes outside the two profile edits")
        _need(len(base.nodes) == len(checked.nodes), "Node directory count changed")
        nodes = []
        for old, new in zip(base.nodes, checked.nodes):
            _need(tuple(old[k] for k in ("name", "offset", "size", "flags"))
                  == tuple(new[k] for k in ("name", "offset", "size", "flags")), "Node directory changed")
            if old["name"] != scene_name:
                _need(_node_data(base, old) == _node_data(checked, new), "Unrelated node bytes changed")
            nodes.append({"name": old["name"], "offset": old["offset"], "size": old["size"],
                          "flags": old["flags"], "beforeSha256": old["sha256"],
                          "afterSha256": new["sha256"], "changed": old["sha256"] != new["sha256"]})
        checked_files = _files(UnityPy.load(output))
        _need(set(scene_files) == set(checked_files), "Serialized node set changed")
        target_ids = {row["gameObjectId"] for row in targets}
        preserved = 0
        for file_name, old_file in scene_files.items():
            new_file = checked_files[file_name]
            _need(set(old_file.objects) == set(new_file.objects), "Serialized object table changed")
            for path_id, old in old_file.objects.items():
                new = new_file.objects[path_id]
                _need((old.byte_start, old.byte_size, old.type_id) == (new.byte_start, new.byte_size, new.type_id),
                      "Object offset/size/type changed")
                if file_name == scene_name and path_id in target_ids:
                    _need(not new.read_typetree()["m_IsActive"], "Output target is still active")
                else:
                    _need(old.get_raw_data() == new.get_raw_data(), "Unrelated serialized object changed")
                    preserved += 1
        protected_hashes = []
        for row in protected:
            old = scene_file.objects[row["pathId"]].get_raw_data()
            new = checked_files[scene_name].objects[row["pathId"]].get_raw_data()
            protected_hashes.append({**row, "beforeSha256": _sha(old), "afterSha256": _sha(new),
                                     "unchanged": True})
        evidence = {"schemaVersion": 1, "profileName": profile, "sceneKey": scene_bundle_name[:-3],
                    "status": "offline_profile_verified_native_execution_not_tested",
                    "sceneBundleName": scene_bundle_name, "sceneNode": scene_name,
                    "scope": "standardized scene bundle -> exactly two inactive native GameObjects",
                    "sourceSha256": _sha(scene_bundle), "sourceBytes": len(scene_bundle),
                    "outputSha256": _sha(output), "outputBytes": len(output),
                    "scriptBundleName": script_bundle_name, "scriptBundleSha256": _sha(script_bundle),
                    "unityVersion": UNITY_VERSION, "changedSerializedBytes": 2, "edits": edits,
                    "nodes": nodes, "allNodeBytesPreserved": False,
                    "allNodeOffsetsSizesFlagsPreserved": True,
                    "allObjectOffsetsSizesTypesPreserved": True,
                    "allUnrelatedObjectBytesPreserved": True,
                    "unrelatedObjectCountVerifiedUnchanged": preserved,
                    "protectedBattleObjects": protected_hashes,
                    "protectedAncestorDescendantConflicts": False,
                    "outputContainerTransformation": {"scope": "already-profiled intermediate -> standard container only",
                                                      "evidence": output_container},
                    "nativeExecutionTested": False, "engineReady": False}
        return output, evidence
    except BattleSceneProfileError:
        raise
    except (BundleCodecError, ImportError, ValueError, TypeError, KeyError, AttributeError,
            IndexError, StopIteration, EOFError) as error:
        raise BattleSceneProfileError(f"Cannot profile verified battle scene: {error}") from error
