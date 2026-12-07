"""Format helpers for saved native journals and legacy solver exports. No runner."""

import json
import math

import replay_input


# The native Journal uses DOWN, RIGHT, UP, LEFT. Map cells use native row/col.
DIRECTIONS = {"down": 0, "right": 1, "up": 2, "left": 3}
NIGHT_LIGHT_CARD = "trap_049_candle"
MATRIX_TOOLS = {
    "level_recalrune_01-01": "trap_012_mine",
    "level_recalrune_01-03": "trap_006_antidr",
    "level_recalrune_02-02": "trap_087_allady",
}

def witnessed_tokens(plan, owners, observed=()):
    native = plan.get("native") or {}
    evidence = (plan.get("nativeTokenCards") or native.get("nativeTokenCards")
                or (plan.get("feedback") or native.get("feedback") or {}).get("tokenCards") or [])
    verified = {}
    for card in (*evidence, *observed):
        uid, name = card.get("uniqueId"), card.get("charId")
        owner, owner_uid = card.get("ownerCharId"), card.get("ownerUniqueId")
        if (type(uid) is not int or not 0 <= uid < (1 << 31) or type(name) is not str
                or not name.startswith("token_") or owner not in owners or owners[owner] != owner_uid):
            raise replay_input.ReplayInputError("原生召唤牌证据与本局编队身份不符")
        identity = {"charId": name, "uniqueId": uid, "ownerCharId": owner, "ownerUniqueId": owner_uid}
        if uid in verified and verified[uid] != identity:
            raise replay_input.ReplayInputError("原生召唤牌 UID 的身份不唯一")
        verified[uid] = identity
    return verified


def witnessed_stage_cards(plan, observed=()):
    native = plan.get("native") or {}
    evidence = plan.get("nativeStageCards") or native.get("nativeStageCards") or observed
    if type(evidence) not in (list, tuple) or len(evidence) > 12:
        raise replay_input.ReplayInputError("关卡道具牌证据列表无效")
    allowed = {NIGHT_LIGHT_CARD}
    if plan.get("modeInput") and plan["stageId"] in MATRIX_TOOLS:
        allowed.add(MATRIX_TOOLS[plan["stageId"]])
    cards = {}
    for item in evidence:
        if type(item) is not dict:
            raise replay_input.ReplayInputError("关卡道具牌证据无效")
        uid, char_id = item.get("uniqueId"), item.get("charId")
        if (type(uid) is not int or not 0 <= uid < (1 << 31) or uid in cards
                or type(char_id) is not str or char_id not in allowed):
            raise replay_input.ReplayInputError("关卡道具牌身份无效")
        cards[uid] = {"charId": char_id, "uniqueId": uid}
    return cards


def compile_request(plan):
    stage_id = plan["stageId"]
    level_id = plan["levelId"]
    if plan.get("goal", "perfect") not in ("clear", "perfect"):
        raise replay_input.ReplayInputError("未知的通关目标")
    if type(plan["expectedEnemies"]) is not int or plan["expectedEnemies"] < 1:
        raise replay_input.ReplayInputError("缺少关卡刷怪总数")
    if not isinstance(plan["squad"], list) or not 1 <= len(plan["squad"]) <= 12:
        raise replay_input.ReplayInputError("原生编队需要 1 至 12 名干员")
    if not isinstance(plan["actions"], list) or len(plan["actions"]) > replay_input.MAX_OPERATIONS:
        raise replay_input.ReplayInputError("候选动作超过原生回放限制")

    squad, players, actor_ids = [], [], {}
    for index, member in enumerate(plan["squad"]):
        char_id = member["charId"]
        if char_id in actor_ids:
            raise replay_input.ReplayInputError(f"编队中重复出现 {char_id}")
        if member.get("isAssistChar"):
            raise replay_input.ReplayInputError(f"原生复验不支持助战干员 {char_id}")
        slot = {key: member[key] for key in ("charId", "skinId", "tmplId", "level", "phase",
                "potentialRank", "favorBattlePhase", "skillIndex", "skillId", "uniequipLevel")}
        slot_id = member.get("instId", index + 1)
        if type(slot_id) is not int or not 1 <= slot_id < (1 << 31):
            raise replay_input.ReplayInputError(f"{char_id} 的编队实例号无效")
        slot.update(charInstId=slot_id, skillLvl=member["skillLevel"], isAssistChar=False,
                    uniequipId="" if member["uniequipId"] is None else member["uniequipId"])
        if not slot["skillId"] and slot["skillIndex"] in (None, -1) and stage_id != replay_input.SUPPORTED_STAGE:
            slot.update(skillIndex=-1, skillLvl=0)
        elif not slot["skillId"] or slot["skillIndex"] is None or slot["skillIndex"] < 0:
            raise replay_input.ReplayInputError(f"{char_id} 缺少原生回放支持的技能槽")
        squad.append(slot)
        players.append({"squadIndex": index, "charInstId": slot_id, "charId": char_id,
                        "charIdSource": "squad.charId", "squad": slot})
        actor_ids[char_id] = (1 << 31) | slot_id

    logs, positions = [], {}
    tokens = witnessed_tokens(plan, actor_ids)
    stage_cards = witnessed_stage_cards(plan)
    for action in plan["actions"]:
        char_id, kind = action["charId"], action["type"]
        if kind == "stageDeploy":
            uid = action.get("uniqueId")
            card = stage_cards.get(uid) if type(uid) is int else None
            if (stage_id == replay_input.SUPPORTED_STAGE or not card or char_id != card["charId"]
                    or action.get("direction") not in DIRECTIONS):
                raise replay_input.ReplayInputError("关卡道具部署需要实际原生牌组身份和有效朝向")
            logs.append({"timestamp": action["at"], "op": 0, "direction": DIRECTIONS[action["direction"]],
                         "pos": {k: action[k] for k in ("row", "col")}, "signiture": card})
            continue
        if kind in ("tokenDeploy", "tokenRetreat"):
            card = tokens.get(action.get("uniqueId"))
            deploy = kind == "tokenDeploy"
            if (stage_id == replay_input.SUPPORTED_STAGE or not card or (deploy and action.get("direction") not in DIRECTIONS)
                    or any(action.get(key) != card[key] for key in ("charId", "ownerCharId", "ownerUniqueId"))):
                raise replay_input.ReplayInputError("召唤物操作仅支持实验关卡，且须与自有召唤物原生见证完全一致")
            logs.append({"timestamp": action["at"], "op": 0 if deploy else 1,
                         "direction": DIRECTIONS[action["direction"]] if deploy else 0,
                         "pos": {k: action[k] for k in ("row", "col")},
                         "signiture": {"uniqueId": card["uniqueId"], "charId": card["charId"]}})
            continue
        if char_id not in actor_ids:
            raise replay_input.ReplayInputError(f"动作引用了编队以外的干员 {char_id}")
        if kind == "deploy":
            opcode = 0
            if action.get("direction") not in DIRECTIONS:
                raise replay_input.ReplayInputError(f"{char_id} 缺少有效的部署朝向")
            direction = DIRECTIONS[action["direction"]]
            tile = positions[char_id] = {"row": action["row"], "col": action["col"]}
        elif kind in ("skill", "retreat"):
            if char_id not in positions:
                raise replay_input.ReplayInputError(f"{char_id} 的 {kind} 动作缺少对应部署")
            opcode, direction = (2 if kind == "skill" else 1), 0
            tile = positions[char_id] if kind == "skill" else positions.pop(char_id)
            if any(action.get(axis) is not None and action[axis] != tile[axis] for axis in tile):
                raise replay_input.ReplayInputError(f"{char_id} 的 {kind} 位置与部署格不一致")
        else:
            raise replay_input.ReplayInputError(f"不支持的候选动作 {kind!r}")
        logs.append({"timestamp": action["at"], "op": opcode, "direction": direction, "pos": tile,
                     "signiture": {"uniqueId": actor_ids[char_id], "charId": char_id}})

    # The transport needs a duration. All outcomes come from the fresh native run.
    metadata = {"stageId": stage_id, "levelId": level_id,
                "standardPlayTime": max(1, math.ceil(logs[-1]["timestamp"])) if logs else 1}
    request = {"schemaVersion": 1, "operation": "simulateReplay", "stageId": metadata["stageId"],
               "levelId": metadata["levelId"], "randomSeed": plan["seed"], "players": players,
               "journal": {"metadata": metadata, "randomSeed": plan["seed"], "squad": squad,
                           "logs": logs, "runeList": plan.get("runeList", [])}}
    return json.dumps(request, allow_nan=False, separators=(",", ":")).encode("utf-8")


def evicted_summon(logs, index, actors):
    record = logs[index]
    actor = record["signiture"]
    if record["op"] != 1 or not (1 << 30) <= actor["uniqueId"] < (1 << 31) or not actor["charId"].startswith("token_"):
        return False
    # Automatic eviction borders the player deployment on the same tile and native tick.
    for n in (index - 1, index + 1):
        if 0 <= n < len(logs):
            other = logs[n]
            origin = other["signiture"]
            if (other["op"] == 0 and other["timestamp"] == record["timestamp"] and other["pos"] == record["pos"]
                    and actors.get(origin["uniqueId"]) == origin["charId"]):
                return True
    return False
