"""Run a batch of UI actions against a local DoctorateNext client."""

import argparse
import asyncio
import http.client
import json
import sys
import time
import uuid
from pathlib import Path

from client_navigation import Navigation
from client_starts import StartPoints, field


def elapsed(start):
    return round((time.monotonic() - start) * 1000)


def require(condition, message):
    if not condition:
        raise ValueError(message)


class Client:
    def __init__(self, args):
        self.pipe = args.pipe
        self.endpoint = f"http://127.0.0.1:{args.game_port}"
        self.port = args.game_port
        self.calls = 0

    async def frame(self, line):
        # 客户端桥每个连接只处理一行。直接使用 Windows 管道，轮询不启动子进程。
        loop = asyncio.get_running_loop()
        reader = asyncio.StreamReader(limit=4 * 1024 * 1024)
        transport, _ = await loop.create_pipe_connection(
            lambda: asyncio.StreamReaderProtocol(reader), self.pipe)
        try:
            transport.write(line)
            return await reader.readuntil(b"\n")
        finally:
            transport.close()

    def exchange(self, action, payload, deadline):
        line = json.dumps({"id": 1, "op": "automation", "name": action, "args": [payload]})
        timeout = deadline - time.monotonic()
        if timeout <= 0:
            raise TimeoutError("等待客户端桥超时")
        try:
            result = asyncio.run(asyncio.wait_for(self.frame((line + "\n").encode()), timeout))
        except asyncio.TimeoutError:
            raise TimeoutError("客户端桥未按时响应") from None
        reply = json.loads(result)
        require(reply.get("ok"), reply.get("error", "桥请求失败"))
        return reply["data"]

    def call(self, command, params, deadline):
        self.calls += 1
        ticket = {"clientToken": uuid.uuid4().hex}
        try:
            job = self.exchange("submit", {
                **ticket, "command": command, "params": params,
                "timeoutMs": max(1, min(60000, int((deadline - time.monotonic()) * 1000))),
            }, deadline)
            while job["state"] in ("pending", "running"):
                time.sleep(0.035)
                job = self.exchange("status", ticket, deadline)
        except Exception:
            try:
                self.exchange("cancel", ticket, time.monotonic() + 1)
            except Exception:
                pass
            raise
        require(job["state"] == "completed", job.get("error", job["state"]))
        return job["result"]

    def local(self, deadline):
        state = self.call("game_state", {}, deadline)
        service = state.get("localService", {})
        require(service.get("enabled") and service.get("ready") and not service.get("remote")
                and service.get("endpoint") == self.endpoint, "客户端尚未连接指定的本地服务")
        return state


class Admin:
    def __init__(self, args):
        self.port = args.admin_port
        self.uid = str(args.uid)
        self.headers = {"Authorization": "Bearer " + args.token_file.read_text().strip()}
        self.mail_id = None

    def api(self, path, data=None):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            body = json.dumps(data).encode() if data is not None else None
            conn.request("POST" if body else "GET", "/admin/v1/" + path, body,
                         {**self.headers, "Content-Type": "application/json"})
            response = conn.getresponse()
            result = json.load(response)
            require(response.status == 200, f"{path} HTTP {response.status} {result.get('error', '')}")
            return result["data"]
        finally:
            conn.close()

    def inbox(self):
        offset = 0
        while True:
            page = self.api(f"players/{self.uid}/mails/inbox?offset={offset}")
            yield from page["entries"]
            offset += len(page["entries"])
            if offset >= page["total"] or not page["entries"]:
                return

    def snapshot(self, keys, client, deadline):
        sections = {}
        for section in sorted({key.split(".")[0] for key in keys}):
            if section == "client":
                sections[section] = client.call("player_state", {"limit": 0}, deadline)
            elif section == "inbox":
                sections[section] = {str(item["id"]): item for item in self.inbox()}
                if self.mail_id is not None:
                    sections[section]["$mail"] = sections[section][str(self.mail_id)]
            else:
                require(section.isidentifier(), f"无效分区 {section}")
                sections[section] = self.api(f"players/{self.uid}/save/{section}")["value"]
        return select_fields(sections, keys)

    def start(self):
        page = self.api("capture?limit=1")
        require(page["stats"]["capacity"] > 0, "未开启服务端抓包")
        self.cursor = page["nextCursor"]

    def collect(self, rows):
        while True:
            page = self.api(f"capture?source=server&since={self.cursor}&limit=200")
            for entry in reversed(page["items"]):
                if entry["uid"] == self.uid:
                    rows.append({k: entry[k] for k in ("seq", "path", "status", "durationMs")})
            self.cursor = page["nextCursor"]
            if self.cursor == page["stats"]["lastSeq"]:
                return

    def request(self, spec, rows, deadline, *, receipt_only=False):
        path = spec["path"]
        while True:
            self.collect(rows)
            matches = [row for row in rows if row["path"] == path and "checked" not in row]
            if matches:
                break
            require(time.monotonic() < deadline, f"未观察到 {path}")
            time.sleep(0.1)
        require(len(matches) == 1, f"{path} 出现多次，停止操作")
        row = matches[0]
        require(row["status"] == 200, f"{path} HTTP {row['status']}")
        if receipt_only:
            row["checked"] = True
            return
        item = self.api(f"capture/{row['seq']}")["item"]
        require(not item["respTruncated"], f"{path} 响应被截断")
        response = json.loads(item["respBody"])
        require(response.get("result", 0) == 0, f"{path} result={response.get('result')!r}")
        if "body" in spec:
            require(not item["reqTruncated"], f"{path} 请求被截断")
            row["body"] = select_fields(json.loads(item["reqBody"]), spec["body"])
            check_state(row["body"], spec["body"], "请求")
        for key in spec.get("nonempty", []):
            value = field(response, key)
            row.setdefault("counts", {})[key] = len(value)
            require(value, f"{path} {key} 为空")
        if "response" in spec:
            row["response"] = select_fields(response, spec["response"])
            check_state(row["response"], spec["response"], "响应")
        row["checked"] = True


def select_fields(source, keys):
    return {key: field(source, key) for key in sorted(keys)}


def check_state(snapshot, expected, label):
    for key, wanted in expected.items():
        got = snapshot[key]
        require(type(got) is type(wanted) and got == wanted,
                f"{label} {key} 期望 {wanted!r}，实际 {got!r}")


def run_step(client, admin, op, params, deadline, report):
    if op == "request":
        report["steps"][-1]["path"] = params["path"]
        admin.request(params, report["requests"], deadline)
    elif op in ("ui_wait", "ui_check"):
        params = params.copy()
        stable = params.pop("stable_ms", 0) / 1000 if op == "ui_wait" else 0
        since = None
        report["steps"][-1]["checks"] = params["items"]
        while True:
            check = client.call("ui_check", params, deadline)
            if check["pass"]:
                since = since or time.monotonic()
                if time.monotonic() - since >= stable:
                    return
            else:
                since = None
            if op == "ui_check" or time.monotonic() + 0.15 >= deadline:
                report["steps"][-1]["failed"] = [item for item in check["items"] if not item["pass"]]
                raise ValueError("UI 条件未满足" if op == "ui_check" else "等待 UI 条件超时")
            remaining = stable - (time.monotonic() - since) if since else 0.1
            time.sleep(max(0, min(0.4, remaining)))
    elif op in ("ui_click", "ui_scroll", "ui_set_text"):
        client.local(deadline)
        result = client.call(op, params, deadline)
        report["steps"][-1]["path"] = result["path"]
    else:
        raise ValueError(f"未知操作 {op}")


def execute_steps(client, admin, navigation, steps, timeout, entry):
    def perform(op, params):
        mark = time.monotonic()
        record = {"op": op}
        entry["steps"].append(record)
        try:
            run_step(client, admin, op, params, mark + timeout, entry)
        finally:
            record["ms"] = elapsed(mark)

    for step in steps:
        (op, params), = step.items()
        if op != "goto":
            perform(op, params)
            continue
        mark = time.monotonic()
        nav = {"target": params}
        entry.setdefault("navigation", []).append(nav)
        try:
            nav["route"] = navigation.goto(
                params, lambda query: client.call("ui_check", query, mark + timeout), perform)
        finally:
            nav["ms"] = elapsed(mark)


def prepare(client, admin, navigation, config, args, report):
    start = time.monotonic()
    entry = report["setup"] = {"steps": [], "requests": []}
    try:
        state = client.local(start + args.timeout)
        synced = state["localService"]["synced"]
        entry["reusedSession"] = synced
        if synced and config.get("home"):
            execute_steps(client, admin, navigation, [{"goto": config["home"]}], args.timeout, entry)
        starts = StartPoints(admin, args.start_dir)
        if args.save_start:
            entry["start"] = starts.save(args.save_start, args.fields or config.get("fields"))
        elif args.restore_start:
            entry["start"] = {}
            starts.restore(args.restore_start, entry["start"])
        if "mail" in config:
            admin.mail_id = starts.mail(config["mail"])
            entry["mailId"] = admin.mail_id
        if synced and args.restore_start:
            admin.start()
            deadline = time.monotonic() + args.timeout
            result = client.call("sync_player_save", {"uid": admin.uid, "port": client.port}, deadline)
            require(result["requested"], "客户端未接受存档同步请求")
            admin.request({"path": "/account/syncStatus"}, entry["requests"], deadline, receipt_only=True)
            expected = config.get("client", {})
            while True:
                player = client.call("player_state", {"limit": 0}, deadline)
                if player["available"]:
                    entry["client"] = select_fields(player, expected)
                    if entry["client"] == expected:
                        break
                require(time.monotonic() < deadline, "客户端未应用起点数据")
                time.sleep(0.1)
        entry["pass"] = True
    except Exception as error:
        entry.update({"pass": False, "error": str(error)})
    finally:
        entry.update(ms=elapsed(start), bridgeCalls=client.calls)


def run_case(client, admin, navigation, case, timeout):
    start, calls = time.monotonic(), client.calls
    entry = {"name": case["name"], "pass": False, "steps": [], "requests": []}
    before, after, delta = (case.get(k, {}) for k in ("before", "after", "delta"))
    try:
        client.local(start + timeout)
        entry["before"] = admin.snapshot(before.keys() | delta.keys(), client, start + timeout)
        check_state(entry["before"], before, "初始状态")
        admin.start()
        execute_steps(client, admin, navigation, case["steps"], timeout, entry)
        entry["after"] = admin.snapshot(after.keys() | delta.keys(), client, time.monotonic() + timeout)
        entry["delta"] = {k: entry["after"][k] - entry["before"][k] for k in delta}
        check_state(entry["after"], after, "结束状态")
        check_state(entry["delta"], delta, "状态增量")
        admin.collect(entry["requests"])
        paths = {r["path"] for r in entry["requests"] if r.get("checked")}
        for row in entry["requests"]:
            if row["path"] in paths and not row.get("checked"):
                raise ValueError(f"检测到额外请求 {row['path']}")
        entry["pass"] = True
    except Exception as error:
        entry["error"] = str(error)
        if entry["steps"] or entry.get("navigation"):
            try:
                admin.collect(entry["requests"])
            except Exception as capture_error:
                entry["captureError"] = str(capture_error)
            try:
                entry["observed"] = admin.snapshot(before.keys() | after.keys() | delta.keys(),
                                                   client, time.monotonic() + timeout)
            except Exception as evidence_error:
                entry["observationError"] = str(evidence_error)
            try:
                entry["scene"] = client.local(time.monotonic() + 3).get("scene")
            except Exception as scene_error:
                entry["sceneError"] = str(scene_error)
    entry.update(ms=elapsed(start), bridgeCalls=client.calls - calls)
    return entry


def load_plan(path):
    plan = json.loads(path.read_bytes())
    if isinstance(plan, list):
        plan = {"cases": plan}
    config = plan.get("navigation", {})
    if isinstance(config, str):
        config = json.loads((path.parent / config).read_bytes())
    navigation = Navigation(config)
    cases = plan["cases"]
    setup = plan.get("setup", {})
    require(isinstance(cases, list) and cases, "计划必须包含非空场景数组")
    if "home" in setup:
        require(setup["home"] in navigation.scenes, "起点的返回场景未定义")
    for routes in navigation.routes.values():
        for _, steps in routes:
            for step in steps:
                require(next(iter(step)) in ("ui_click", "ui_set_text", "ui_scroll", "ui_wait", "ui_check"),
                        f"无效导航步骤 {step}")
    for case in cases:
        require(case["name"] and case["steps"], "场景需要名称和操作")
        for step in case["steps"]:
            (op, params), = step.items()
            if op == "goto":
                require(params in navigation.scenes, f"未知导航目标 {params}")
            elif op in ("ui_click", "ui_set_text", "ui_scroll", "ui_wait", "ui_check"):
                step[op] = navigation.expand(params)
            elif op != "request":
                raise ValueError(f"无效步骤 {op}")
    return navigation, setup, cases


def main():
    parser = argparse.ArgumentParser(
        description="按 JSON 计划串行验收本地客户端。失败立即停止，超时不重发写操作。",
        epilog="""计划为非空场景数组。before/after 是分区字段、client 或 inbox.邮件ID 的点路径期望值，
delta 是数值增量。UI 步骤使用客户端桥的参数，ui_wait 轮询 ui_check。
示例 [{"name":"领取","before":{"status.gold":100},"steps":[
{"ui_wait":{"items":[{"selector":{"path":"页面/领取"},"active":true}]}},
{"ui_click":{"path":"页面/领取"}},
{"request":{"path":"/mail/receiveAllMail","nonempty":["items"]}}],
"delta":{"status.gold":123}}]
request 可用 body、response 指定请求和响应的字段期望值。
也接受 {"navigation":"ui.json","setup":{"home":"主页","client":{"checkIn.canCheckIn":true}},"cases":[...]}。
navigation 可内嵌或相对计划文件加载。path/root 可写 $别名/子控件。场景按前景到背景排列。
{"paths":{"按钮":"页面/邮件"},"scenes":{"主页":{"items":[{"selector":{"path":"$按钮"},"active":true}]},
"邮箱":{"items":[{"selector":{"path":"邮箱/返回"},"active":true}]}},
"routes":[{"from":"主页","to":"邮箱","steps":[{"ui_click":{"path":"$按钮"}}]}]}
用 {"goto":"邮箱"} 自动识别场景、选择最短路线并等待目标条件。
场景或 ui_wait 的 stable_ms 指定条件持续满足的毫秒数，可等待弹窗入场完成。
用 --save-start NAME --fields status.gold inventory.3303 保存起点，或在 setup.fields 中列出字段。
仅对独立本地测试档使用起点。恢复只改选定字段，逐分区校验并提交，失败时查看 setup.start.applied。
已登录时先回 setup.home，恢复后等待客户端同步和 setup.client 字段。未登录时由计划进入游戏。
邮件回执不随玩家恢复。可给 setup.mail 提供管理面邮件草稿，用 inbox.$mail.received 核对本轮邮件。""",
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("plan", type=Path, nargs="?", help="本地 JSON 计划路径")
    parser.add_argument("--report", type=Path, help="执行计划时必填，记录准备和执行耗时及失败位置")
    parser.add_argument("--start-dir", type=Path, default=Path("tmp/client-starts"), help="起点目录，默认 tmp/client-starts")
    parser.add_argument("--fields", nargs="+", help="保存起点时选取的玩家分区字段")
    starts = parser.add_mutually_exclusive_group()
    starts.add_argument("--list-starts", action="store_true", help="列出起点、字段及当前账号和版本兼容性")
    starts.add_argument("--save-start", metavar="NAME", help="以唯一名称保存执行前的测试起点")
    starts.add_argument("--restore-start", metavar="NAME", help="按名称恢复测试起点；同步在线客户端")
    parser.add_argument("--token-file", type=Path, required=True, help="本机管理面的 token_file")
    parser.add_argument("--admin-port", type=int, required=True, help="本机管理端口")
    parser.add_argument("--game-port", type=int, required=True, help="本机游戏服务端口")
    parser.add_argument("--uid", type=int, default=1)
    parser.add_argument("--pipe", default=r"\\.\pipe\dtnext-il2cpp-bridge", help="Windows 客户端桥本地命名管道")
    parser.add_argument("--timeout", type=float, default=45, help="每步等待秒数，默认 45")
    args = parser.parse_args()
    require(not args.fields or args.save_start, "--fields 只用于保存测试起点")
    require(args.pipe.startswith("\\\\.\\pipe\\"), "仅支持本地命名管道")
    if args.list_starts:
        require(not args.plan, "列出起点时不执行计划")
        print(json.dumps(StartPoints(Admin(args), args.start_dir).list(), ensure_ascii=False, indent=2))
        return 0
    if args.plan:
        require(args.report, "执行计划需要 --report")
        navigation, setup, cases = load_plan(args.plan)
    else:
        require(args.save_start or args.restore_start, "请提供计划或起点操作")
        navigation, setup, cases = Navigation({}), {}, []
    client, admin = Client(args), Admin(args)
    start = time.monotonic()
    report = {"startedAtMs": time.time_ns() // 1000000, "cases": [], "planned": len(cases)}
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)

    def record():
        report.update(ms=elapsed(start), bridgeCalls=client.calls,
                      caseMs=sum(c["ms"] for c in report["cases"]),
                      passed=sum(c["pass"] for c in report["cases"]))
        body = json.dumps(report, ensure_ascii=False, indent=2)
        if args.report:
            args.report.write_text(body, encoding="utf-8")
        else:
            print(body)

    if setup or args.save_start or args.restore_start:
        prepare(client, admin, navigation, setup, args, report)
        record()
        if not report["setup"]["pass"]:
            print("FAIL 起点准备", report["setup"]["error"])
            return 1
    for case in cases:
        result = run_case(client, admin, navigation, case, args.timeout)
        report["cases"].append(result)
        record()
        print("PASS" if result["pass"] else "FAIL", result["name"], result["ms"], "ms",
              result.get("error", ""))
        if not result["pass"]:
            return 1
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    sys.exit(main())
