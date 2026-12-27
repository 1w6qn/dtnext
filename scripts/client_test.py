"""Run a batch of UI actions against a local DoctorateNext client."""

import argparse
import http.client
import json
import subprocess
import sys
import time
import uuid
from pathlib import Path


def elapsed(start):
    return round((time.monotonic() - start) * 1000)


def require(condition, message):
    if not condition:
        raise ValueError(message)


class Client:
    def __init__(self, args):
        self.bridge = [str(args.bridge), "--pipe", args.pipe, "raw"]
        self.endpoint = f"http://127.0.0.1:{args.game_port}"
        self.calls = 0

    def exchange(self, action, payload, deadline):
        line = json.dumps({"op": "automation", "name": action, "args": [payload]})
        timeout = deadline - time.monotonic()
        if timeout <= 0:
            raise TimeoutError("等待客户端桥超时")
        try:
            result = subprocess.run([*self.bridge, line], capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            raise TimeoutError("客户端桥未按时响应") from None
        if not result.stdout:
            raise RuntimeError(result.stderr.decode("utf-8", "replace").strip())
        reply = json.loads(result.stdout)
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


def field(value, path):
    for key in path.split("."):
        value = value[int(key)] if isinstance(value, list) else value[key]
    return value


class Admin:
    def __init__(self, args):
        self.port = args.admin_port
        self.uid = str(args.uid)
        self.headers = {"Authorization": "Bearer " + args.token_file.read_text().strip()}

    def get(self, path):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            conn.request("GET", "/admin/v1/" + path, headers=self.headers)
            response = conn.getresponse()
            require(response.status == 200, f"{path} HTTP {response.status}")
            return json.load(response)["data"]
        finally:
            conn.close()

    def snapshot(self, keys, client, deadline):
        sections = {}
        for section in sorted({key.split(".")[0] for key in keys}):
            if section == "client":
                sections[section] = client.call("player_state", {"limit": 0}, deadline)
            elif section == "inbox":
                box = self.get(f"players/{self.uid}/mails/inbox")
                sections[section] = {str(item["id"]): item for item in box["entries"]}
            else:
                require(section.isidentifier(), f"无效分区 {section}")
                sections[section] = self.get(f"players/{self.uid}/save/{section}")["value"]
        return select_fields(sections, keys)

    def start(self):
        page = self.get("capture?limit=1")
        require(page["stats"]["capacity"] > 0, "未开启服务端抓包")
        self.cursor = page["nextCursor"]

    def collect(self, rows):
        while True:
            page = self.get(f"capture?source=server&since={self.cursor}&limit=200")
            for entry in reversed(page["items"]):
                if entry["uid"] == self.uid:
                    rows.append({k: entry[k] for k in ("seq", "path", "status", "durationMs")})
            self.cursor = page["nextCursor"]
            if self.cursor == page["stats"]["lastSeq"]:
                return

    def request(self, spec, rows, deadline):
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
        item = self.get(f"capture/{row['seq']}")["item"]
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
        report["steps"][-1]["checks"] = params["items"]
        while True:
            check = client.call("ui_check", params, deadline)
            if check["pass"]:
                return
            if op == "ui_check" or time.monotonic() + 0.15 >= deadline:
                report["steps"][-1]["failed"] = [item for item in check["items"] if not item["pass"]]
                raise ValueError("UI 条件未满足" if op == "ui_check" else "等待 UI 条件超时")
            time.sleep(0.1)
    elif op in ("ui_click", "ui_scroll", "ui_set_text"):
        client.local(deadline)
        result = client.call(op, params, deadline)
        report["steps"][-1]["path"] = result["path"]
    else:
        raise ValueError(f"未知操作 {op}")


def run_case(client, admin, case, timeout):
    start, calls = time.monotonic(), client.calls
    entry = {"name": case["name"], "pass": False, "steps": [], "requests": []}
    before, after, delta = (case.get(k, {}) for k in ("before", "after", "delta"))
    try:
        client.local(start + timeout)
        entry["before"] = admin.snapshot(before.keys() | delta.keys(), client, start + timeout)
        check_state(entry["before"], before, "初始状态")
        admin.start()
        for step in case["steps"]:
            (op, params), = step.items()
            mark = time.monotonic()
            record = {"op": op}
            entry["steps"].append(record)
            try:
                run_step(client, admin, op, params, mark + timeout, entry)
            finally:
                record["ms"] = elapsed(mark)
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
        if entry["steps"]:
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
request 可用 body、response 指定请求和响应的字段期望值。""",
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("plan", type=Path, help="本地 JSON 计划路径")
    parser.add_argument("--report", type=Path, required=True, help="JSON 结果文件，含耗时和失败位置")
    parser.add_argument("--token-file", type=Path, required=True, help="本机管理面的 token_file")
    parser.add_argument("--admin-port", type=int, required=True, help="本机管理端口")
    parser.add_argument("--game-port", type=int, required=True, help="本机游戏服务端口")
    parser.add_argument("--uid", type=int, default=1)
    parser.add_argument("--bridge", type=Path, default=Path("target/debug/il2cpp-bridge.exe"))
    parser.add_argument("--pipe", default=r"\\.\pipe\dtnext-il2cpp-bridge")
    parser.add_argument("--timeout", type=float, default=45, help="每步等待秒数，默认 45")
    args = parser.parse_args()
    require(args.pipe.startswith("\\\\.\\pipe\\"), "仅支持本地命名管道")
    plan = json.loads(args.plan.read_bytes())
    require(isinstance(plan, list) and plan, "计划必须为非空数组")
    for case in plan:
        require(case["name"] and case["steps"], "场景需要名称和操作")
        for step in case["steps"]:
            require(len(step) == 1 and next(iter(step)) in
                    {"ui_click", "ui_set_text", "ui_scroll", "ui_wait", "ui_check", "request"},
                    f"无效步骤 {step}")
    client, admin = Client(args), Admin(args)
    start = time.monotonic()
    report = {"startedAtMs": time.time_ns() // 1000000, "cases": [], "planned": len(plan)}
    args.report.parent.mkdir(parents=True, exist_ok=True)
    for case in plan:
        result = run_case(client, admin, case, args.timeout)
        report["cases"].append(result)
        report.update(ms=elapsed(start), bridgeCalls=client.calls,
                      passed=sum(c["pass"] for c in report["cases"]))
        args.report.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
        print("PASS" if result["pass"] else "FAIL", result["name"], result["ms"], "ms",
              result.get("error", ""))
        if not result["pass"]:
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
