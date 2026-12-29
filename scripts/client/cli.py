"""Run a batch of UI actions against a local DoctorateNext client."""

import argparse
import asyncio
import http.client
import json
import sys
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from batch import Coverage, distribute, history_context, history_for, instances, setup_for
from common import elapsed, read_json, require
from diagnosis import diagnose
from navigation import Navigation, resolve_click
from regression import save_regression, validate_regression
from selection import select
from starts import StartPoints, field


UI_STEPS = ("ui_click", "ui_set_text", "ui_scroll", "ui_wait", "ui_check")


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
        starting = self.calls == 0
        while True:
            try:
                state = self.call("game_state", {}, deadline)
                break
            except (FileNotFoundError, ValueError) as error:
                # 冷启动时管道先于 LuaEnv 就绪。只重试首次只读探测，断线后不跨会话续跑。
                if not starting or not (getattr(error, "winerror", None) == 2
                                        or str(error).startswith("xLua 没有加载")):
                    raise
                if time.monotonic() + 0.25 >= deadline:
                    raise
                time.sleep(0.25)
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
        self.battle_archive = getattr(args, "battle_archive", None)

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
            row["body"] = select_fields(json.loads(item["reqBody"]), spec["body"], "请求")
            check_state(row["body"], spec["body"], "请求")
        for key in spec.get("nonempty", []):
            value = field(response, key)
            row.setdefault("counts", {})[key] = len(value)
            require(value, f"{path} {key} 为空")
        if "response" in spec:
            row["response"] = select_fields(response, spec["response"], "响应")
            check_state(row["response"], spec["response"], "响应")
        row["checked"] = True


def select_fields(source, keys, label=None):
    try:
        return {key: field(source, key) for key in sorted(keys)}
    except ValueError as error:
        if label:
            raise ValueError(f"{label} {error}") from error
        raise


def check_state(snapshot, expected, label):
    for key, wanted in expected.items():
        got = snapshot[key]
        require(type(got) is type(wanted) and got == wanted,
                f"{label} {key} 期望 {wanted!r}，实际 {got!r}")


def run_step(client, admin, op, params, deadline, report):
    if op == "battle":
        from battle.runner import run_battle
        run_battle(client, admin, params, deadline, report)
    elif op == "request":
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
        record = report["steps"][-1]
        record.update(path=params.get("selector", params).get("path"), attempted=False)
        repair = None
        if op == "ui_click" and ("fallback_paths" in params or "ready_ms" in params):
            mark = time.monotonic()
            params = resolve_click(params, lambda query: client.call("ui_find", query, deadline),
                                   deadline, record)
            path = params.get("selector", params)["path"]
            if path != record["path"]:
                repair = {"code": "alternate_path", "step": len(report["steps"]),
                          "from": record["path"], "to": path, "ms": elapsed(mark)}
                record["originalPath"] = record["path"]
                record["path"] = path
        client.local(deadline)
        record["attempted"] = True
        result = client.call(op, params, deadline)
        if result.get("selectedPath") and result["selectedPath"] != result["path"]:
            record["selectedPath"] = result["selectedPath"]
        record["path"] = result["path"]
        if repair:
            report.setdefault("repairs", []).append(repair)
    else:
        raise ValueError(f"未知操作 {op}")


def execute_steps(client, admin, navigation, steps, timeout, entry):
    def perform(op, params):
        mark = time.monotonic()
        record = {"op": op}
        entry["steps"].append(record)
        try:
            run_step(client, admin, op, params, mark + timeout, entry)
        except Exception as error:
            record["error"] = str(error)
            raise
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
            navigation.goto(params, lambda query: client.call("ui_check", query, mark + timeout),
                            perform, nav, entry, mark + timeout)
        except Exception as error:
            nav["error"] = str(error)
            raise
        finally:
            nav["ms"] = elapsed(mark)


def failure(client, navigation, entry, config, phase, error, routes):
    entry.update({"pass": False, "phase": phase, "error": str(error)})
    if phase != "local":
        deadline = time.monotonic() + 3
        try:
            entry["scene"] = client.local(deadline).get("scene")
            if navigation.scenes:
                entry["uiScene"] = navigation.current(lambda q: client.call("ui_check", q, deadline))
        except Exception as observation_error:
            entry["uiSceneError" if "scene" in entry else "sceneError"] = str(observation_error)
    entry["diagnosis"] = diagnose(entry, config, phase=phase, routes=routes)


def prepare(client, admin, navigation, config, args, report, routes):
    start = time.monotonic()
    entry = report["setup"] = {"steps": [], "requests": []}
    phase = "local"
    try:
        state = client.local(start + args.timeout)
        synced = state["localService"]["synced"]
        entry["reusedSession"] = synced
        if synced and config.get("home"):
            phase = "home"
            execute_steps(client, admin, navigation, [{"goto": config["home"]}], args.timeout, entry)
        starts = StartPoints(admin, args.start_dir)
        if args.save_start:
            phase = "save"
            entry["start"] = starts.save(args.save_start, args.fields or config.get("fields"))
        elif args.restore_start:
            phase = "restore"
            entry["start"] = {}
            starts.restore(args.restore_start, entry["start"])
        if "mail" in config:
            phase = "mail"
            admin.mail_id = starts.mail(config["mail"])
            entry["mailId"] = admin.mail_id
        if synced and args.restore_start:
            phase = "sync"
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
        failure(client, navigation, entry, config, phase, error, routes)
    finally:
        entry.update(ms=elapsed(start), bridgeCalls=client.calls)


def run_case(client, admin, navigation, case, timeout, routes):
    start, calls = time.monotonic(), client.calls
    entry = {"name": case["name"], "pass": False, "steps": [], "requests": []}
    before, after, delta = (case.get(k, {}) for k in ("before", "after", "delta"))
    phase = "local"
    try:
        client.local(start + timeout)
        phase = "before"
        entry["before"] = admin.snapshot(before.keys() | delta.keys(), client, start + timeout)
        check_state(entry["before"], before, "初始状态")
        phase = "capture"
        admin.start()
        phase = "steps"
        execute_steps(client, admin, navigation, case["steps"], timeout, entry)
        phase = "after"
        entry["after"] = admin.snapshot(after.keys() | delta.keys(), client, time.monotonic() + timeout)
        check_state(entry["after"], after, "结束状态")
        phase = "delta"
        entry["delta"] = {k: entry["after"][k] - entry["before"][k] for k in delta}
        check_state(entry["delta"], delta, "状态增量")
        phase = "capture"
        admin.collect(entry["requests"])
        paths = {r["path"] for r in entry["requests"] if r.get("checked")}
        for row in entry["requests"]:
            if row["path"] in paths and not row.get("checked"):
                raise ValueError(f"检测到额外请求 {row['path']}")
        entry["pass"] = True
    except Exception as error:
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
        failure(client, navigation, entry, case, phase, error, routes)
    entry.update(ms=elapsed(start), bridgeCalls=client.calls - calls)
    return entry


def load_plan(path, args):
    plan = read_json(path)
    if isinstance(plan, list):
        plan = {"cases": plan}
    validate_regression(plan, args)
    config = plan.get("navigation", {})
    if isinstance(config, str):
        config = read_json(path.parent / config)
    navigation = Navigation(config)
    cases = plan["cases"]
    setup = plan.get("setup", {})
    require(isinstance(cases, list) and cases, "计划必须包含非空场景数组")
    if "home" in setup:
        require(setup["home"] in navigation.scenes, "起点的返回场景未定义")
    for routes in navigation.routes.values():
        for _, steps in routes:
            for step in steps:
                require(next(iter(step)) in UI_STEPS, f"无效导航步骤 {step}")
    for case in cases:
        require(case["name"] and case["steps"], "场景需要名称和操作")
        for step in case["steps"]:
            (op, params), = step.items()
            if op == "goto":
                require(params in navigation.scenes, f"未知导航目标 {params}")
            elif op == "battle":
                from battle.runner import prepare_battle
                prepare_battle(params, path.parent)
            elif op in UI_STEPS:
                step[op] = navigation.expand(params)
            elif op != "request":
                raise ValueError(f"无效步骤 {op}")
    if "mailFor" in setup:
        names = {c["name"] for c in cases}
        require(isinstance(setup["mailFor"], list) and set(setup["mailFor"]) <= names,
                "setup.mailFor 必须是计划内的场景名称数组")
    return navigation, setup, cases


def run_batch(args, navigation, setup, cases):
    start = time.monotonic()
    report = {"startedAtMs": time.time_ns() // 1000000}
    selected, selection = select(cases, args.changed)
    coverage = Coverage(cases, selected, selection)
    report.update(selection=selection, planned=len(selected), cases=[], instances=[])
    lock = threading.Lock()
    order = {case["name"]: i for i, case in enumerate(selected)}
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)

    def record():
        rows = report["instances"]
        results = report["cases"]
        results.sort(key=lambda c: order[c["name"]])
        evidence = [r["setup"] for r in rows if "setup" in r] + results
        battles = [s for item in results for s in item.get("steps", []) if s["op"] == "battle"]
        if battles:
            report["combat"] = {
                "battles": len(battles), "ms": sum(s["ms"] for s in battles),
                "aiCalls": sum(s["aiCalls"] for s in battles),
                "tokens": sum(s["tokens"] for s in battles),
                "scope": "本地战斗驱动执行，不含开发与交互排障",
            }
        report.update(ms=elapsed(start), bridgeCalls=sum(r["bridgeCalls"] for r in rows),
                      caseMs=sum(c["ms"] for c in results), passed=sum(c["pass"] for c in results),
                      repairCount=sum(len(item.get("repairs", [])) for item in evidence),
                      coverage=coverage.summarize(results))
        if len(rows) == 1 and "setup" in rows[0]:
            report["setup"] = rows[0]["setup"]
        body = json.dumps(report, ensure_ascii=False, indent=2)
        if args.report:
            args.report.write_text(body, encoding="utf-8")
        else:
            print(body)

    if args.select_only or (cases and not selected):
        report["selectionOnly"] = args.select_only
        record()
        return 0
    workers = instances(args)
    jobs = list(distribute(workers, selected))
    if args.regression_dir:
        require(all(w.restore_start for w, _ in jobs), "回归计划导出需要可复用的恢复起点")
    context = history_context(args, navigation, jobs) if args.history_dir else None
    for worker, batch in jobs:
        report["instances"].append({"name": worker.name, "assigned": [c["name"] for c in batch],
                                    "bridgeCalls": 0, "pass": False})

    def execute(job, output):
        worker, batch = job
        client = Client(worker)
        begin = time.monotonic()
        row = dict(output, offsetMs=elapsed(start))
        results = []
        history = None
        live = False

        def publish(entries=()):
            with lock:
                output.update(row, ms=elapsed(begin), bridgeCalls=client.calls)
                for result in entries:
                    result.update(instance=worker.name)
                    result.setdefault("source", "live")
                    report["cases"].append(result)
                record()

        try:
            admin = Admin(worker)
            config = setup_for(worker, setup, batch)
            if context:
                history = history_for(context, worker, StartPoints(admin, args.start_dir), config, batch)
                row["context"] = history.context
                # 同实例的后续场景可能依赖前面的写入，不能跳过一半。
                if args.reuse and (hits := history.lookup()):
                    row["pass"] = True
                    publish(hits)
                    return
                history.invalidate()
            live = True
            if config or worker.save_start or worker.restore_start:
                prepare(client, admin, navigation, config, worker, row, coverage.routes)
                if not row["setup"]["pass"]:
                    row["error"] = row["setup"]["error"]
                    row["diagnosis"] = row["setup"]["diagnosis"]
                    return
                if batch:
                    publish()
            for case in batch:
                result = run_case(client, admin, navigation, case, args.timeout, coverage.routes)
                results.append(result)
                publish([result])
                if not result["pass"]:
                    row["error"] = result["error"]
                    row["diagnosis"] = result["diagnosis"]
                    return
            if history:
                history.store(results)
            row["pass"] = True
        except Exception as error:
            row["error"] = str(error)
            row["diagnosis"] = diagnose(row, phase="instance", routes=coverage.routes)
        finally:
            if live and args.regression_dir:
                try:
                    row["regression"] = save_regression(args.regression_dir, navigation, config, batch,
                                                        worker, row, results)
                except Exception as error:
                    row["pass"] = False
                    row["regressionError"] = str(error)
                    row.setdefault("error", f"回归计划保存失败 {error}")
            publish()

    with ThreadPoolExecutor(max_workers=len(jobs)) as pool:
        list(pool.map(execute, jobs, report["instances"]))
    for result in report["cases"]:
        print("PASS" if result["pass"] else "FAIL", result["name"], result["source"], result["ms"], "ms")
    for row in report["instances"]:
        if not row["pass"]:
            print("FAIL", row["name"], row["error"])
            if "diagnosis" in row:
                finding = row["diagnosis"]
                print(finding["code"], finding["summary"], finding["next"])
        if "regression" in row:
            print("回归计划", row["regression"]["path"])
    return int(not all(row["pass"] for row in report["instances"]))


def main():
    adapters = {"activity", "modes", "exploration"}
    if sys.argv[1:2] and sys.argv[1] in adapters:
        import importlib
        return importlib.import_module(sys.argv.pop(1)).main()
    parser = argparse.ArgumentParser(
        description="按 JSON 计划验收本地客户端。每个实例独立串行，失败停止该实例，超时不重发写操作。",
        epilog="""计划为非空场景数组。before/after 是分区字段、client 或 inbox.邮件ID 的点路径期望值，
delta 是数值增量。UI 步骤使用客户端桥的参数，ui_wait 轮询 ui_check。
示例 [{"name":"领取","before":{"status.gold":100},"steps":[
{"ui_wait":{"items":[{"selector":{"path":"页面/领取"},"active":true,"hittable":true}]}},
{"ui_click":{"path":"页面/领取","hit_test":true}},
{"request":{"path":"/mail/receiveAllMail","nonempty":["items"]}}],
"delta":{"status.gold":123}}]
request 可用 body、response 指定请求和响应的字段期望值。
普通战斗需本地服务、服务端抓包、pycryptodome、已登录的游戏与 MAA 作业插件。
示例 [{"name":"1-7","steps":[{"battle":{"stageId":"main_01-07","strategy":"deploy",
"plan":"1-7.json","apCost":6,"stars":3,"mission":"weekly_701","minRewards":{"inventory.30012":1}}}]}]
plan 可为 MAA 作业对象或相对文件名，自动编队会覆盖选定编队，次数设为 1。
strategy 为 deploy、replay（原生代理，无需作业）或 auto（录像匹配时优先代理，否则部署）。
outcome 默认为 win。loss 等待防线被突破，显式指定 retreat 为 true 可改为开战后撤退。
失败页自动退出需支持 battle_dismiss_defeat 的客户端桥。周任务 weekly_701 至 weekly_706 需处于进行中。
replayHash 绑定原生录像摘要。归档 JSON 可在保有匹配录像的账号上作为计划执行。
独立本机 HTTP 模拟场景请用 activity、modes、exploration 子命令，分别加 --help 查看参数。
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
邮件回执不随玩家恢复。给 setup.mail 提供管理面邮件草稿，用 inbox.$mail.received 核对领取。
setup.mailFor 可列出需要发信的场景名称，仅这些场景所在实例发信。
--changed 根据 request.path、可选 endpoints 数组和 sources 仓库相对路径通配符选择场景。
同一 group 的场景一起选择并在同一实例按原顺序运行。其余场景须能独立从起点执行。
--instances 接受独立存档、管理面和管道的实例数组，路径相对清单。例如
[{"name":"A","gamePort":18080,"adminPort":18081,"tokenFile":"a/token","pipe":"\\\\\\\\.\\\\pipe\\\\a"}]
实例可用 restoreStart 覆盖默认起点名，用 client 覆盖 setup.client 中对应的同步条件。
--history-dir 记录真实通过的实例批次。--reuse 仅整组复用匹配的起点、构建、工作区和计划，
仍会只读核对管理面的账号和内容包。历史命中不执行 UI、不恢复存档、不发信。
ui_click 可用 {"path":"$旧按钮","fallback_paths":["$新按钮"],"ready_ms":300,"hit_test":true}。
hit_test 在点击前用 Unity 检查所选矩形中心的命中控件。ui_check 和 ui_wait 用 hittable
断言该点能否命中，actual.hit 报告首个命中对象、接收点击的控件或未命中原因。
主路径不存在时才查备选，仅在唯一活动目标稳定可点击后发送一次。命中多个目标时终止。
启用 hit_test 时，备用路径和稳定等待会锁定所选实例。同路径控件更换后重新计时。
直接点击可在 selector 中同时指定 path 和 instance_id，后者取自 ui_find 返回的 instanceId。
按钮中心被局部遮挡时可用 {"name":"继续按钮","hit_test":true,"hit_from":{"text":"点击继续"}}。
hit_from 只改变检测位置，文字中心必须实际命中指定按钮。仅支持直接点击。
fallback_paths 和 ready_ms 仅支持顶层 path。
navigation.recoveries 可列出与 routes 同格式的恢复路线。导航偏离时仅按已声明的
意外前景到预期场景的路线纠正一次，只写安全的导航点击和检查，不要放领取或提交操作。
报告中 diagnosis 包含失败阶段、步骤、契约与写入风险，repairs 保留实际恢复动作。
--regression-dir 导出的 JSON 可直接作为计划，配单实例连接参数及 --start-dir 实跑。
回归需原起点内容，禁用 --reuse、--changed 和多实例分配。""",
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("plan", type=Path, nargs="?", help="本地 JSON 计划路径")
    parser.add_argument("--report", type=Path, help="执行计划时必填，记录准备和执行耗时及失败位置")
    parser.add_argument("--battle-archive", type=Path, help="按战斗保存已核实的原生录像、作业和重跑计划")
    parser.add_argument("--start-dir", type=Path, default=Path("tmp/client-starts"), help="起点目录，默认 tmp/client-starts")
    parser.add_argument("--fields", nargs="+", help="保存起点时选取的玩家分区字段")
    starts = parser.add_mutually_exclusive_group()
    starts.add_argument("--list-starts", action="store_true", help="列出起点、字段及当前账号和版本兼容性")
    starts.add_argument("--save-start", metavar="NAME", help="以唯一名称保存执行前的测试起点")
    starts.add_argument("--restore-start", metavar="NAME", help="按名称恢复测试起点；同步在线客户端")
    parser.add_argument("--changed", nargs="?", const="HEAD", metavar="BASE", help="按基线到工作区的改动选测，默认 HEAD，A..B 比较两个提交")
    parser.add_argument("--select-only", action="store_true", help="只列选测原因、未匹配端点和覆盖范围，无需客户端")
    parser.add_argument("--instances", type=Path, help="并行实例 JSON 清单，替代单实例连接参数")
    parser.add_argument("--history-dir", type=Path, help="保存通过记录的本地目录，需要 --restore-start 和 --build-id")
    parser.add_argument("--regression-dir", type=Path, help="按实跑实例沉淀可重放的成功或失败计划，需要恢复起点")
    parser.add_argument("--build-id", help="客户端、桥、服务端与测试环境的联合版本，任一变化需更新")
    parser.add_argument("--reuse", action="store_true", help="优先复用 --history-dir 中未过期的成功记录")
    parser.add_argument("--history-ttl", type=float, default=3600, help="历史有效秒数，默认 3600，同一游戏日内有效")
    parser.add_argument("--token-file", type=Path, help="本机管理面的 token_file")
    parser.add_argument("--admin-port", type=int, help="本机管理端口")
    parser.add_argument("--game-port", type=int, help="本机游戏服务端口")
    parser.add_argument("--uid", type=int, default=1)
    parser.add_argument("--pipe", help="本地命名管道，默认 dtnext-il2cpp-bridge")
    parser.add_argument("--timeout", type=float, help="每步等待秒数，含战斗的计划默认 300，其他默认 45")
    args = parser.parse_args()
    require(not args.fields or args.save_start, "--fields 只用于保存测试起点")
    require(not args.reuse or args.history_dir, "--reuse 需要 --history-dir")
    require(args.plan or not (args.changed or args.select_only or args.history_dir or args.instances or args.regression_dir),
            "选测、并行和历史结果需要执行计划")
    if args.list_starts:
        require(not args.plan, "列出起点时不执行计划")
        print(json.dumps(StartPoints(Admin(instances(args)[0]), args.start_dir).list(), ensure_ascii=False, indent=2))
        return 0
    if args.plan:
        require(args.report or args.select_only, "执行计划需要 --report")
        navigation, setup, cases = load_plan(args.plan, args)
    else:
        require(args.save_start or args.restore_start, "请提供计划或起点操作")
        navigation, setup, cases = Navigation({}), {}, []
    if args.timeout is None:
        args.timeout = 300 if any("battle" in step for case in cases for step in case["steps"]) else 45
    return run_batch(args, navigation, setup, cases)


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    sys.exit(main())
