"""Distribute a client plan across isolated local sessions and summarize evidence."""

import argparse
import json
import time

from client_history import History, workspace_revision
from client_selection import contracts, endpoints, select


def instances(args):
    if args.instances:
        if args.token_file or args.admin_port or args.game_port or args.pipe:
            raise ValueError("--instances 与单实例连接参数不能同时使用")
        if args.list_starts or args.save_start:
            raise ValueError("列出或保存起点请指定单个实例")
        rows = json.loads(args.instances.read_bytes())
        if not isinstance(rows, list) or not rows:
            raise ValueError("--instances 需要非空实例数组")
        workers = [argparse.Namespace(**{
            **vars(args), "name": row["name"], "pipe": row["pipe"],
            "token_file": args.instances.parent / row["tokenFile"],
            "game_port": row["gamePort"], "admin_port": row["adminPort"],
            "restore_start": row.get("restoreStart", args.restore_start),
            "client_fields": row.get("client", {}),
            "uid": row.get("uid", args.uid),
        }) for row in rows]
    else:
        if not (args.token_file and args.admin_port and args.game_port):
            raise ValueError("需要 --instances 或 --token-file、--admin-port 和 --game-port")
        args.name = "local"
        args.client_fields = {}
        args.pipe = args.pipe or r"\\.\pipe\dtnext-il2cpp-bridge"
        workers = [args]
    names, pipes, ports = set(), set(), set()
    for worker in workers:
        if worker.client_fields and not worker.restore_start:
            raise ValueError("实例的 client 同步条件需要配套的恢复起点")
        if not worker.name or worker.name in names:
            raise ValueError("实例名不能为空或重复")
        names.add(worker.name)
        pipe = worker.pipe.casefold()
        if not pipe.startswith("\\\\.\\pipe\\") or pipe in pipes:
            raise ValueError("各实例需要独立的本地命名管道")
        pipes.add(pipe)
        for port in (worker.admin_port, worker.game_port):
            if type(port) is not int or not 0 < port <= 65535 or port in ports:
                raise ValueError("各实例需要独立的有效游戏和管理端口")
            ports.add(port)
    return workers


def choose(cases, base):
    if len({c["name"] for c in cases}) != len(cases):
        raise ValueError("计划中的场景名称不能重复")
    selected, evidence = select(cases, base)
    groups = {c["group"] for c in selected if "group" in c}
    for case in cases:
        if "group" in case and case["group"] in groups:
            evidence["reasons"].setdefault(case["name"], [f"同组 {case['group']}"])
    return [c for c in cases if c["name"] in evidence["reasons"]], evidence


def distribute(workers, cases):
    def key(case):
        return ("group", case["group"]) if "group" in case else ("case", case["name"])

    groups = list(dict.fromkeys(map(key, cases)))
    count = min(len(workers), len(groups)) or 1
    for index, worker in enumerate(workers[:count]):
        start, end = index * len(groups) // count, (index + 1) * len(groups) // count
        assigned = set(groups[start:end])
        yield worker, [case for case in cases if key(case) in assigned]


def setup_for(worker, setup, batch):
    config = setup.copy()
    if "mailFor" in config and not any(case["name"] in config["mailFor"] for case in batch):
        config.pop("mail", None)
    if worker.client_fields:
        config["client"] = {**config.get("client", {}), **worker.client_fields}
    return config


def history_context(args, navigation, jobs):
    if not args.build_id or not all(w.restore_start for w, _ in jobs) or not args.history_ttl > 0:
        raise ValueError("历史结果需要 --build-id、--restore-start 及正数有效期")
    # 与 dtnext-rules-core 的 game_day_key 同步，东八区凌晨四点换日。
    return {"revision": workspace_revision(), "build": args.build_id,
            "gameDay": (int(time.time()) + 4 * 3600) // 86400,
            "navigation": navigation.config, "timeout": args.timeout}


def history_for(context, worker, starts, setup, cases):
    snapshot = json.loads(starts.path(worker.restore_start).read_bytes())
    if snapshot["player"] != starts.identity():
        raise ValueError("测试玩家或内容包与历史起点不匹配")
    return History(worker.history_dir, worker.history_ttl, {
        **context, "start": snapshot, "instance": worker.name, "pipe": worker.pipe,
        "ports": [worker.game_port, worker.admin_port], "setup": setup, "cases": cases,
    })


class Coverage:
    def __init__(self, cases, selected, selection):
        self.plan = {c["name"] for c in cases}
        self.selected = {c["name"] for c in selected}
        self.routes = contracts()
        self.contracts = set(self.routes)
        self.affected = set(selection["affectedEndpoints"])
        self.declared = {path for case in cases for path in endpoints(case)}
        self.targets = {path for case in selected for path in endpoints(case)}

    def summarize(self, results):
        live, history = set(), set()
        passed = set()
        for case in results:
            if not case["pass"]:
                continue
            passed.add(case["name"])
            paths = history if case["source"] == "history" else live
            paths.update(r["path"] for r in case.get("history", case)["requests"] if r.get("checked"))
        verified = live | history

        def counts(paths):
            total, checked = len(paths), len(paths & verified)
            return {"total": len(paths), "live": len(paths & live), "history": len(paths & history),
                    "verified": checked, "verifiedPercent": round(100 * checked / total, 2) if total else None}

        return {
            "scenarios": {"total": len(self.plan), "selected": len(self.selected),
                          "live": sum(c["source"] == "live" and c["pass"] for c in results),
                          "history": sum(c["source"] == "history" for c in results),
                          "verified": len(passed),
                          "unverified": sorted(self.selected - passed)},
            "planEndpoints": counts(self.declared), "selectedEndpoints": counts(self.targets),
            "affectedEndpoints": counts(self.affected), "contracts": counts(self.contracts),
            "livePaths": sorted(live), "historyPaths": sorted(history),
            "unverifiedPaths": sorted(self.targets - verified),
            "unverifiedAffected": sorted(self.affected - verified),
            "unknownContracts": sorted(self.declared - self.contracts),
        }
