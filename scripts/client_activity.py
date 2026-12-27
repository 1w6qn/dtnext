"""Exercise a historical activity on a disposable, loopback-only game server."""

import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import secrets
import socket
import subprocess
import sys
from tempfile import TemporaryDirectory
import time

from client_battle_checks import battle_report, require
from client_game_http import GameHTTP


ROOT = Path(__file__).resolve().parents[1]
SHOP = "/templateShop/getGoodList"


def seed(start):
    return {
        "status": {"level": 120, "exp": 0, "gold": 0, "ap": 135, "maxAp": 135,
                   "lastApAddTime": start, "lastOnlineTs": start, "registerTs": start - 86400},
        "pushFlags": {"status": start},
        "troop": {"chars": {"1": {"instId": 1, "charId": "char_002_amiya",
                                  "level": 80, "evolvePhase": 2, "favorPoint": 0}}},
        "dungeon": {"stages": {"main_01-10": {"stageId": "main_01-10", "state": 3, "completeTimes": 1}}},
        "inventory": {}, "activity": {}, "tshop": {},
    }


def configure(folder, port, start):
    secret = secrets.token_hex(16)
    config = f'''listen = "127.0.0.1:{port}"
auth_mode = "dev"
dev_secret = "{secret}"
shards = 1
log_dir = "{(folder / 'lab').as_posix()}"
config_path = "{(folder / 'config.redb').as_posix()}"
social_path = "{(folder / 'social.redb').as_posix()}"
arkhub_listen = "127.0.0.1:0"
autochess_listen = "127.0.0.1:0"
enemy_duel_listen = "127.0.0.1:0"
multiplay_listen = "127.0.0.1:0"
multiplay_v3_listen = "127.0.0.1:0"
[resource_update]
root = "{(ROOT / 'data/resources').as_posix()}"
on_start = false
[asset_distribution]
platform = "windows"
region = "cn"
mode = "current"
[manage]
listen = "127.0.0.1:0"
readonly = true
'''
    (folder / "server.toml").write_text(config, encoding="utf-8")
    (folder / "seed.json").write_text(json.dumps(seed(start)), encoding="utf-8")
    return secret


@contextmanager
def server(args, release, folder, now):
    command = [args.server, "--config", folder / "server.toml", "--launcher-stdin",
               "--resource-release", release, "--frozen-time", str(now), "--seed-save", folder / "seed.json"]
    with (folder / "server.log").open("wb") as log:
        process = subprocess.Popen(command, cwd=ROOT, stdin=subprocess.PIPE, stdout=log, stderr=log)
        try:
            deadline = time.monotonic() + 60
            while process.poll() is None and time.monotonic() < deadline:
                try:
                    with socket.create_connection(("127.0.0.1", args.game_port), timeout=0.3):
                        break
                except OSError:
                    time.sleep(0.15)
            else:
                last = (folder / "server.log").read_text(encoding="utf-8", errors="replace").splitlines()
                raise RuntimeError("隔离服未就绪 " + (last[-1][-300:] if last else "没有日志"))
            yield
        finally:
            process.stdin.close()
            try:
                process.wait(15)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
                raise RuntimeError("隔离服未能正常停服") from None
        require(process.returncode == 0, "隔离服退出异常")


def deep_sea_entry(game, activity):
    for i, (op, params) in enumerate([
        ("node", {"nodeId": "node_landmark1_1"}),
        ("story", {"nodeId": "node_s_st01", "storyKey": "level_act17side_st01"}),
        ("event", {"nodeId": "node_event1_1", "eventId": "event1_1"}),
        ("event", {"nodeId": "node_event1_2", "eventId": "event1_2"}),
        ("node", {"nodeId": "node_battle_1"}),
    ], start=1):
        location = {"groupId": activity, "placeId": f"p1_{i}"}
        game.post("/deepSea/place", location)
        game.post("/deepSea/" + op, {**location, **params})


class Activity:
    def __init__(self, entry, spec):
        self.id = entry["id"]
        self.kind = entry["kind"]
        self.spec = spec
        self.stage = spec["stageId"]
        self.shop = {"shopId": spec["shopId"]}
        self.endpoint = "/act25side" if self.kind == "TYPE_ACT25SIDE" else "/quest"
        self.sea = self.kind == "TYPE_ACT17SIDE"
        self.balance = 0

    def start(self, game, now, *, open_stage):
        data = {"stageId": self.stage, "startTs": now, "squad": {"slots": [{"charInstId": 1, "skillIndex": 0}]}}
        result = game.post(self.endpoint + "/battleStart", data, expected_result=0 if open_stage else 1)
        require(bool(result["battleId"]) == open_stage, "关卡开放状态与开战凭证不符")
        return result["battleId"]

    def coin(self, user):
        wallet = user["tshop"].get(self.shop["shopId"], {}).get("coin", 0)
        field = "actCoin" if self.kind == "TYPE_ACT25SIDE" else "coin"
        require(wallet == user["activity"][self.kind][self.id][field], "活动代币与商店余额不同步")
        return wallet

    def mission(self, user):
        return user["mission"]["missions"]["ACTIVITY"][self.spec["missionId"]]

    def play(self, game, now, row):
        if self.sea:
            deep_sea_entry(game, self.id)
        else:
            game.post("/quest/finishStoryStage", {"stageId": self.spec["storyId"]})
        shop = game.post(SHOP, self.shop)["data"]
        self.currency = shop["price"]["id"]
        require(self.currency == self.spec["currency"], "商店使用了错误期次的代币")
        before = game.sync()
        require(self.coin(before) == 0 and self.mission(before)["progress"][0]["value"] == 0, "开战前已有任务进度或代币")
        battle = self.start(game, now, open_stage=True)
        fields = {"stageId": self.stage, "battleId": battle, "completeState": 3}
        result = game.post(self.endpoint + "/battleFinish", {
            "data": battle_report(before["pushFlags"]["status"], fields),
        })
        after = game.sync()
        progress = after["dungeon"]["stages"][self.stage]
        mission = self.mission(after)
        self.balance = self.coin(after)
        rewards = [item for key, items in result.items()
                   if key.lower().endswith("rewards") and isinstance(items, list) for item in items]
        tokens = sum(item["count"] for item in rewards if item["id"] == self.currency)
        row.update(stage=self.stage, rank=progress["state"], clears=progress["completeTimes"],
                   ap=[before["status"]["ap"], after["status"]["ap"]], rewards=rewards,
                   mission=mission, currency=self.currency, coins=self.balance)
        require(row["rank"] == 3 and row["clears"] == 1, "结算后关卡评级或通关数错误")
        require(row["ap"][0] - row["ap"][1] == self.spec["apCost"], "理智消耗不符")
        require(self.balance == tokens == self.spec["stageTokens"], "活动掉落、代币余额与预期不符")
        require(mission["progress"][0]["value"] == mission["progress"][0]["target"] > 0, "活动任务未完成")
        if self.sea:
            require(after["deepSea"]["nodes"]["node_battle_1"] == 2, "愚人号战斗节点未完成")
            game.post("/deepSea/place", {"groupId": self.id, "placeId": "p1_6"})
            require(game.sync()["deepSea"]["nodes"]["node_treasure1_1"] == 1, "愚人号宝箱没有解锁")

    def rewards(self, game, now, user, row):
        require(self.coin(user) == self.balance, "领奖期未保留作战所得代币")
        self.start(game, now, open_stage=False)
        require(game.sync()["status"]["ap"] == user["status"]["ap"], "作战关闭后开战仍消耗理智")
        if self.sea:
            path = "/deepSea/treasure"
            data = {"groupId": self.id, "placeId": "p1_6", "nodeId": "node_treasure1_1", "treasureId": "treasure1_1"}
        else:
            path = "/activity/confirmActivityMission"
            data = {"activityId": self.id, "missionId": self.spec["missionId"]}
        game.post(path, data)
        claimed = game.sync()
        self.balance = self.coin(claimed)
        row.update(startRejected=True, claim=path, coins=self.balance)
        row["claimedTokens"] = self.balance - self.coin(user)
        require(row["claimedTokens"] == self.spec["claimTokens"], "任务或宝箱代币发放数量不符")
        shop = game.post(SHOP, self.shop)["data"]
        good = next(g for group in shop["shopGroup"].values() for g in group["shopGood"].values()
                    if g["goodType"] == "NORMAL" and g["item"]["type"] == "GOLD"
                    and g["availCount"] == -1 and 0 < g["price"] <= self.balance)
        game.post("/templateShop/buyGood", {**self.shop, "goodId": good["goodId"], "count": 1})
        after = game.sync()
        row.update(goodId=good["goodId"], price=good["price"], after=self.coin(after),
                   gold=after["status"]["gold"] - claimed["status"]["gold"])
        require(row["after"] == self.balance - good["price"] and row["gold"] == good["item"]["count"],
                "商店扣款或商品到账不符")
        self.balance = row["after"]

    def phase(self, game, now, row):
        sync = game.post("/account/syncData")
        require(sync["ts"] == now, "隔离服业务时间与计划不符")
        user = sync["user"]
        if row["phase"] == "play":
            self.play(game, now, row)
        elif row["phase"] == "rewards":
            self.rewards(game, now, user, row)
        else:
            denied = game.post(SHOP, self.shop, expected_status=400, expected_result=None)
            require(denied.get("code") == "BAD_REQUEST" and "营业时间" in denied["msg"], "未得到商店未开放的业务错误")
            row.update(shopRejected=True, reason=denied["msg"])
            if row["phase"] == "closed":
                stage = user["dungeon"]["stages"][self.stage]
                require(stage["state"] == 3 and stage["completeTimes"] == 1, "关闭后丢失战斗进度")
                row["clears"] = stage["completeTimes"]


def run(args, plan):
    start = time.monotonic()
    release = plan["release"]
    package = ROOT / "data/resources/releases" / release
    calendar = json.loads(subprocess.check_output(
        [args.server, "--package", package, "--history-list", "--history-list-json"], cwd=ROOT))
    entries = {row["id"]: row for row in calendar["activities"]}
    report = {"name": plan["name"], "source": "local-http", "simulatedBattleReports": True,
              "release": release, "contentHash": calendar["contentHash"], "aiCalls": 0, "tokens": 0,
              "scope": "隔离时钟服使用模拟战报，未运行 PC 客户端。计量仅含方案执行。", "cases": []}
    require(plan["activities"], "请在 activities 中指定活动")
    (ROOT / "tmp").mkdir(exist_ok=True)
    for spec in plan["activities"]:
        case = {"id": spec["id"], "pass": False, "steps": []}
        report["cases"].append(case)
        try:
            entry = entries[spec["id"]]
            case["name"] = entry["name"]
            activity = Activity(entry, spec)
            phases = [("before", entry["start"] - 1), ("play", entry["start"] + 86400),
                      ("rewards", entry["end"] + 1), ("closed", entry["rewardEnd"] + 1)]
            with TemporaryDirectory(prefix="client-activity-", dir=ROOT / "tmp") as tmp:
                folder = Path(tmp)
                secret = configure(folder, args.game_port, phases[0][1])
                for phase, now in phases:
                    mark = time.monotonic()
                    game = GameHTTP(args.game_port)
                    step = {"phase": phase, "now": now, "requests": game.requests}
                    case["steps"].append(step)
                    try:
                        with server(args, release, folder, now):
                            game.login()
                            require(game.headers["secret"] == secret, "当前端口不属于本次隔离服")
                            activity.phase(game, now, step)
                    finally:
                        step["ms"] = round((time.monotonic() - mark) * 1000)
            case["pass"] = True
        except Exception as error:
            case["error"] = f"{type(error).__name__} {error}"
        print("PASS" if case["pass"] else "FAIL", case["id"], case.get("error", ""), flush=True)
    report.update(ms=round((time.monotonic() - start) * 1000))
    report["pass"] = all(case["pass"] for case in report["cases"])
    return report


def main():
    parser = argparse.ArgumentParser(
        description="使用独立本机测试服按历史日程核对关卡、活动任务和商店。仅发送模拟战报。",
        epilog="计划包含 name、release、activities。每项指定 id、stageId、storyId、missionId、shopId、currency、apCost、stageTokens、claimTokens。愚人号首关使用深海节点入口。")
    parser.add_argument("plan", type=Path)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--server", type=Path, required=True, help="已构建的 DoctorateNext 服务端路径")
    parser.add_argument("--game-port", type=int, default=18466)
    args = parser.parse_args()
    args.server = args.server.resolve(strict=True)
    report = run(args, json.loads(args.plan.read_bytes()))
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    return int(not report["pass"])


if __name__ == "__main__":
    sys.exit(main())
