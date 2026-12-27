"""Run ordered special-mode scenarios on an isolated local server using synthetic reports."""

import argparse
import json
import sys
import time
from pathlib import Path

from client_battle_checks import battle_report, require
from client_game_http import GameHTTP
from client_test import Admin, elapsed


class Session:
    def __init__(self, game, admin):
        self.game = game
        self.admin = admin
        game.login()
        user = game.sync()
        self.login_time = user["pushFlags"]["status"]
        self.slots = [
            {"charInstId": int(key), "skillIndex": 0}
            for key, char in sorted(user["troop"]["chars"].items(), key=lambda x: int(x[0]))
            if not char.get("tmpl") and char.get("skills")
        ]
        require(self.slots, "测试号缺少可用干员")

    def save(self, section):
        return self.admin.api(f"players/{self.admin.uid}/save/{section}")["value"]

    def battle(self, log, mode, stage, rank, start, **extra):
        require(rank in (1, 2, 3), "completeState 应为 1、2 或 3")
        entry = {"stageId": stage, "completeState": rank, **extra}
        log["battles"].append(entry)
        reply = self.game.post(f"/{mode}/battleStart", start)
        require(reply.get("battleId"), f"{stage} 未返回战斗编号")
        entry["battleId"] = reply["battleId"]
        body = {"data": battle_report(self.login_time, entry)}
        if mode != "tower":
            body["battleData"] = {}
        result = self.game.post(f"/{mode}/battleFinish", body)
        return entry, reply, result


def crisis(session, case, log):
    info = session.game.post("/crisisV2/getInfo")["info"]
    map_id = case["mapId"]
    require(map_id in info.get("mapStageDataMap", {}), f"当前危机合约赛季没有地图 {map_id}")
    stage = info["mapStageDataMap"][map_id]
    graph = info["mapDetailDataMap"][map_id]
    log["season"] = info["seasonId"]
    log["mapId"] = map_id

    def record():
        season = session.save("crisisV2")["seasons"][info["seasonId"]]
        return season["permanent"] if stage["stageType"] == "PERMANENT" else season["temporary"][map_id]

    for run in case["runs"]:
        before = record()
        slots = run["runeSlots"]
        runes = [graph["nodeDataMap"][slot]["runeId"] for slot in slots]
        body = {"mapId": map_id, "runeSlots": slots, "squad": {"slots": session.slots[:1]}}
        entry, _, result = session.battle(log, "crisisV2", stage["stageId"], run["completeState"], body)
        after = record()
        score = run["score"]
        previous = before["scoreTotal"]
        improved = sum(score) > sum(previous)
        entry.update(runeSlots=slots, runeIds=result["runeIds"], score=result["scoreCurrent"],
                     before=previous, after=after["scoreTotal"], newRecord=result["isNewRecord"])
        require(result["mapId"] == map_id and result["runeIds"] == runes, "合约地图或指标不符")
        require(result["scoreCurrent"] == score and result["scoreRecord"] == previous
                and result["isNewRecord"] == improved, "合约得分或破纪录标记不符")
        require(after["scoreTotal"] == (score if improved else previous), "合约最高分回读不符")
        if run["completeState"] == 1:
            require(before == after, "合约失败修改了地图记录")
        else:
            require(after["state"] and all(
                after["exRunes" if slot in (graph.get("dailyRuneUnlcokDataMap") or {}) else "rune"][slot] == 3
                for slot in slots), "合约通关后指标未完成")


def tower(session, case, log):
    post = session.game.post
    tower_id = log["tower"] = case["tower"]
    before = session.save("tower")
    require(before["current"]["status"]["state"] == "NONE", "测试号已有未结算的保全对局")
    inventory = session.save("inventory")
    post("/tower/createGame", {"tower": tower_id, "isHard": case.get("isHard", False)})
    post("/tower/initGodCard", {"godCardId": case["godCardId"]})
    post("/tower/initGame", {"strategy": case.get("strategy", "OPTIMIZE"),
                             "tactical": case.get("tactical", {})})
    slots = session.slots[:case["rosterSize"]]
    post("/tower/initCard", {"slots": slots, "assist": []})
    current = session.save("tower")["current"]
    levels = [layer["id"] for layer in current["layer"]]
    require(levels == case["levels"], "保全层序与计划不符")
    require(len(current["cards"]) == len(slots), "保全初始编队人数不符")
    pending = log["pending"] = {}
    for index, stage in enumerate(levels):
        for rank in ([1, 3] if stage in case.get("retry", []) else [3]):
            require(current["status"]["state"] == "STANDBY"
                    and current["status"]["coord"] == index, f"{stage} 未进入待战状态")
            tries = current["layer"][index]["try"]
            entry, _, result = session.battle(log, "tower", stage, rank, {"stageId": stage})
            current = session.save("tower")["current"]
            layer = current["layer"][index]
            entry.update(coord=current["status"]["coord"], state=current["status"]["state"],
                         tries=layer["try"], drops=result["drop"])
            require(layer["id"] == stage and layer["try"] == tries + 1
                    and bool(layer["pass"]) == (rank == 3)
                    and entry["coord"] == index + int(rank == 3), f"{stage} 层进度不符")
            require(rank == 3 or not entry["drops"], "失败层发放了奖励")
            for drop in entry["drops"]:
                key = drop["itemId"]
                require(drop["before"] == pending.get(key, 0)
                        and drop["after"] >= drop["before"], f"{key} 层间累计数量不符")
                pending[key] = drop["after"]
        while current["status"]["state"] == "RECRUIT":
            halftime = current["halftime"]
            group = next((group for group in halftime["candidate"] if group["cards"]), None)
            require(group, f"{stage} 没有可增调的干员")
            char = group["cards"][0]["charId"]
            size = len(current["cards"])
            post("/tower/recruit", {"groupId": group["groupId"], "charId": char, "giveUp": False})
            current = session.save("tower")["current"]
            require(len(current["cards"]) == size + 1 and
                    current["halftime"]["count"] == halftime["count"] - 1, "保全增调未生效")
            entry.setdefault("recruits", []).append(char)
        if current["status"]["state"] == "SUB_GOD_CARD_RECRUIT":
            sub = entry["subGodCardId"] = case["subGodCardId"]
            post("/tower/chooseSubGodCard", {"subGodCardId": sub})
            current = session.save("tower")["current"]
            require(current["godCard"]["subGodCardId"] == sub, "保全导能配件选择未保存")
    require(current["status"]["state"] == "END", "末层通过后对局未结束")
    post("/tower/settleGame")
    after = session.save("tower")
    saved = session.save("inventory")
    best = "hardBest" if case.get("isHard") else "best"
    log["best"] = after["outer"]["towers"][tower_id][best]
    require(after["current"]["status"]["state"] == "NONE" and log["best"] == len(levels),
            "保全结算后对局或最佳记录不符")
    require(pending, "保全全程未返回任何酬劳档位")
    log["deposited"] = {}
    for key, count in pending.items():
        used = before["season"]["period"]["items"].get(key, 0)
        deposited = saved.get(key, 0) - inventory.get(key, 0)
        log["deposited"][key] = deposited
        require(after["season"]["period"]["items"][key] == used + count
                and deposited >= count, f"保全酬劳 {key} 入账不符")


def campaign(session, case, log):
    period = session.admin.api("overview")["apRegeneration"]["secondsPerPoint"]
    for run in case["runs"]:
        stage = run["stageId"]
        before = session.save("campaignsV2")
        status = session.save("status")
        require(stage in before["open"]["permanent"] or stage == before["open"]["rotate"],
                f"{stage} 当前不是可获合成玉的剿灭委托")
        body = {"stageId": stage, "squad": {"slots": session.slots[:1]},
                "usePracticeTicket": False, "isReplay": False}
        entry, start, result = session.battle(log, "campaignV2", stage, run["completeState"], body,
                                             killCnt=run["killCnt"])
        after = session.save("campaignsV2")
        settled = session.save("status")
        old_fee = before["campaignCurrentFee"]
        earned = min(run["diamondShard"], max(0, before["campaignTotalFee"] - old_fee))
        fee = after["campaignCurrentFee"]
        maximum = after["instances"][stage]["maxKills"]
        old_max = before["instances"].get(stage, {}).get("maxKills", 0)
        debit = start["playerDataDelta"]["modified"].get("status", {})
        clock = status["lastApAddTime"]
        ticks = (debit.get("lastApAddTime", clock) - clock) // period if clock > 0 else 0
        regen = min(max(0, status["maxAp"] - status["ap"]), max(0, ticks))
        entry.update(before=old_fee, after=fee, diamondShard=settled["diamondShard"] - status["diamondShard"],
                     previousMax=old_max, maxKills=maximum, apBefore=status["ap"], apRecovered=regen,
                     apAfter=settled["ap"], refund=result["apFailReturn"])
        require(maximum == max(old_max, run["killCnt"]),
                "剿灭最高击杀数回读不符")
        require(result["currentFeeBefore"] == old_fee and result["currentFeeAfter"] == fee
                and fee == old_fee + earned, "剿灭周额度结算不符")
        drops = sum(item["count"] for item in result["diamondMaterialRewards"] if item["id"] == "4003")
        require(drops == earned == entry["diamondShard"], "剿灭合成玉入账不符")
        require(result["apFailReturn"] == run["apReturn"], "剿灭击杀档位返还理智不符")
        require(status["ap"] + regen - run["apCost"] == debit["ap"] == settled["ap"] - run["apReturn"],
                "剿灭净消耗理智不符")


MODES = {"crisisV2": crisis, "tower": tower, "campaignV2": campaign}


def run(args):
    cases = json.loads(args.plan.read_bytes())["cases"]
    require(cases, "缺少待执行的玩法")
    game = GameHTTP(args.game_port, args.uid)
    report = {"source": "local-http", "simulatedBattleReports": True, "cases": [],
              "scope": "本机协议执行，不含开发与交互排障。未运行 PC 客户端。",
              "requests": game.requests, "aiCalls": 0, "tokens": 0, "passed": False}
    started = time.monotonic()
    try:
        session = Session(game, Admin(args))
        sections = set()
        for case in cases:
            mode = case["mode"]
            require(mode in MODES, f"未知玩法 {mode}")
            sections.add("campaignsV2" if mode == "campaignV2" else mode)
            item = {"mode": mode, "battles": [], "passed": False}
            report["cases"].append(item)
            mark = time.monotonic()
            try:
                MODES[mode](session, case, item)
                require(item["battles"], f"{mode} 未执行任何战斗")
                item["passed"] = True
            finally:
                item["ms"] = elapsed(mark)
        saved = {name: session.save(name) for name in sorted(sections)}
        user = game.relogin()
        for name, value in saved.items():
            require(user[name] == value, f"{name} 重新登录后进度不一致")
        report.update(reloginVerified=list(saved), passed=True)
    except Exception as error:
        report["error"] = f"{type(error).__name__} {error}"
    finally:
        report["ms"] = elapsed(started)
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="在本机隔离测试服提交模拟战报，按计划执行特殊战斗并回读存档。",
        epilog="""计划的 cases 数组按顺序执行。所选关卡和赛季必须已开放。
crisisV2 使用 mapId 及 runs，每场填 runeSlots、completeState 和预期六维 score。
tower 使用 tower、godCardId、subGodCardId、rosterSize、levels。retry 指定先失败再通关的层 ID。
campaignV2 使用 runs，每场填 stageId、completeState、killCnt、apCost、apReturn 和未封顶的 diamondShard。""",
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("plan", type=Path, help="按顺序列出 cases，mode 可用 crisisV2、tower 或 campaignV2")
    parser.add_argument("--game-port", type=int, required=True)
    parser.add_argument("--admin-port", type=int, required=True)
    parser.add_argument("--token-file", type=Path, required=True)
    parser.add_argument("--uid", default="1")
    parser.add_argument("--report", type=Path, required=True)
    report = run(parser.parse_args(argv))
    print("PASS" if report["passed"] else "FAIL", report["ms"], "ms", report.get("error", ""))
    return int(not report["passed"])


if __name__ == "__main__":
    sys.exit(main())
