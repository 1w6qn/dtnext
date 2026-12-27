"""Exercise exploration policies against an isolated local game server."""

import argparse
import json
import sys
import time
from pathlib import Path

from client_battle_checks import battle_report, require
from client_game_http import GameHTTP, GameHTTPError


def pick(options, priority):
    choices = sorted(options)
    require(choices, "当前状态没有可用选项")
    return next((item for item in priority if item in choices), choices[0])


class Exploration:
    def __init__(self, game, plan, steps):
        self.game = game
        self.plan = plan
        self.steps = steps
        self.user = game.sync()

    def act(self, action, **body):
        before = self.state()
        started = time.monotonic()
        reply = self.submit(action, body)
        self.user = self.game.sync()
        row = {"op": action, "from": before, "to": self.state(),
               "ms": round((time.monotonic() - started) * 1000)}
        self.steps.append(row)
        return reply

    def reenter(self):
        before = self.save()
        started = time.monotonic()
        self.user = self.game.relogin()
        require(self.save() == before, "重新登录后玩法存档发生变化")
        self.steps.append({"op": "relogin", "sameSave": True, "state": self.state(),
                           "ms": round((time.monotonic() - started) * 1000)})

    def report(self, battle_id, **fields):
        require(battle_id, "服务端未返回战斗编号")
        return battle_report(self.user["pushFlags"]["status"], {"battleId": battle_id, **fields})


class Castle(Exploration):
    def save(self):
        return self.user["rlv2"]

    def current(self):
        current = self.save().get("current")
        if current and any(value is not None for value in current.values()):
            return current

    def state(self):
        if not self.current():
            return "idle"
        player = self.current()["player"]
        return player["pending"][0]["type"] if player.get("pending") else player["state"]

    def submit(self, action, body):
        return self.game.post("/rlv2/" + action, body, expected_result="ok" if action == "giveUpGame" else 0)

    def event(self):
        return self.current()["player"]["pending"][0]["content"]

    def recruit(self):
        tickets = self.event()["initRecruit"]["tickets"]
        require(tickets, "没有初始招募券")
        for key in tickets:
            self.act("activeRecruitTicket", id=key)
            current = self.current()
            ticket = current["inventory"]["recruit"][key]
            require(ticket["state"] == 1, "招募券激活失败")
            population = current["player"]["property"]["population"]
            budget = population["max"] - population["cost"]
            owned = {ch["charId"] for ch in current["troop"]["chars"].values()}
            available = [ch for ch in ticket["list"] if ch["population"] <= budget
                         and not ch["isUpgrade"] and ch["charId"] not in owned]
            if not available:
                self.act("closeRecruitTicket", id=key)
                require(self.current()["inventory"]["recruit"][key]["state"] == 3, "招募券未关闭")
                continue
            priority = self.plan.get("operators", [])
            selected = min(available, key=lambda ch: (
                priority.index(ch["charId"]) if ch["charId"] in priority else len(priority),
                ch["population"], -ch["level"], ch["charId"]))
            self.act("recruitChar", ticketIndex=key, optionId=selected["instId"])
            saved = self.current()["inventory"]["recruit"][key]
            require(saved["state"] == 2 and saved["result"]["charId"] == selected["charId"],
                    "保存的干员与本次招募不一致")
            self.steps[-1].update(operator=selected["charId"], cost=selected["population"])
        self.act("finishEvent")
        require(self.state() == "WAIT_MOVE", "完成招募后未进入地图")

    def opening(self):
        require(not self.current(), "已有集成战略对局，未覆盖起点")
        self.act("createGame", theme="rogue_1", mode="NORMAL", modeGrade=self.plan.get("grade", 0))
        require(self.state() == "GAME_INIT_RELIC", "未进入分队选择")
        offers = self.event()["initRelic"]["items"]
        band = pick([row["id"] for row in offers.values()], self.plan.get("bands", []))
        self.act("chooseInitialRelic", select=band)
        self.steps[-1]["band"] = band
        if self.state() == "GAME_INIT_SUPPORT":
            self.choice(self.event()["initSupport"]["scene"])
        require(self.state() == "GAME_INIT_RECRUIT_SET", "未进入招募组合选择")
        group = pick(self.event()["initRecruitSet"]["option"], self.plan.get("recruitSets", []))
        self.act("chooseInitialRecruitSet", select=group)
        self.steps[-1]["group"] = group
        require(self.state() == "GAME_INIT_RECRUIT", "未发放招募券")
        self.recruit()

    def choice(self, scene):
        allowed = [key for key, flag in scene["choices"].items() if flag == 1]
        choice = pick(allowed, self.plan.get("choices", []))
        before = self.current()
        self.act("selectChoice", choice=choice)
        require(self.current() != before, "选择后未推进事件")
        self.steps[-1].update(sceneId=scene["id"], choice=choice, options=allowed)

    def route(self):
        current = self.current()
        cursor = current["player"]["cursor"]
        nodes = current["map"]["zones"][str(cursor["zone"])]["nodes"]
        if cursor["position"] is None:
            x = min(node["pos"]["x"] for node in nodes.values())
            candidates = [key for key, node in nodes.items() if node["pos"]["x"] == x]
        else:
            origin = next(node for node in nodes.values() if node["pos"] == cursor["position"])
            edges = [(pos["x"], pos["y"]) for pos in origin["next"] if not pos.get("key")]
            candidates = [key for key, node in nodes.items() if "fts" not in node
                          and (node["pos"]["x"], node["pos"]["y"]) in edges]
        require(candidates, "地图上没有可直接到达的下一节点")
        ranks = self.plan.get("nodeTypes", [32, 128, 1, 2, 4, 8])
        candidates.sort(key=lambda k: (
            ranks.index(nodes[k]["type"]) if nodes[k]["type"] in ranks else len(ranks), k))
        for key in candidates:
            node = nodes[key]
            pos = node["pos"]
            is_battle = node["type"] & 7
            if is_battle:
                squad = [{"charInstId": ch["instId"], "skillIndex": ch["defaultSkillIndex"]}
                         for ch in current["troop"]["chars"].values()]
                require(squad, "没有可出战的干员")
                reply = self.act("moveAndBattleStart", to=pos, squad={"slots": squad})
                break
            before = self.save()
            try:
                self.act("moveTo", to=pos)
                break
            except GameHTTPError as error:
                if error.status != 400 or "没有这幕的选项归属" not in error.message:
                    raise
                self.user = self.game.sync()
                require(self.save() == before, "节点拒绝后存档已变化，停止改选")
                self.steps.append({"op": "unavailable", "node": key, "reason": error.message,
                                   "sameSave": True})
        else:
            raise ValueError("当前可达节点均缺少场景菜单")
        self.steps[-1].update(node=key, candidates=candidates, nodeType=node["type"])
        require(self.current()["player"]["cursor"]["position"] == pos, "到达位置与目标节点不一致")
        if is_battle:
            require(self.state() == "BATTLE", "未进入待战斗状态")
            hp = self.current()["player"]["property"]
            fields = {"stats": {"leftHp": hp["hp"]["current"] + hp["shield"]}}
            self.act("battleFinish", data=self.report(reply["battleId"], completeState=3, battleData=fields))
            require(self.state() == "BATTLE_REWARD", "模拟战斗后未出现奖励事件")
            self.act("finishBattleReward")
            require(self.state() != "BATTLE_REWARD", "奖励事件未关闭")
        elif self.state() == "SCENE":
            seen = set()
            while self.state() == "SCENE":
                scene = self.event()["scene"]
                if scene["id"] in seen:
                    break
                seen.add(scene["id"])
                self.choice(scene)
        elif self.state() == "BATTLE_SHOP":
            self.act("leaveShop")

    def run(self):
        count = self.plan.get("nodes", 2)
        require(count > 0, "须计划至少一个节点")
        self.opening()
        self.reenter()
        for _ in range(count):
            require(self.state() == "WAIT_MOVE", "当前有未处理事件 " + self.state())
            self.route()
        self.reenter()
        self.act("giveUpGame")
        require(self.state() == "GAME_SETTLE" and self.event()["success"] == 0, "未进入放弃结算")
        record = self.event()["result"]["record"]
        require(record["cntArrivedNode"] == count, "结算时到达节点数不符")
        self.steps[-1].update(nodes=record["cntArrivedNode"], recruits=record["cntRecruitChar"])
        self.act("gameSettle")
        require(not self.current(), "结算后仍留有当前对局")
        self.reenter()
        selected = {step["choice"] for step in self.steps if step["op"] == "selectChoice"}
        for choice in self.plan.get("requiredChoices", []):
            require(choice in selected, "本局未触发指定分支 " + choice)


class Anchor(Exploration):
    def save(self):
        return self.user["sandboxPerm"]["template"]["SANDBOX_V3"]["sandbox_2"]

    def current(self):
        return self.save().get("current")

    def state(self):
        if not self.current():
            return "idle"
        return ("band", "initial", "battle", "report", "expedition", "prepare", "settle")[self.current()["state"]]

    def submit(self, action, body):
        path = "/sandboxPerm/" + ("" if action == "changeTopic" else "sandboxV3/") + action
        return self.game.post(path, {"topicId": "sandbox_2", **body})

    def recruit(self):
        troop = self.current()["troop"]
        required = troop["canRecruit"]
        unavailable = set(troop["defend"]["otherIds"])
        slots = []
        for ch in sorted(self.user["troop"]["chars"].values(), key=lambda c: c["charId"]):
            if ch["charId"] in unavailable or ch.get("tmpl") or not ch["skills"] or not ch["skills"][0]["unlock"]:
                continue
            slots.append({"charInstId": ch["instId"], "skillIndex": 0})
            if len(slots) == required:
                break
        require(len(slots) == required, "可用干员不足")
        self.act("initRecruit", ownChars=slots)
        require(len(self.current()["troop"]["slots"]) >= required, "保存的初始编队人数不足")
        self.steps[-1]["operators"] = required

    def battle(self, power):
        day = self.current()["game"]["day"]
        reply = self.act("battleStart")
        require(self.state() == "battle", "建设未开战")
        items = []
        for group in self.current()["bag"].values():
            pairs = group.items() if isinstance(group, dict) else ((key, 1) for key in group)
            items.extend({"itemId": key, "cnt": count} for key, count in pairs)
        snapshot = {"day": day, "powerValue": power, "prosperity": 0, "aesthetics": 0, "itemSave": items}
        self.act("battleFinish", data=self.report(reply["battleId"]),
                 sandboxV3Data={"giveUp": 0, "saveData": snapshot})
        current = self.current()
        require(current["save"]["day"] == day and current["game"]["power"] == power, "建设存档与模拟战报不一致")
        self.steps[-1].update(day=day, power=power)

    def advance(self):
        require(self.state() == "report", "本日没有待处理的跨天报告")
        current = self.current()
        next_day = current["game"]["day"] + 1
        self.reenter()
        self.act("nextDay")
        game = self.current()["game"]
        require(game["day"] == next_day and game["weather"] == current["dailyReport"]["weather"],
                "跨天后的天数或天气与报告不一致")
        self.steps[-1].update(day=next_day, weather=game["weather"])
        if self.state() == "expedition":
            options = self.current()["event"]["choiceReward"]
            choice = pick([key for key, reward in options.items() if not reward], self.plan.get("choices", []))
            reply = self.act("eventChoice", choiceId=choice, charList=[])
            require(reply["finish"] and not self.current().get("event"), "外勤事件未完成")
            self.steps[-1].update(choice=choice, options=sorted(options))
        require(self.state() == "prepare", "未进入次日备战阶段")
        self.reenter()

    def run(self):
        require(self.plan["stages"] and all(stage["power"] for stage in self.plan["stages"]),
                "每个建设节点至少须有一天的模拟建设值")
        require(not self.current(), "已有生息演算建设行动，未覆盖起点")
        self.act("changeTopic")
        for stage in self.plan["stages"]:
            node = stage["nodeId"]
            require(node in self.save()["map"]["node"], "节点未开放 " + node)
            self.act("createGame", nodeId=node)
            require(self.state() == "band" and self.current()["nodeId"] == node, "未进入指定建设节点")
            self.steps[-1]["node"] = node
            bands = [key for key, entry in self.save()["band"].items() if entry["level"] > 0]
            band = pick(bands, self.plan.get("bands", []))
            self.act("chooseBand", bandId=band)
            require(self.state() == "initial" and self.current()["band"]["id"] == band, "未保存战术倾向")
            self.steps[-1]["band"] = band
            self.recruit()
            for index, power in enumerate(stage["power"]):
                if index:
                    self.advance()
                self.battle(power)
            require(self.state() == "settle", "建设节点未达到结算阶段")
            reply = self.act("settleGame")
            detail = reply["detail"]
            require(detail["gameDay"] == len(stage["power"]) and detail["nodeId"] == node,
                    "建设结算与计划节点或天数不符")
            require(detail["power"] >= detail["powerTarget"], "建设进度未达到本关目标")
            require(not self.current() and self.save()["map"]["node"][node]["state"] == 2,
                    "建设节点未保存为通关")
            self.steps[-1].update(node=node, target=detail["powerTarget"], days=detail["gameDay"])
        self.reenter()


def run(scenario, game_port, uid="1"):
    start = time.monotonic()
    game = GameHTTP(game_port, uid)
    report = {"name": scenario["name"], "source": "local-http", "simulatedBattleReports": True,
              "aiCalls": 0, "tokens": 0, "scope": "离线策略执行，不含开发与交互排障。未运行 PC 客户端。",
              "steps": [], "requests": game.requests, "pass": False}
    try:
        policy = {"roguelike": Castle, "sandbox": Anchor}[scenario["kind"]]
        game.login()
        policy(game, scenario, report["steps"]).run()
        report["pass"] = True
    except Exception as error:
        report["error"] = f"{type(error).__name__} {error}"
    report["ms"] = round((time.monotonic() - start) * 1000)
    return report


def main():
    parser = argparse.ArgumentParser(
        description="在隔离本机测试档运行探索策略。通过 HTTP 提交模拟战报，实际推进存档并重登核对。",
        epilog='''计划示例
{"name":"古堡","kind":"roguelike","nodes":2,"nodeTypes":[32,128,1],"recruitSets":["recruit_group_1"]}
{"name":"重启锚点","kind":"sandbox","stages":[{"nodeId":"sandbox_2_node_01","power":[10]}]}
古堡到达指定节点数后放弃并结算。重启锚点的 power 为各日模拟建设值。
bands、choices 是偏好顺序，古堡还可配置 grade 和 operators。
古堡的 requiredChoices 可指定本局必须选到的分支，随机地图未出现该分支时会报告失败。''',
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("plan", type=Path)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--game-port", type=int, required=True)
    parser.add_argument("--uid", default="1")
    args = parser.parse_args()
    report = run(json.loads(args.plan.read_bytes()), args.game_port, args.uid)
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print("PASS" if report["pass"] else "FAIL", report["name"], report["ms"], "ms", report.get("error", ""))
    return int(not report["pass"])


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
