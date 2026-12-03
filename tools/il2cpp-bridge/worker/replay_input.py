"""Pure offline prepared-replay validation and native Lua data bindings.

No game, account, filesystem, network, or statistics APIs are used. The original
Journal is encoded intact; native identity lookup and playerInstId restoration
belong to the caller after official typed deserialization.

The ordinary path takes at most 12 nonassist snapshots. Experimental native
decks and roguelike reserves use the preparer's 128-snapshot transport bound.
Every request is limited to 10000 native commands, 3600 recorded seconds and opcodes 0/1/2.
Positions are bounded transport integers; the official loaded map remains the
authority for whether a cell/action is legal. Empty optional rune/master data
does not claim support for those features. ready and levelData are preparer
diagnostics, not an engine-readiness gate or an alternative level source.
"""
from __future__ import annotations

from copy import deepcopy
import json
import math
import re


MAX_REQUEST_BYTES = 20 * 1024 * 1024
MAX_JSON_DEPTH = 96
MAX_JSON_NODES = 500_000
MAX_STRING_BYTES = 1024 * 1024
MAX_SAFE_INTEGER = (1 << 53) - 1
MAX_DURATION_SECONDS = 3600
MAX_OPERATIONS = 10_000
# Original native timestamps are seconds. One second permits end-frame drift,
# not millisecond conversion or arbitrary operations beyond the recorded run.
TIMESTAMP_END_TOLERANCE = 1.0
SUPPORTED_STAGE = "main_01-07"
SUPPORTED_LEVEL = "Obt/Main/level_main_01-07"
_MISSING = object()
_UNVERIFIED_FIELDS = (
    "assistChar", "assistCharacter", "assistFriend", "isAssist", "isAssistChar", "isMemory",
    "isSkillSelectablePredefined", "master", "masterId", "masterLevel", "masterLvl",
    "masterInfos", "masterInfoList", "masterList", "overrideSkillBlackboard", "overrideTalents",
    "runeList", "runes", "runeData", "rlBuffList", "rlBuffs", "roguelikeBuffs",
    "gameMode", "gameModeMeta", "difficulty", "isCampaign", "isRoguelike",
)


class ReplayInputError(ValueError):
    """A prepared request cannot be represented by the verified native path."""


def _ensure(condition: bool, message: str) -> None:
    if not condition:
        raise ReplayInputError(message)


def _unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        _ensure(key not in result, "Prepared request contains a duplicate JSON key")
        result[key] = value
    return result


def _reject_constant(_value):
    raise ReplayInputError("Prepared request contains a nonfinite JSON number")


def _check_text_depth(text: str) -> None:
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
            _ensure(depth <= MAX_JSON_DEPTH, "Prepared request exceeds the JSON depth limit")
        elif char in "]}":
            depth -= 1


def _validate_json_value(value) -> None:
    """Bound direct Python callers too; reject cycles, coercions and NaN everywhere."""
    stack, active, count, budget = [(value, 1, False)], set(), 0, 0
    while stack:
        node, depth, leaving = stack.pop()
        if leaving:
            active.remove(id(node))
            continue
        count += 1
        _ensure(count <= MAX_JSON_NODES, "Prepared request exceeds the JSON node limit")
        kind = type(node)
        if kind in (dict, list):
            _ensure(depth <= MAX_JSON_DEPTH, "Prepared request exceeds the JSON depth limit")
            _ensure(id(node) not in active, "Prepared request contains a cycle")
            _ensure(len(node) <= MAX_JSON_NODES, "Prepared request container is too large")
            active.add(id(node))
            stack.append((node, depth, True))
            budget += 2 + len(node)
            if kind is dict:
                for key, child in node.items():
                    _ensure(type(key) is str, "Prepared request JSON keys must be strings")
                    try:
                        _ensure(len(key.encode("utf8")) <= 4096, "Prepared request JSON key is too long")
                        budget += len(json.dumps(key, ensure_ascii=False).encode("utf8")) + 1
                    except UnicodeError as error:
                        raise ReplayInputError("Prepared request contains invalid Unicode") from error
                    stack.append((child, depth + 1, False))
            else:
                stack.extend((child, depth + 1, False) for child in node)
        elif kind is str:
            try:
                _ensure(len(node.encode("utf8")) <= MAX_STRING_BYTES, "Prepared request string is too long")
                budget += len(json.dumps(node, ensure_ascii=False).encode("utf8"))
            except UnicodeError as error:
                raise ReplayInputError("Prepared request contains invalid Unicode") from error
        elif kind is int:
            _ensure(abs(node) <= MAX_SAFE_INTEGER, "Prepared request integer exceeds exact JSON transport range")
            budget += len(str(node))
        elif kind is float:
            _ensure(math.isfinite(node), "Prepared request contains a nonfinite number")
            budget += len(repr(node))
        elif node is None or kind is bool:
            budget += 5
        else:
            raise ReplayInputError("Prepared request contains a non-JSON value")
        _ensure(budget <= MAX_REQUEST_BYTES, "Prepared request exceeds the encoded byte limit")


def _validate_root(request) -> None:
    _ensure(type(request) is dict, "Prepared request must be a JSON object")
    _validate_json_value(request)


def _integer(value, minimum: int, maximum: int, label: str) -> None:
    _ensure(type(value) is int and minimum <= value <= maximum,
            f"{label} must be an integer in {minimum}..{maximum}")


def _text(value, label: str, *, empty: bool = False) -> None:
    _ensure(type(value) is str and (empty or bool(value)) and len(value) <= 1024
            and value == value.strip() and not any(ord(char) < 32 for char in value),
            f"{label} must be an explicit bounded string")


def _reject_unverified(obj: dict, label: str, *, experimental: bool = False) -> None:
    for key in _UNVERIFIED_FIELDS:
        if experimental and key == "runeList" and label == "journal":
            continue
        if key in obj:
            value = obj[key]
            _ensure(value is None or value is False or value == "" or value == 0
                    or (type(value) in (list, dict) and not value),
                    f"{label}.{key} is not supported by the verified native path")


def _validate_request(request, *, experimental: bool = False) -> None:
    _validate_root(request)
    _integer(request.get("schemaVersion"), 1, 1, "schemaVersion")
    _ensure(request.get("operation") == "simulateReplay", "operation must be simulateReplay")
    if "ready" in request:
        _ensure(type(request["ready"]) is bool, "ready must be a preparer boolean when present")
    journal = request.get("journal")
    _ensure(type(journal) is dict, "journal must be an explicit object")
    metadata = journal.get("metadata")
    _ensure(type(metadata) is dict, "journal.metadata must be an explicit object")
    for field in ("stageId", "levelId"):
        _text(request.get(field), field)
        _text(metadata.get(field), "journal.metadata." + field)
        _ensure(request[field] == metadata[field], f"{field} disagrees with the original journal")
    if experimental:
        _ensure(re.fullmatch(r"[A-Za-z0-9_#-]{1,128}", request["stageId"]) is not None,
                "Experimental stage ID must be a bounded identifier")
        _ensure(re.fullmatch(r"(?:[A-Za-z0-9_-]+/){1,8}level_[A-Za-z0-9_-]+", request["levelId"]) is not None,
                "Experimental level ID must be a bounded relative native resource identifier")
    else:
        _ensure((request["stageId"], request["levelId"]) == (SUPPORTED_STAGE, SUPPORTED_LEVEL),
                "Only verified main_01-07 / Obt/Main/level_main_01-07 is supported")
    _integer(request.get("randomSeed"), -(1 << 31), (1 << 31) - 1, "randomSeed")
    _integer(journal.get("randomSeed"), -(1 << 31), (1 << 31) - 1, "journal.randomSeed")
    _ensure(request["randomSeed"] == journal["randomSeed"], "randomSeed disagrees with the original journal")
    duration = metadata.get("standardPlayTime")
    _ensure(type(duration) in (int, float) and 0 < duration <= MAX_DURATION_SECONDS,
            "journal.metadata.standardPlayTime must be explicit seconds in (0, 3600]")
    runes = journal.get("runeList", _MISSING)
    _ensure(runes is None or (type(runes) is list and (not runes or experimental) and len(runes) <= 256),
            "journal.runeList must be explicitly null or an empty list; nonempty runes are not supported")
    if experimental and runes:
        for rune in runes:
            _text(rune, "journal.runeList entry")
    for label, obj in (("request", request), ("journal", journal), ("journal.metadata", metadata)):
        _reject_unverified(obj, label, experimental=experimental)
    squad = journal.get("squad")
    if "squadSource" in request:
        _ensure(experimental and request["squadSource"] == "level.predefines",
                "Unsupported explicit squad source")
        _ensure(squad == [] and request.get("players") == [] and journal.get("logs") == [] and not runes,
                "Predefined no-action requests must have empty players, squad, logs and extra runes")
    else:
        extended_deck = experimental and request["levelId"].lower().startswith(("obt/legion/", "obt/roguelike/"))
        max_squad = 128 if extended_deck else 12
        _ensure(type(squad) is list and 1 <= len(squad) <= max_squad,
                f"journal.squad must contain 1..{max_squad} explicit snapshots")
    seen_ids = set()
    for index, member in enumerate(squad):
        _ensure(type(member) is dict, f"journal.squad[{index}] must be an object")
        _ensure(member.get("isAssistChar") is False, f"journal.squad[{index}].isAssistChar must be explicitly false")
        _reject_unverified(member, f"journal.squad[{index}]")
        for field, minimum, maximum in (("charInstId", 1, (1 << 31) - 1), ("level", 1, 90),
                                         ("phase", 0, 3), ("potentialRank", 0, 5),
                                         ("favorBattlePhase", 0, 200), ("skillIndex", -1 if experimental else 0, 2),
                                         ("skillLvl", 0 if experimental and member.get("skillIndex") == -1 else 1, 10),
                                         ("uniequipLevel", 0, 3)):
            default = 0 if experimental and field == "uniequipLevel" else None
            _integer(member.get(field, default), minimum, maximum, f"journal.squad[{index}].{field}")
        _ensure(member["charInstId"] not in seen_ids, "journal.squad charInstId values must be unique")
        seen_ids.add(member["charInstId"])
        for field in (("skinId",) if experimental and member.get("skillIndex") == -1 else ("skinId", "skillId")):
            _text(member.get(field), f"journal.squad[{index}].{field}")
        _ensure(experimental or "tmplId" in member, f"journal.squad[{index}].tmplId must be explicit")
        if member.get("tmplId") is not None:
            _text(member["tmplId"], f"journal.squad[{index}].tmplId", empty=True)
        if member.get("charId") is not None:
            _text(member["charId"], f"journal.squad[{index}].charId")
        _text(member.get("uniequipId", "" if experimental else None), f"journal.squad[{index}].uniequipId", empty=True)
        _ensure(bool(member.get("uniequipId")) == (member.get("uniequipLevel", 0) > 0),
                f"journal.squad[{index}] module id and level disagree")
    players = request.get("players")
    _ensure(type(players) is list and len(players) == len(squad), "players must match every original squad snapshot")
    for index, (player, member) in enumerate(zip(players, squad)):
        _ensure(type(player) is dict, f"players[{index}] must be an object")
        _integer(player.get("squadIndex"), index, index, f"players[{index}].squadIndex")
        _integer(player.get("charInstId"), member["charInstId"], member["charInstId"], f"players[{index}].charInstId")
        _ensure(type(player.get("squad")) is dict and
                json.dumps(player["squad"], sort_keys=True, ensure_ascii=False) ==
                json.dumps(member, sort_keys=True, ensure_ascii=False),
                f"players[{index}].squad disagrees with the original journal")
        _ensure("charId" in player and "charIdSource" in player, f"players[{index}] identity source must be explicit")
        if player["charId"] is None:
            _ensure(player["charIdSource"] is None, f"players[{index}] unresolved identity has a source")
        else:
            _text(player["charId"], f"players[{index}].charId")
            _ensure(player["charIdSource"] in ("squad.charId", "roster"), f"players[{index}] has an unsupported identity source")
        if member.get("charId") is not None:
            _ensure(player["charId"] == member["charId"] and player["charIdSource"] == "squad.charId",
                    f"players[{index}] identity disagrees with journal.squad")
        elif player["charId"] is not None:
            _ensure(player["charIdSource"] == "roster", f"players[{index}] needs an explicit roster identity source")
        _reject_unverified(player, f"players[{index}]")
    if "unresolved" in request:
        unresolved = request["unresolved"]
        _ensure(type(unresolved) is list and len(unresolved) <= len(squad), "unresolved must be a bounded preparer list")
        unresolved_ids = set()
        for row in unresolved:
            _ensure(type(row) is dict, "unresolved entries must be objects")
            _integer(row.get("squadIndex"), 0, len(squad) - 1, "unresolved.squadIndex")
            index = row["squadIndex"]
            _ensure(index not in unresolved_ids, "unresolved indices must be unique")
            unresolved_ids.add(index)
            _integer(row.get("charInstId"), squad[index]["charInstId"], squad[index]["charInstId"], "unresolved.charInstId")
            if "reason" in row:
                _text(row["reason"], "unresolved.reason")
    for field in ("replayHeader", "runtime", "preparation"):
        if field in request:
            _ensure(type(request[field]) is dict, f"{field} must be an object when present")
    logs = journal.get("logs")
    _ensure(type(logs) is list and len(logs) <= MAX_OPERATIONS,
            "journal.logs must be an explicit list of at most 10000 native operations")
    identities = {player["charInstId"]: player["charId"] for player in players}
    observed, previous = {}, -1
    for index, operation in enumerate(logs):
        label = f"journal.logs[{index}]"
        _ensure(type(operation) is dict, f"{label} must be an object")
        timestamp = operation.get("timestamp")
        _ensure(type(timestamp) in (int, float) and 0 <= timestamp <= duration + TIMESTAMP_END_TOLERANCE,
                f"{label}.timestamp must be original seconds within the recorded duration")
        _ensure(timestamp >= previous, "journal.logs timestamp order must not decrease")
        previous = timestamp
        _integer(operation.get("op"), 0, 2, f"{label}.op (only verified native opcodes are supported)")
        _integer(operation.get("direction"), 0, 3, f"{label}.direction")
        position = operation.get("pos")
        _ensure(type(position) is dict, f"{label}.pos must be an object")
        for axis in ("row", "col"):
            _integer(position.get(axis), 0, 127, f"{label}.pos.{axis}")
        signature = operation.get("signiture")
        _ensure(type(signature) is dict, f"{label}.signiture must be an object")
        _integer(signature.get("uniqueId"), 0 if experimental else 1, (1 << 32) - 1, f"{label}.signiture.uniqueId")
        _text(signature.get("charId"), f"{label}.signiture.charId")
        uid, char_id = signature["uniqueId"], signature["charId"]
        if uid & (1 << 31):
            player_id = uid & ((1 << 31) - 1)
            _ensure(player_id in identities, f"{label} references a player instance absent from the original squad")
            if identities[player_id] is not None:
                _ensure(char_id == identities[player_id], f"{label} charId disagrees with the explicit player identity")
        elif not experimental:
            # The only nonplayer command reference observed in this verified
            # official stage is its original EMP device. Do not infer tokens.
            _ensure(uid == 1 and char_id == "trap_002_emp" and operation["op"] == 2
                    and position["row"] == 3 and position["col"] == 3,
                    f"{label} has an unsupported predefined/token reference")
        _ensure(uid not in observed or observed[uid] == char_id, f"{label} changes a command reference identity")
        observed[uid] = char_id
        _reject_unverified(operation, label)


def parse_request(data: bytes, *, experimental: bool = False) -> dict:
    """Decode an explicit prepared-request byte buffer, without reading a path."""
    _ensure(type(data) is bytes, "Prepared request input must be immutable bytes")
    _ensure(0 < len(data) <= MAX_REQUEST_BYTES, "Prepared request byte size is outside 1..20 MiB")
    try:
        text = data.decode("utf-8-sig")
        _check_text_depth(text)
        request = json.loads(text, object_pairs_hook=_unique_pairs, parse_constant=_reject_constant)
    except ReplayInputError:
        raise
    except (UnicodeError, ValueError, RecursionError) as error:
        raise ReplayInputError("Prepared request must be UTF-8 JSON") from error
    _validate_request(request, experimental=experimental)
    return request


def build_bindings(request: dict, *, experimental: bool = False) -> dict:
    """Return data strings only; the caller safely quotes them for its Lua template."""
    _validate_request(request, experimental=experimental)
    journal = deepcopy(request["journal"])
    advanced = []
    for member in journal["squad"]:
        slot = {
            "inst": {"characterKey": "", "level": member["level"], "phase": member["phase"],
                     "potentialRank": member["potentialRank"], "favorPoint": member["favorBattlePhase"]},
            "skillIndex": member["skillIndex"], "mainSkillLvl": member["skillLvl"],
            "skinId": member["skinId"], "tmplId": member.get("tmplId"),
        }
        if member.get("uniequipId"):
            slot["uniEquipIds"] = [{"key": member["uniequipId"], "level": member["uniequipLevel"]}]
        advanced.append(slot)
    bindings = {
        "levelId": request["levelId"], "stageId": request["stageId"],
        "journalJson": json.dumps(journal, ensure_ascii=False, separators=(",", ":"), allow_nan=False),
        "advancedJson": json.dumps(advanced, ensure_ascii=False, separators=(",", ":"), allow_nan=False),
    }
    if request.get("squadSource") == "level.predefines":
        bindings["predefinedSquad"] = True
    return bindings
