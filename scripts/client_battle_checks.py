"""Cross-check one client quest battle against its server capture and player save."""

import hashlib
import json
import secrets
from collections import Counter


def require(condition, message):
    if not condition:
        raise ValueError(message)


def battle_cipher(login_time, iv):
    try:
        from Crypto.Cipher import AES
    except ImportError:
        raise ValueError("读取战报需要安装 pycryptodome") from None
    # 与 dtnext-rules-core/report.rs 的战报格式保持一致。
    key = hashlib.md5(f"pM6Umv*^hVQuB6t&{login_time}".encode()).digest()
    return AES.new(key, AES.MODE_CBC, iv)


def read_report(data, login_time):
    raw = bytes.fromhex(data)
    plain = battle_cipher(login_time, raw[-16:]).decrypt(raw[:-16])
    from Crypto.Util.Padding import unpad
    return json.loads(unpad(plain, 16))


def battle_report(login_time, fields):
    """Encode synthetic reports for local HTTP scenarios only."""
    iv = secrets.token_bytes(16)
    cipher = battle_cipher(login_time, iv)
    from Crypto.Util.Padding import pad
    return (cipher.encrypt(pad(json.dumps(fields).encode(), 16)) + iv).hex()


def snapshot(admin, stage, mission, *, after=False):
    def read(section):
        return admin.api(f"players/{admin.uid}/save/{section}")["value"]

    require(mission in {f"weekly_70{i}" for i in range(1, 7)}, "请选择通关次数周任务 weekly_701 至 weekly_706")
    task = read("mission")["missions"]["WEEKLY"].get(mission)
    require(task and (task["state"] == 2 or (after and task["state"] == 3)),
            f"周任务 {mission} 未处于进行中或刚完成状态")
    return {
        "stage": read("dungeon")["stages"][stage],
        "login": read("pushFlags")["status"],
        "status": read("status"),
        "inventory": read("inventory"),
        "mission": task["progress"][0]["value"],
    }


def receipt(admin, requests, path):
    matches = [row for row in requests if row["path"] == path]
    require(len(matches) == 1, f"{path} 需要恰好一次请求，实测 {len(matches)} 次")
    row = matches[0]
    require(row["status"] == 200, f"{path} HTTP {row['status']}")
    item = admin.api(f"capture/{row['seq']}")["item"]
    require(not item["reqTruncated"] and not item["respTruncated"], f"{path} 正文超出抓包上限")
    body, response = json.loads(item["reqBody"]), json.loads(item["respBody"])
    require(response.get("result", 0) == 0, f"{path} result={response.get('result')!r}")
    row["checked"] = True
    return row["seq"], body, response


def replay_data(admin, stage):
    data = admin.api(f"players/{admin.uid}/replays/{stage}")
    require(data["stageId"] == stage and data["battleReplay"], f"{stage} 录像不可用")
    return data["battleReplay"]


def verify_saved_replay(admin, requests, stage, evidence):
    seq, request, _ = receipt(admin, requests, "/quest/saveBattleReplay")
    require(seq > evidence["finishSeq"] and request["battleId"] == evidence["battleId"],
            "录像未关联本次结算")
    replay = replay_data(admin, stage)
    require(replay == request["battleReplay"], "录像回读与本场上传内容不符")
    dungeon = admin.api(f"players/{admin.uid}/save/dungeon")["value"]
    require(dungeon["stages"][stage]["hasBattleReplay"] == 1, "保存录像后代理标记未开启")
    evidence.update(saveReplaySeq=seq, replayLength=len(replay))


def verify_loaded_replay(admin, requests, stage, data, evidence):
    if not any(row["path"] == "/quest/getBattleReplay" for row in requests):
        return
    seq, request, response = receipt(admin, requests, "/quest/getBattleReplay")
    require(seq < evidence["startSeq"] and request["stageId"] == stage, "读取录像的时序或关卡不符")
    require(response["battleReplay"] == data, "客户端获取的录像与存档不符")
    evidence["loadReplaySeq"] = seq


def verify_ap(admin, before, after, start, finish, spec, evidence):
    period = admin.api("overview")["apRegeneration"]["secondsPerPoint"]
    require(period and period > 0, "内容包未提供理智恢复周期")
    charged = 0 if start["isApProtect"] else spec["apCost"]
    refund = finish["apFailReturn"]
    at_start = start["playerDataDelta"]["modified"].get("status", {})
    spent = at_start.get("ap", before["ap"])
    clock = at_start.get("lastApAddTime", before["lastApAddTime"])

    def recovered(balance, at, until):
        if at <= 0 or balance >= before["maxAp"]:
            return 0
        return min(before["maxAp"] - balance, max(0, until - at) // period)

    early = recovered(before["ap"], before["lastApAddTime"], clock)
    late = recovered(spent, clock, after["lastApAddTime"])
    evidence["ap"] = {"before": before["ap"], "start": spent, "after": after["ap"],
                      "charged": charged, "refund": refund, "recovered": early + late}
    require(spent == before["ap"] + early - charged, "开战扣除理智与预期不符")
    expected = min(charged, start["apFailReturn"]) if evidence["outcome"] == "loss" else 0
    require(refund == expected, f"理智返还应为 {expected}，实际 {refund}")
    require(after["ap"] == spent + late + refund, "结算后理智与扣费、恢复和返还不符")


def verify_rewards(before, after, finish, evidence):
    wallet = {"GOLD": "gold", "DIAMOND": "androidDiamond", "DIAMOND_SHD": "diamondShard"}
    amounts = Counter()
    ordinary = Counter()
    for name in ("rewards", "firstRewards", "unusualRewards", "additionalRewards",
                 "overrideRewards", "diamondMaterialRewards", "furnitureRewards"):
        for reward in finish.get(name, []):
            key = wallet.get(reward["type"])
            if name == "rewards":
                ordinary[reward["id"]] += reward["count"]
            amounts[("status", key) if key else ("inventory", reward["id"])] += reward["count"]
    evidence["rewards"] = changes = {}
    for (part, key), count in amounts.items():
        a, b = before[part].get(key, 0), after[part].get(key, 0)
        changes[f"{part}.{key}"] = {"before": a, "after": b, "count": count}
        require(count > 0 and b - a == count, f"{key} 返回 {count}，实际入账 {b - a}")
    require(bool(amounts) == (evidence["outcome"] == "win"), "掉落与本场胜负不符")
    if "clientDrops" in evidence and evidence["outcome"] == "win":
        shown = Counter()
        for drop in evidence["clientDrops"]:
            shown[drop["itemId"]] += drop["count"]
        require(ordinary == shown, "代理读取的常规掉落与结算回执不同")
    if not amounts:
        require(before["inventory"] == after["inventory"] and
                before["status"]["gold"] == after["status"]["gold"], "失败后库存或龙门币发生变化")


def verify(admin, requests, before, spec, evidence):
    stage, mission = spec["stageId"], spec["mission"]
    first, command, start = receipt(admin, requests, "/quest/battleStart")
    last, body, finish = receipt(admin, requests, "/quest/battleFinish")
    replay = bool(command["isReplay"])
    evidence.update(stageId=command["stageId"], replay=replay, startSeq=first,
                    finishSeq=last, battleId=start["battleId"])
    require(first < last and start["battleId"], "开战与结算顺序或战斗编号异常")
    require(command["stageId"] == stage and not command.get("usePracticeTicket")
            and not command.get("battleType"), f"期望 {stage} 单场正式作战")
    require(replay == spec["replay"], "开战代理标记与预期不符")
    report = read_report(body["data"], before["login"])
    require(report["battleId"] == start["battleId"] and report.get("stageId", stage) == stage,
            "本次战报的战斗编号或关卡不匹配")
    rank = report["completeState"]
    require(rank in (1, 2, 3), f"战报 completeState={rank!r} 无效")
    won = rank >= 2
    evidence.update(completeState=rank, outcome="win" if won else "loss", stars=rank if won else 0)
    stats = report["battleData"]["stats"]
    evidence.update(kills=report["killCnt"], giveUp=report["giveUp"],
                    deployments={item["Key"]["charId"]: item["Value"] for item in stats.get("charStats") or []
                                 if item["Key"]["counterType"] == "SPAWN" and item["Value"] > 0})
    if won:
        require(evidence["deployments"], "通关战报无干员部署记录")
    after = snapshot(admin, stage, mission, after=True)
    old, new = before["stage"], after["stage"]
    evidence["stage"] = {"before": old, "after": new}
    evidence["mission"] = {"id": mission, "before": before["mission"], "after": after["mission"]}
    require(new["startTimes"] == old.get("startTimes", 0) + 1, "开战次数未增加一次")
    require(new["completeTimes"] == old.get("completeTimes", 0) + int(won), "通关次数与战报不符")
    require(new["state"] == max(old.get("state", 0), rank), "关卡存档状态与战报不符")
    require(after["mission"] == before["mission"] + int(won), f"周任务 {mission} 进度与战报不符")
    verify_ap(admin, before["status"], after["status"], start, finish, spec, evidence)
    verify_rewards(before, after, finish, evidence)
    for key, minimum in spec.get("minRewards", {}).items():
        require(evidence["rewards"].get(key, {}).get("count", 0) >= minimum,
                f"{key} 掉落少于 {minimum}")
    if replay:
        require(old["hasBattleReplay"] and new["hasBattleReplay"], "代理录像标记缺失")
        require(not any(data and data.get("stats", {}).get("autoReplayCancelled")
                        for data in (report.get("battleData"), body.get("battleData"))), "代理作战被接管")
        data = replay_data(admin, stage)
        evidence["replayLength"] = len(data)
        verify_loaded_replay(admin, requests, stage, data, evidence)
    elif any(row["path"] == "/quest/saveBattleReplay" for row in requests):
        verify_saved_replay(admin, requests, stage, evidence)
    require(evidence["outcome"] == spec["outcome"], f"实际战斗结果为 {evidence['outcome']}")
    if "stars" in spec:
        require(evidence["stars"] == spec["stars"], f"实际战斗星级为 {evidence['stars']}")
