"""Drive a single native quest run via the local MAA bridge."""

import base64
import hashlib
import io
import json
import time
import zipfile

from client_battle_checks import replay_data, require, snapshot, verify


def prepare_battle(spec, base):
    stage = spec["stageId"]
    strategy = spec.setdefault("strategy", "deploy")
    require(strategy in ("deploy", "replay", "auto"), "strategy 应为 deploy、replay 或 auto")
    require(spec.setdefault("outcome", "win") in ("win", "loss"), "outcome 应为 win 或 loss")
    if spec.get("retreat"):
        require(strategy == "deploy" and spec["outcome"] == "loss", "撤退场景只能使用部署作业并预期失败")
    require(isinstance(spec.get("apCost"), int) and spec["apCost"] >= 0, "请提供关卡理智消耗 apCost")
    spec.setdefault("mission", "weekly_701")
    if strategy != "replay":
        plan = spec["plan"]
        if isinstance(plan, str):
            spec["plan"] = plan = json.loads((base / plan).read_bytes())
        require(plan["stage_name"] == stage and plan.get("actions"), f"{stage} 作业关卡不匹配或没有动作")
        if spec["outcome"] == "win":
            require(any(a.get("type") in ("Deploy", "部署") for a in plan["actions"]), "胜利作业必须部署干员")


def digest(data):
    return hashlib.sha256(data.encode()).hexdigest()


def inspect_replay(data, stage):
    with zipfile.ZipFile(io.BytesIO(base64.b64decode(data, validate=True))) as archive:
        with archive.open("default_entry") as entry:
            journal = json.load(entry)["journal"]
    meta = journal["metadata"]
    require(meta["stageId"] == stage, "原生录像内部关卡不匹配")
    return {"hash": digest(data), "metadata": meta, "squad": journal["squad"]}


def archive_battle(directory, spec, evidence, data):
    folder = directory / evidence["replayHash"]
    folder.mkdir(parents=True, exist_ok=True)
    replay = {k: v for k, v in spec.items() if k not in ("plan", "replay")}
    replay.update(strategy="replay", replayHash=evidence["replayHash"])
    name = evidence["stageId"]
    bundle = {"cases": [{"name": f"{name} 代理", "steps": [{"battle": replay}]}],
              "evidence": evidence, "battleReplay": data}
    if "plan" in spec:
        bundle["plan"] = spec["plan"]
    path = folder / f"{digest(evidence['battleId'])}.json"
    path.write_text(json.dumps(bundle, ensure_ascii=False, indent=2), encoding="utf-8")
    evidence["archive"] = str(path)


def poll(deadline):
    require(time.monotonic() < deadline, "等待战斗超时")
    time.sleep(0.4)


def start(client, deadline, spec, record):
    evidence = record["battle"]
    stage = spec["stageId"]
    state = client.call("maa_state", {}, deadline)
    require(state["enabled"] and not state["busy"] and state["status"] not in ("running", "paused")
            and state["fight"]["status"] != "running", "MAA 正在运行其他任务或未就绪")
    if spec["replay"]:
        record["attempted"] = True
        client.call("maa_task", {"task": "Fight", "action": "start", "stage": stage,
                                 "stageDifficulty": 1, "times": 1}, deadline)
        return
    evidence["phase"] = "import"
    plugins = client.call("plugin_list", {}, deadline)
    options = next(row["config"] for row in plugins["runtime"] if row["id"] == "maa")
    require(options["maaRunCount"] == 1 and options["maaAutoSquad"], "请启用自动编队且次数设为 1")
    plan = json.dumps(spec["plan"], ensure_ascii=False, sort_keys=True)
    client.call("maa_import", {"text": plan}, deadline)
    while True:
        state = client.call("maa_state", {}, deadline)
        if not state["busy"]:
            require(state["canStart"] and state["loaded"] and state["stageName"] == stage,
                    state.get("message", "作业未就绪"))
            break
        poll(deadline)
    evidence["phase"] = "navigate"
    client.local(deadline)
    record["attempted"] = True
    client.call("maa_action", {"action": "auto_start"}, deadline)


def finish_defeat(client, deadline, retreat, evidence):
    root = "BATTLE/UILoader/UI(Clone)/orthogonal_root/panel_root_scaler/"

    def press(path, delay):
        path = root + path
        while True:
            nodes = client.call("ui_find", {"path": path}, deadline)["matches"]
            if len(nodes) == 1 and nodes[0].get("interactable"):
                break
            poll(deadline)
        time.sleep(delay)
        client.local(deadline)
        reply = client.call("ui_click", {"path": path}, deadline)
        evidence.setdefault("confirmed", []).append(reply["path"])

    client.call("maa_action", {"action": "stop"}, deadline)
    evidence["phase"] = "failure_prompt"
    if retreat:
        press("group_static/panel_topbar/btn_menu", 0.3)
        press("group_top/panel_battlesystemmenu/style_default/group_buttons/btn_confirm_finish", 0.7)
    press("group_top/panel_battlefailed", 2.2)
    while client.local(deadline)["scene"]["name"] != "battle_finish":
        poll(deadline)
    return "loss"


def leave_defeat(client, deadline, evidence):
    evidence["phase"] = "defeat_return"
    match = {"stageId": evidence["stageId"], "battleId": evidence["battleId"]}
    while True:
        reply = client.call("battle_dismiss_defeat", match, deadline)
        if reply["sent"]:
            break
        require(reply["screen"] not in ("blocked", "stage", "menu"), "未找到匹配的失败结算")
        poll(deadline)
    while client.local(deadline)["scene"]["name"] != "home":
        poll(deadline)
    evidence["returned"] = True


def monitor(client, deadline, spec, evidence):
    mark = time.monotonic()
    last = None
    replay = spec["replay"]
    while True:
        if replay:
            state = client.call("maa_task", {"task": "Fight", "action": "status"}, deadline)
        else:
            state = client.call("maa_state", {}, deadline)
        phase = state.get("phase", state["status"])
        status = state["status"]
        evidence["phase"] = phase
        key = phase, state.get("index"), status
        if key != last:
            last = key
            item = {k: state[k] for k in ("phase", "index", "status", "message") if k in state}
            evidence["trace"].append(dict(item, ms=round((time.monotonic() - mark) * 1000)))
        if (not replay and spec["outcome"] == "loss" and phase == "battle" and status == "running"
                and (spec.get("retreat") or state["index"] > state["total"])
                and client.call("battle_state", {}, deadline).get("playing")):
            evidence["requirements"] = state.get("requirements", [])
            return finish_defeat(client, deadline, spec.get("retreat"), evidence)
        if status != "running":
            evidence["requirements"] = state.get("requirements", [])
            evidence["logs"] = state.get("logs", [])
            if replay:
                evidence["clientDrops"] = state.get("lastDrops", [])
            if status == "defeat" or (status == "error" and "本轮战斗失败" in state.get("message", "")):
                return "loss"
            require(status == "completed" and state.get("completed" if replay else "completedRuns") == 1,
                    state.get("message") or f"作战异常停止 {status}")
            return "win"
        poll(deadline)


def run_battle(client, admin, params, deadline, report):
    record = report["steps"][-1]
    evidence = {"phase": "prepare", "stageId": params["stageId"], "trace": []}
    record.update(attempted=False, aiCalls=0, tokens=0, battle=evidence)
    rows = report["requests"]
    admin.collect(rows)
    offset = len(rows)
    before = snapshot(admin, params["stageId"], params["mission"])
    strategy = params["strategy"]
    resources = admin.api("overview")["resources"]
    evidence.update(strategy=strategy, package=resources["contentHash"], release=resources["packageRelease"])
    if "plan" in params:
        evidence["planHash"] = digest(json.dumps(params["plan"], ensure_ascii=False, sort_keys=True))
    prior = replay_data(admin, params["stageId"]) if before["stage"]["hasBattleReplay"] else None
    replay = strategy != "deploy" and prior is not None
    if replay and "replayHash" in params:
        replay = params["replayHash"] == digest(prior)
    if replay:
        evidence["recording"] = inspect_replay(prior, params["stageId"])
    require(strategy != "replay" or replay, "原生录像不可用或版本不符")
    spec = dict(params, replay=replay)
    evidence["replay"] = replay
    start(client, deadline, spec, record)
    outcome = monitor(client, deadline, spec, evidence)
    evidence["phase"] = "settlement"
    admin.collect(rows)
    verify(admin, rows[offset:], before, spec, evidence)
    require(outcome == evidence["outcome"], "客户端与战报胜负不同")
    if evidence["stars"] == 3:
        data = replay_data(admin, spec["stageId"])
        if replay:
            require(prior == data, "代理过程中录像被替换")
            evidence["slot"] = "replayed"
        else:
            if "saveReplaySeq" in evidence:
                evidence["slot"] = "replaced" if prior else "created"
            else:
                require(prior and prior == data, "未观察到本场保存回执且原有录像不一致")
                evidence["slot"] = "preserved"
            evidence["recording"] = inspect_replay(data, spec["stageId"])
        evidence["replayHash"] = digest(data)
        if evidence["slot"] != "preserved":
            require(evidence["recording"]["metadata"]["killedEnemiesCnt"] == evidence["kills"],
                    "战报与原生录像击杀数不一致")
        if admin.battle_archive:
            evidence["phase"] = "archive"
            archive_battle(admin.battle_archive, spec, evidence, data)
    else:
        require("saveReplaySeq" not in evidence, "非三星战斗覆盖了录像")
        if prior:
            require(replay_data(admin, spec["stageId"]) == prior, "非三星战斗改变了已有录像")
            evidence["slot"] = "preserved"
        if not replay and outcome == "loss":
            leave_defeat(client, deadline, evidence)
    evidence["phase"] = "complete"
