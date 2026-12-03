"""Evaluate a solver candidate on an isolated worker with a matching native scene."""

import argparse
from collections import defaultdict, deque
import hashlib
import importlib
import importlib.util
import json
import math
import os
from pathlib import Path
import shutil
import stat
import sys
import tempfile
import time
from uuid import UUID


WORKER_API = Path(__file__).resolve().parents[1] / "il2cpp-bridge" / "worker"
sys.path.insert(0, str(WORKER_API))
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


def windows_mandatory_label(target):
    import ctypes

    # SDDL is independent of the Windows display language.
    api = ctypes.windll.advapi32
    descriptor, label = ctypes.c_void_p(), ctypes.c_wchar_p()
    file_object, label_security_information = 1, 0x10
    error = api.GetNamedSecurityInfoW(ctypes.c_wchar_p(str(target)), file_object, label_security_information,
                                      None, None, None, None, ctypes.byref(descriptor))
    if error:
        raise ctypes.WinError(error)
    try:
        if not api.ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor, 1, label_security_information, ctypes.byref(label), None):
            raise ctypes.WinError()
        return label.value or ""
    finally:
        if label:
            ctypes.windll.kernel32.LocalFree(ctypes.cast(label, ctypes.c_void_p))
        ctypes.windll.kernel32.LocalFree(descriptor)


def low_integrity_temp(executable):
    if os.name != "nt":
        return None
    import ctypes

    if ";;;LW)" not in windows_mandatory_label(executable):
        return None
    if override := os.environ.get("DTNEXT_WORKER_SCRATCH"):
        scratch = Path(override)
        if not scratch.is_absolute() or scratch.parent == scratch or not scratch.is_dir():
            raise ValueError("DTNEXT_WORKER_SCRATCH must name an existing absolute scratch directory")
        # Never let an input path redirect a writable native task to an unintended directory.
        if any(p.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT
               for p in (scratch, *scratch.parents)):
            raise ValueError("DTNEXT_WORKER_SCRATCH must not traverse a Windows reparse point")
        scratch = scratch.resolve(strict=True)
        worker = executable.resolve().parent
        if scratch == worker or scratch in worker.parents or worker in scratch.parents:
            raise ValueError("DTNEXT_WORKER_SCRATCH must be separate from the Worker")
        for ace in windows_mandatory_label(scratch).split("(")[1:]:
            fields = ace.rstrip(")").split(";")
            if (len(fields) == 6 and fields[0] == "ML" and fields[5] == "LW"
                    and "OI" in fields[1] and "CI" in fields[1] and "IO" not in fields[1]):
                return scratch
        raise ValueError("DTNEXT_WORKER_SCRATCH requires an inheritable Low mandatory label")
    # FOLDERID_LocalAppDataLow also follows a redirected user profile.
    folder_id = ctypes.create_string_buffer(UUID("a520a1a4-1780-4ff6-bd18-167343c5af16").bytes_le)
    path = ctypes.c_wchar_p()
    result = ctypes.windll.shell32.SHGetKnownFolderPath(ctypes.byref(folder_id), 0, None, ctypes.byref(path))
    if result:
        raise OSError(f"无法定位 Windows LocalLow 目录 (HRESULT 0x{result & 0xffffffff:08x})")
    try:
        return Path(path.value) / "Temp"
    finally:
        ctypes.windll.ole32.CoTaskMemFree(ctypes.cast(path, ctypes.c_void_p))


def generation_runner(selected, extra_budget, last_second, deploy_on_ready, redeploy,
                      emergency, not_before, stances, reserves, guard_enemies, guard_skills, token_tiles=(), owners=None,
                      protected_types=(), relocate_deployments=False, night_lighting=False, deploy_any_ready=False,
                      stage_tool=None, stage_tool_tiles=(), skill_targets=None):
    # Isolate the candidate driver from the unmodified module used for strict scoring.
    spec = importlib.util.spec_from_file_location("solver_generation_replay", WORKER_API / "simulate-replay.py")
    runner = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(runner)
    base_script = runner.make_script
    driver = Path(__file__).with_name("auto_skills.lua").read_text(encoding="utf-8")
    def lua_map(items):
        return "{" + ",".join(f"[{runner.lua_string(key)}]={json.dumps(value, allow_nan=False)}"
                             for key, value in items) + "}"

    def lua_set(items):
        return lua_map((key, True) for key in items)

    spare_list = "{" + ",".join(
        "{id=%s,key=%d,row=%d,col=%d,direction=%d,reserve=true}" % (
            runner.lua_string(op["charId"]), op["key"], op["row"], op["col"], DIRECTIONS[op["direction"]])
        for op in reserves) + "}"
    squares = "{" + ",".join("{row=%d,col=%d,direction=%d}" % (g["row"], g["col"], DIRECTIONS[g["direction"]])
                            for g in token_tiles) + "}"
    owned = "{" + ",".join("[%d]=%s" % (key, runner.lua_string(name)) for name, key in (owners or {}).items()) + "}"
    tool = runner.lua_string(stage_tool) if stage_tool else "nil"
    tool_tiles = "{" + ",".join("{row=%d,col=%d}" % (g["row"], g["col"]) for g in stage_tool_tiles) + "}"
    target_tiles = "{" + ",".join(
        "[%s]={%s}" % (runner.lua_string(char), ",".join(
            "[%d]=true" % (cell["row"] * 128 + cell["col"]) for cell in tiles))
        for char, tiles in (skill_targets or {}).items()) + "}"

    def build(bindings, destination, *args):
        script = base_script(bindings, destination, *args)
        feedback = runner.lua_string((destination.parent / "solver-feedback.json").as_posix())
        setup = (f"local solverDriver=(function()\n{driver}\nend)()(controller,{lua_set(selected)},{feedback},flags,"
                 f"{extra_budget},{json.dumps(last_second, allow_nan=False)},{str(deploy_on_ready).lower()},"
                 f"{str(redeploy).lower()},{lua_set(emergency)},{lua_map(not_before.items())},"
                 f"{lua_set(stances)},{spare_list},{lua_set(guard_enemies)},{lua_set(guard_skills)},"
                 f"{squares},{owned},{lua_set(protected_types)},{str(relocate_deployments).lower()},"
                 f"{str(night_lighting).lower()},{str(deploy_any_ready).lower()},{tool},{tool_tiles},{target_tiles})\n")
        for anchor, addition in (("local ticks=0\n", setup), (" controller:ManualFrameTick(nil,false)\n", " solverDriver.step(ticks)\n"),
                                 ("local playAfter=", "solverDriver.finish()\n")):
            if script.count("\n" + anchor) != 1:
                raise ValueError("当前原生 worker 缺少唯一的候选生成插入点")
            script = script.replace("\n" + anchor, "\n" + addition + anchor, 1)
        return script

    runner.make_script = build
    return runner


def run_native(worker, output, request, manifest, prepared, driver, *, low_latency=False, mode_context=None,
               replay_options=None):
    runner = generation_runner(*driver) if driver is not None else importlib.import_module("simulate-replay")
    audio = manifest.get("audioSettingsProfile") or {}
    experimental = prepared["stageId"] != replay_input.SUPPORTED_STAGE
    options = {"experimental": experimental, "batch_ticks": 240, "low_latency": low_latency,
               "presentation_profile": "minimal" if experimental or audio.get("targetDisableAudio") is True else "full"}
    if mode_context is not None:
        options["mode_context"] = mode_context
    if experimental:
        # H8-4 can run past ten minutes even when all player commands occur early.
        _, ticks = runner.replay_limits(prepared, experimental=True)
        options["max_ticks"] = max(36_000, ticks)
        # The V079 corpus worker's command-line interface caps wall time at 120 s.
        options["timeout"] = 120
    if replay_options:
        options.update(replay_options)
    # The caller collects evidence. The low-integrity player writes into an isolated scratch directory.
    low_temp = low_integrity_temp(worker / "worker.exe")
    dest = output.resolve()
    if low_temp is None or low_temp in dest.parents:
        return runner.simulate(worker, request, output, **options)
    for reserved in (worker.resolve(), Path(manifest["gameDir"]).resolve()):
        if dest == reserved or reserved in dest.parents or dest in reserved.parents:
            raise ValueError("证据目录必须与隔离 worker 及客户端安装目录分开")
    output.mkdir(parents=True, exist_ok=False)
    low_temp.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="dtnext-battle-", dir=low_temp, ignore_cleanup_errors=True) as scratch:
        run = Path(scratch) / "native"
        try:
            native = runner.simulate(worker, request, run, **options)
        finally:
            if run.is_dir():
                for path in run.rglob("*"):
                    # Only copy files produced beneath this run, never a link target.
                    info = path.lstat()
                    if info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                        raise OSError("原生证据目录包含重解析点")
                    if path.is_file():
                        target = output / path.relative_to(run)
                        target.parent.mkdir(parents=True, exist_ok=True)
                        for delay in (0.1, 0.25, 0.5, 1, 2, 0):
                            try:
                                src = path.open("rb")
                                break
                            except OSError as exc:
                                if getattr(exc, "winerror", None) not in (32, 33) or not delay:
                                    raise
                                time.sleep(delay)
                        with src, target.open("xb") as dst:
                            shutil.copyfileobj(src, dst)
    # Raw engine output and the executed Lua script remain byte-for-byte intact.
    # These two runner summaries also carry absolute paths to collected evidence.
    report = output / "probe" / "result.json"
    if report.is_file():
        probe = json.loads(report.read_text(encoding="utf-8"))
        probe["script"] = str((output / "replay-task.lua").resolve())
        report.write_text(json.dumps(probe, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    if "probeReport" in native:
        native["probeReport"] = str(report.resolve())
        (output / "result.json").write_text(json.dumps(native, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return native


def verify_once(plan, worker, output, driver=None, *, low_latency=False):
    request = compile_request(plan)
    prepared = replay_input.parse_request(request, experimental=plan["stageId"] != replay_input.SUPPORTED_STAGE)
    manifest = json.loads((worker / "stage-manifest.json").read_text(encoding="utf-8-sig"))
    mode_context = None
    if "modeInput" in plan:
        if type(plan.get("matrixScore")) is not int or plan["matrixScore"] < 0:
            raise replay_input.ReplayInputError("全息作战矩阵候选缺少有效的目标分")
        mode_context = {"schemaVersion": 1, "requestSha256": hashlib.sha256(request).hexdigest(),
                        "resolvedLevelId": prepared["levelId"], "gameMode": "RECAL_RUNE",
                        "nativeInput": plan["modeInput"]}
    native = run_native(worker, output, request, manifest, prepared, driver, low_latency=low_latency,
                        mode_context=mode_context)
    with (output / "request.json").open("xb") as saved:
        saved.write(request)
    if mode_context is not None:
        with (output / "mode-context.json").open("x", encoding="utf-8") as saved:
            json.dump(mode_context, saved, ensure_ascii=False, indent=2, allow_nan=False)
            saved.write("\n")

    report = str((output / "result.json").resolve())
    if native["status"] != "completed" or not native["completed"] or not native["battleStatsProduced"]:
        reason = native.get("error", native["status"])
        probe_file = output / "probe" / "result.json"
        if probe_file.is_file():
            probe = json.loads(probe_file.read_text(encoding="utf-8"))
            details = (probe.get("nativeReport") or {}).get("details", {})
            if details.get("error"):
                reason += ". " + details["error"].split("\nstack traceback:", 1)[0][:1000]
            elif probe.get("managedExceptions"):
                reason += ". " + " ".join(probe["managedExceptions"][0]["details"].splitlines()[:2])[:500]
            elif not probe.get("nativeReport"):
                log = output / "probe" / "stdout.log"
                if log.is_file():
                    with log.open(encoding="utf-8", errors="replace") as stream:
                        lines = stream.read(8192).splitlines()
                    reason += ". " + next((line for line in lines if line.lower().startswith("error:")),
                                           lines[-1] if lines else f"worker exit {probe.get('exitCode')}")[:500]
        unity_log = output / "probe" / "native-report.unity.log"
        if "resource load failed" in reason.lower() and unity_log.is_file():
            markers = importlib.import_module("simulate-replay").RESOURCE_FAILURES
            with unity_log.open(encoding="utf-8", errors="replace") as lines:
                evidence = next((line.strip() for line in lines if any(m in line.lower() for m in markers)), "")
            if evidence:
                reason += ". " + evidence[:500]
        return {"status": "error", "error": reason, "report": report, "probeReport": native.get("probeReport"),
                "replayQueue": native.get("replayQueue")}
    if mode_context is not None and native["recalRuneScore"] != plan["matrixScore"]:
        return {"status": "error", "recalRuneScore": native["recalRuneScore"], "report": report,
                "error": f"原生矩阵分数 {native['recalRuneScore']} 与目标分 {plan['matrixScore']} 不符"}
    recorded = native["stats"].get("idList") or []
    if driver is None:
        missing = {op["charId"] for op in plan["actions"] if op["type"] == "deploy"}.difference(recorded)
        if missing:
            return {"status": "error", "error": "原生部署记录缺少 " + ", ".join(sorted(missing)), "report": report}

    outcome, finish = native["outcome"], native["finishOutcome"]
    won = outcome["gameResult"] == 1 and outcome["remainingLifePoint"] > 0
    perfect = (won and native["battleRank"] == 3 and finish["completeState"] == 3
               and native["completeProgress"] == 1
               and (plan.get("exactEnemyCount", True) is False or outcome["killedEnemiesCnt"] == plan["expectedEnemies"])
               and outcome["missedEnemiesCnt"] == 0 and outcome["remainingLifePoint"] == native["maxLifePoint"])
    goal = plan.get("goal", "perfect")
    passed = perfect if goal == "perfect" else won
    if mode_context is not None:
        passed = passed and finish["completeState"] == 3
    return {"status": "verified" if passed else "not-cleared", "goal": goal, "won": won, "perfectClear": perfect,
            **({"recordedDeployments": recorded} if driver is not None else {}),
            **({"recalRuneScore": native["recalRuneScore"], "modeInputSha256": native["modeInputSha256"]}
               if mode_context is not None else {}),
            "gameResult": outcome["gameResult"], "completeState": finish["completeState"],
            "killedEnemies": outcome["killedEnemiesCnt"], "missedEnemies": outcome["missedEnemiesCnt"],
            "validKilledEnemies": outcome["validKilledEnemiesCnt"],
            "remainingLife": outcome["remainingLifePoint"], "maxLife": native["maxLifePoint"],
            "battleRank": native["battleRank"], "completeProgress": native["completeProgress"],
            "completeTime": native["completeTime"], "report": report, "provenance": native["provenance"]}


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


def resolved_actions(plan, logs, selected, redeploy, reserves, token_cards=None, queue_drained=True, token_retreats=(),
                     relocated_deploys=(), stage_cards=None):
    original = json.loads(compile_request(plan))["journal"]["logs"]
    last_index = -1
    for change in relocated_deploys:
        index, row, col = (change.get(k) for k in ("index", "row", "col"))
        if (not plan.get("relocateDeployments") or type(index) is not int or not last_index < index < len(original)
                or original[index]["op"] != 0
                or any(type(axis) is not int or not 0 <= axis < 128 for axis in (row, col))):
            raise ValueError("原生部署改位记录与候选不一致")
        original[index]["pos"] = {"row": row, "col": col}
        last_index = index
    directions = {value: key for key, value in DIRECTIONS.items()}
    actors = {(1 << 31) | member.get("instId", index): member["charId"] for index, member in enumerate(plan["squad"], 1)}
    spares = {op["charId"]: (op["row"], op["col"], op["direction"]) for op in reserves}
    tokens = witnessed_tokens({"nativeTokenCards": token_cards or []}, {name: uid for uid, name in actors.items()})
    token_tiles = {(t["row"], t["col"], t["direction"]) for t in plan.get("tokenTiles", [])}
    fixed_order = not plan.get("deployOnReady") and queue_drained
    by_ready_actor = plan.get("deployAnyReady", False)
    by_actor = defaultdict(deque)
    for command in original:
        by_actor[command["signiture"]["uniqueId"]].append(command)
    result, last_deploy = [], {}
    releases = deque(token_retreats)
    consumed = added = replaced = called = side_effects = 0
    for index, record in enumerate(logs):
        kind = {0: "deploy", 1: "retreat", 2: "skill"}[record["op"]]
        actor = record["signiture"]
        char_id = actors.get(actor["uniqueId"])
        stage_card = stage_cards.get(actor["uniqueId"]) if stage_cards and char_id is None else None
        actor_queue = by_actor[actor["uniqueId"]]
        if fixed_order or by_ready_actor:
            planned = actor_queue[0] if actor_queue else None
        else:
            planned = original[consumed] if consumed < len(original) else None
        release = releases[0] if releases else None
        requested_release = (release and kind == "retreat" and actor["uniqueId"] == release["uniqueId"]
                             and all(release[k] == record["pos"][k] for k in ("row", "col"))
                             and -0.001 <= record["timestamp"] - release["at"] <= 0.04)
        planned_release = (planned and kind == "retreat" and planned["op"] == 1
                           and planned["signiture"] == actor and planned["pos"] == record["pos"])
        if char_id is None and not stage_card and not (requested_release or planned_release) and evicted_summon(logs, index, actors):
            side_effects += 1
            continue
        token = tokens.get(actor["uniqueId"]) if char_id is None and not stage_card else None
        if stage_card and kind == "deploy" and actor["charId"] == stage_card["charId"]:
            char_id = stage_card["charId"]
        elif token and kind in ("deploy", "retreat") and actor["charId"] == token["charId"]:
            char_id = token["charId"]
        elif char_id is None or actor["charId"] != char_id:
            raise ValueError("实际 Journal 包含未匹配到候选编队的实例")
        action = {"type": kind, "charId": char_id, "at": record["timestamp"], **record["pos"]}
        if kind == "deploy":
            action["direction"] = directions[record["direction"]]
        if token:
            action.update(token, type="tokenDeploy" if kind == "deploy" else "tokenRetreat")
        if stage_card:
            action.update(stage_card, type="stageDeploy")
        if (planned and planned["op"] == record["op"] and planned["signiture"]["uniqueId"] == actor["uniqueId"]
                and all(planned["pos"][axis] == action[axis] for axis in ("row", "col"))
                and (not fixed_order or record["timestamp"] + 0.04 >= planned["timestamp"])
                and (kind != "deploy" or planned["direction"] == record["direction"])):
            consumed += 1
            actor_queue.popleft()
        elif token and requested_release:
            releases.popleft()
        elif stage_card and (plan.get("nightLighting") or plan.get("stageToolTiles")):
            pass
        elif (token and kind == "deploy" and (by_ready_actor or consumed == len(original))
              and (action["row"], action["col"], action["direction"]) in token_tiles):
            pass
        elif kind == "skill" and char_id in selected:
            added += 1
        elif (consumed == len(original) and kind == "deploy" and char_id not in last_deploy
              and spares.get(char_id) == (action["row"], action["col"], action["direction"])):
            called += 1
        elif (redeploy and consumed == len(original) and kind == "deploy"
              and last_deploy.get(char_id) == (action["row"], action["col"], action["direction"])):
            replaced += 1
        else:
            raise ValueError("实际 Journal 动作与当前候选不一致")
        if kind == "deploy" and not token and not stage_card:
            last_deploy[char_id] = action["row"], action["col"], action["direction"]
        result.append(action)
    if releases:
        raise ValueError("实际 Journal 缺少原生已请求的自有召唤物撤退")
    if queue_drained and last_index >= consumed:
        raise ValueError("实际 Journal 缺少原生已请求的改位部署")
    return result, added, replaced, called, consumed, side_effects


def verify(plan, worker, output, *, low_latency=False):
    if plan["stageId"] == replay_input.SUPPORTED_STAGE:
        level_id = replay_input.SUPPORTED_LEVEL
    else:
        catalog = json.loads((worker / "scene-catalog.json").read_text(encoding="utf-8-sig"))
        scene = catalog.get("byStage", {}).get(plan["stageId"], {})
        if scene.get("status") != "profiled":
            raise replay_input.ReplayInputError("worker 没有该关卡的原生场景")
        level_id = scene["levelId"]
    if plan["levelId"].lower() != level_id.lower():
        raise replay_input.ReplayInputError("内容包的关卡与原生场景 LevelId 不匹配")
    plan = {**plan, "levelId": level_id}
    cap = plan.get("maxActions") if plan.get("maxActions") is not None else replay_input.MAX_OPERATIONS
    last_second = plan.get("maxSeconds") if plan.get("maxSeconds") is not None else replay_input.MAX_DURATION_SECONDS
    if type(cap) is not int or not 0 <= cap <= replay_input.MAX_OPERATIONS or type(last_second) not in (int, float) or not 0 <= last_second <= replay_input.MAX_DURATION_SECONDS:
        raise replay_input.ReplayInputError("候选动作数量或时间上限无效")
    bounded = [op for op in plan["actions"] if op["at"] <= last_second][:cap]
    truncated = len(bounded) != len(plan["actions"])
    plan = {**plan, "actions": bounded}
    prior = plan.get("native") or {}
    if prior.get("strictReplayed") and not truncated and prior.get("resolvedActions") == bounded:
        return verify_once(plan, worker, output, low_latency=low_latency)
    deploy_on_ready = plan.get("deployOnReady", False)
    deploy_any_ready = plan.get("deployAnyReady", False)
    redeploy = plan.get("redeploy", False)
    relocate_deployments = plan.get("relocateDeployments", False)
    night_lighting = plan.get("nightLighting", False)
    if any(type(value) is not bool for value in (deploy_on_ready, deploy_any_ready, redeploy, relocate_deployments, night_lighting)):
        raise replay_input.ReplayInputError("部署策略开关必须为布尔值")
    if relocate_deployments and not deploy_on_ready:
        raise replay_input.ReplayInputError("原生部署改位需要按就绪顺序部署")
    if night_lighting and (not relocate_deployments or plan["stageId"] == replay_input.SUPPORTED_STAGE):
        raise replay_input.ReplayInputError("关卡照明需要启用原生部署改位")
    if deploy_any_ready and (not deploy_on_ready or relocate_deployments
                             or any(op["type"] != "deploy" for op in bounded)):
        raise replay_input.ReplayInputError("独立就绪部署需要固定格子的干员初次部署")
    stage_tool_tiles = plan.get("stageToolTiles", [])
    stage_tool = MATRIX_TOOLS.get(plan["stageId"]) if plan.get("modeInput") else None
    if (type(stage_tool_tiles) is not list or len(stage_tool_tiles) > 24
            or (stage_tool_tiles and (not stage_tool or not deploy_on_ready))
            or any(type(tile) is not dict or set(tile) != {"row", "col"}
                   or any(type(n) is not int or not 0 <= n < 128 for n in tile.values())
                   for tile in stage_tool_tiles)):
        raise replay_input.ReplayInputError("矩阵道具部署格无效")
    if not any(k in plan for k in ("autoSkills", "emergencySkills", "skillNotBefore", "stanceSkills", "reserves", "phaseGuards", "tokenTiles", "protectedTypes")) and not deploy_on_ready and not redeploy:
        return verify_once(plan, worker, output, low_latency=low_latency)
    roster = {unit["charId"] for unit in plan["squad"]}
    def names(key, values):
        if (type(values) is not list or len(values) > 12 or any(type(i) is not str or i not in roster for i in values)
                or len(set(values)) != len(values)):
            raise replay_input.ReplayInputError(f"{key} 必须是编队内不重复的干员 ID 列表")
        return values
    emergency = names("emergencySkills", plan.get("emergencySkills", []))
    stances = names("stanceSkills", plan.get("stanceSkills", []))
    guards = plan.get("phaseGuards", {"enemies": [], "skills": []})
    if type(guards) is not dict or set(guards) != {"enemies", "skills"}:
        raise replay_input.ReplayInputError("phaseGuards 需要 enemies 与 skills 两个列表")
    guard_enemies = guards["enemies"]
    guard_skills = names("phaseGuards.skills", guards["skills"])
    protected_types = plan.get("protectedTypes", [])
    for field, ids in (("phaseGuards.enemies", guard_enemies), ("protectedTypes", protected_types)):
        if (type(ids) is not list or len(ids) > 64 or any(type(e) is not str or not 0 < len(e) <= 128 for e in ids)
                or len(set(ids)) != len(ids)):
            raise replay_input.ReplayInputError(f"{field} 需要不重复的关卡敌人 ID 列表")
    not_before = plan.get("skillNotBefore", {})
    if type(not_before) is not dict or any(k not in roster or type(v) not in (float, int) or
            not 0 <= v <= replay_input.MAX_DURATION_SECONDS for k, v in not_before.items()):
        raise replay_input.ReplayInputError("skillNotBefore 需要编队干员 ID 和有效游戏秒数")
    selected = list(dict.fromkeys([*names("autoSkills", plan.get("autoSkills", [])), *emergency,
                                   *stances, *not_before, *guard_skills]))
    skill_targets = plan.get("skillTargetTiles", {})
    if (type(skill_targets) is not dict or not set(skill_targets) <= set(selected)
            or any(type(tiles) is not list or not 1 <= len(tiles) <= 256
                   or any(type(tile) is not dict or set(tile) != {"row", "col"}
                          or any(type(n) is not int or not 0 <= n < 128 for n in tile.values())
                          for tile in tiles)
                   for tiles in skill_targets.values())):
        raise replay_input.ReplayInputError("待敌开技需要编队内的开技干员和有效目标格")
    spares = plan.get("reserves", [])
    if type(spares) is not list or len(spares) > len(roster):
        raise replay_input.ReplayInputError("reserves 需要编队内的后备部署列表")
    assigned = {a["charId"] for a in bounded if a["type"] == "deploy"}
    keys = {m["charId"]: (1 << 31) | m.get("instId", i) for i, m in enumerate(plan["squad"], 1)}
    token_tiles = plan.get("tokenTiles", [])
    if (type(token_tiles) is not list or len(token_tiles) > 256 or
            (token_tiles and plan["stageId"] == replay_input.SUPPORTED_STAGE) or
            any(type(t) is not dict or set(t) != {"row", "col", "direction"} or
                type(t["direction"]) is not str or t["direction"] not in DIRECTIONS or
                any(type(t[k]) is not int or not 0 <= t[k] < 128 for k in ("row", "col")) for t in token_tiles)):
        raise replay_input.ReplayInputError("仅实验关卡可提供带有效原生格和朝向的 tokenTiles")
    reserves = []
    for op in spares:
        if (type(op) is not dict or set(op) != {"charId", "row", "col", "direction"}
                or type(op["charId"]) is not str or op["charId"] not in roster or op["charId"] in assigned
                or type(op["direction"]) is not str or op["direction"] not in DIRECTIONS
                or any(type(op[k]) is not int or not 0 <= op[k] < 256 for k in ("row", "col"))):
            raise replay_input.ReplayInputError("后备需要尚未首发的自有干员、有效原生格和朝向")
        assigned.add(op["charId"])
        reserves.append({**op, "key": keys[op["charId"]]})
    manifest = json.loads((worker / "stage-manifest.json").read_text(encoding="utf-8-sig"))
    dest = output.resolve()
    if any(dest == root or root in dest.parents or dest in root.parents
           for root in (worker.resolve(), Path(manifest["gameDir"]).resolve())):
        raise ValueError("证据目录必须与隔离 worker 及客户端安装目录分开")
    output.mkdir(parents=True, exist_ok=False)
    generation = output / "generation"
    observed = verify_once(plan, worker, generation, (selected, cap - len(bounded), last_second, deploy_on_ready,
                                                     redeploy, emergency, not_before, stances, reserves,
                                                     guard_enemies, guard_skills, token_tiles, keys, protected_types,
                                                     relocate_deployments, night_lighting, deploy_any_ready,
                                                     stage_tool, stage_tool_tiles, skill_targets),
                           low_latency=low_latency)
    observed["strictReplayRequired"] = True
    progress = generation / "solver-feedback.json.progress.json"
    if progress.is_file():
        observed["feedback"] = json.loads(progress.read_text(encoding="utf-8"))
    stats = generation / "solver-feedback.json.stats.json"
    if stats.is_file():
        observed["statsReport"] = str(stats.resolve())
    feedback = generation / "solver-feedback.json"
    if not feedback.is_file():
        return {**observed, "status": "error", "error": observed.get("error", "原生生成运行未导出实际 Journal")}
    raw = json.loads(feedback.read_text(encoding="utf-8"))
    logs = raw.pop("logs")
    observed["feedback"] = raw
    try:
        cards = list(witnessed_tokens(plan, keys, raw.get("tokenCards", [])).values())
        stage_cards = witnessed_stage_cards(plan, raw.get("stageCards", []))
        actions, added, replaced, called, consumed, side_effects = resolved_actions(
            plan, logs, selected, redeploy, reserves, cards, not observed.get("replayQueue"),
            raw.get("tokenRetreats", []), raw.get("relocatedDeploys", []), stage_cards)
    except ValueError as error:
        return {**observed, "status": "error", "error": (observed.get("error", "") + " " + str(error)).strip()}
    token_count = sum(a["type"] == "tokenDeploy" for a in actions)
    observed.update(resolvedActions=actions, autoSkillCount=added, redeployCount=replaced, reserveCount=called,
                    tokenCount=token_count, nativeTokenCards=cards,
                    nativeSideEffects=side_effects, plannedActionsConsumed=consumed)
    stage_evidence = {"nativeStageCards": list(stage_cards.values())} if stage_cards else {}
    observed.update(stage_evidence)
    # A native defeat can precede a planned deployment. Match the actions the
    # Journal actually recorded against BattleStats before using that feedback.
    recorded = observed.pop("recordedDeployments", None)
    if recorded is not None:
        missing = {op["charId"] for op in actions if op["type"] == "deploy"}.difference(recorded)
        if missing:
            return {**observed, "status": "error", "error": "原生部署记录缺少 " + ", ".join(sorted(missing))}
    if observed.get("replayQueue"):
        return observed
    # An on-ready formation may finish the map before its last deployment.
    # Its witnessed prefix is a new candidate and still needs ordinary replay.
    if consumed != len(bounded) and not deploy_on_ready:
        return {**observed, "status": "error", "error": f"实际 Journal 仅确认了 {consumed}/{len(bounded)} 条计划动作"}
    if raw["queuedSkills"] != added:
        return {**observed, "status": "error", "error": "原生操作入口接受开技，但实际 Journal 没有对应的新增动作"}
    if raw.get("queuedRedeploys", 0) != replaced or raw.get("queuedReserves", 0) != called:
        return {**observed, "status": "error", "error": "原生补位请求与实际 Journal 新增部署数量不一致"}
    planned_tokens = sum(a["type"] == "tokenDeploy" for a in bounded)
    if raw.get("queuedTokens", 0) != token_count - planned_tokens:
        return {**observed, "status": "error", "error": "实际 Journal 的召唤部署与真实召唤牌操作数量不符"}
    stage_count = sum(a["type"] == "stageDeploy" for a in actions)
    planned_stage_count = sum(a["type"] == "stageDeploy" for a in bounded)
    if raw.get("queuedStageDeploys", 0) != stage_count - planned_stage_count:
        return {**observed, "status": "error", "error": "实际 Journal 的道具部署与原生道具牌操作数量不符"}
    within_limits = [op for op in actions if op["at"] <= last_second][:cap]
    truncated = truncated or len(within_limits) != len(actions)
    possible_win = raw["gameResult"] == 1 and raw["remainingLife"] > 0
    if "modeInput" in plan and observed.get("completeState") is not None:
        possible_win = possible_win and observed["completeState"] == 3
    if possible_win and plan.get("goal", "perfect") == "perfect":
        possible_win = (raw["remainingLife"] == raw["maxLife"] and raw["missedEnemies"] == 0
                        and (not plan.get("exactEnemyCount", True) or raw["killedEnemies"] == plan["expectedEnemies"]))
    if not (truncated or observed["status"] == "verified" or possible_win):
        return observed
    strict = verify_once({**plan, "actions": within_limits, "nativeTokenCards": cards, **stage_evidence}, worker, output / "strict",
                         low_latency=low_latency)
    if side_effects and not truncated and strict["status"] in ("verified", "not-cleared") and any(
            strict.get(k) != raw.get(k) for k in ("remainingLife", "killedEnemies", "validKilledEnemies", "missedEnemies", "gameResult")):
        strict = {**strict, "status": "error", "error": "包含原生召唤物撤离的动作在普通回放中出现结算差异"}
    settled = strict["status"] in ("verified", "not-cleared")
    return {**strict, "strictReplayRequired": not settled, "strictReplayed": settled,
            "generationReport": observed["report"], "statsReport": observed.get("statsReport"),
            "feedback": raw, "resolvedActions": within_limits, "autoSkillCount": added,
            "nativeTokenCards": cards, "tokenCount": token_count,
            "redeployCount": replaced, "reserveCount": called, "nativeSideEffects": side_effects,
            "plannedActionsConsumed": consumed, **stage_evidence}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker", type=Path, required=True)
    parser.add_argument("--low-latency", action="store_true")
    parser.add_argument("--output", type=Path, required=True, help="New directory for native evidence")
    args = parser.parse_args()
    try:
        raw = sys.stdin.buffer.read(replay_input.MAX_REQUEST_BYTES + 1)
        if len(raw) > replay_input.MAX_REQUEST_BYTES:
            raise replay_input.ReplayInputError("候选输入超过回放大小上限")
        plan = json.loads(raw.decode("utf-8-sig"))
        result = verify(plan, args.worker, args.output, low_latency=args.low_latency)
    except replay_input.ReplayInputError as error:
        result = {"status": "unsupported", "error": str(error)}
    except (ValueError, KeyError, TypeError, AttributeError, OSError, RecursionError, OverflowError) as error:
        result = {"status": "error", "error": str(error)}
    print(json.dumps(result, separators=(",", ":"), allow_nan=False))


if __name__ == "__main__":
    main()
