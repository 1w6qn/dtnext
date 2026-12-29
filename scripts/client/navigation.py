"""Resolve UI paths and navigate a client from its currently visible scene."""

import time
from collections import deque

from common import elapsed


def resolve_click(params, find, deadline, record):
    options = params.copy()
    alternatives = options.pop("fallback_paths", [])
    stable = options.pop("ready_ms", 0) / 1000
    hit_test = options.pop("hit_test", False)
    if set(options) != {"path"} or stable < 0:
        raise ValueError("备用路径和稳定等待仅支持明确路径的点击")
    primary = options["path"]
    since, previous = None, None
    while True:
        candidates = []
        for path in dict.fromkeys([primary, *alternatives]):
            query = {"path": path, "limit": 2}
            if hit_test:
                query["hit_test"] = True
            result = find(query)
            if result["truncated"] or result.get("depthTruncated") or result["count"] > 1:
                record["matchCount"] = result["count"]
                raise ValueError(f"UI selector 扫描不完整或匹配多个控件 {path}")
            if result["count"]:
                item = result["matches"][0]
                candidates.append((path, item))
                if path == primary:
                    break
        if len(candidates) > 1:
            record["matches"] = [path for path, _ in candidates]
            raise ValueError("UI selector 多个备用路径匹配，停止点击")
        if candidates:
            path, item = candidates[0]
            if hit_test:
                record["hit"] = item["hit"]
            if (item["activeInHierarchy"] and item.get("interactable", True)
                    and (not hit_test or item["hit"].get("hittable") is True)):
                selector = {"path": path}
                if hit_test:
                    selector["instance_id"] = item["instanceId"]
                now = time.monotonic()
                if previous != selector:
                    since, previous = now, selector
                if now - since >= stable:
                    return {"selector": selector, "hit_test": True} if hit_test else selector
            else:
                previous = None
        else:
            previous = None
        if time.monotonic() + 0.1 >= deadline:
            raise ValueError(f"UI selector 未找到稳定可点击的控件 {primary}")
        record["waited"] = True
        time.sleep(0.1)


class Navigation:
    def __init__(self, config):
        self.config = config
        self.paths = config.get("paths", {})
        self.paths = {name: self._path(path, (name,)) for name, path in self.paths.items()}
        self.scenes = self.expand(config.get("scenes", {}))
        self.routes = {name: [] for name in self.scenes}
        self.recoveries = {}
        for route in self.expand(config.get("routes", [])):
            source, target, steps = route["from"], route["to"], route["steps"]
            if source not in self.scenes or target not in self.scenes:
                raise ValueError(f"导航路线包含未知场景 {source} → {target}")
            if not steps or any(len(step) != 1 or "goto" in step for step in steps):
                raise ValueError(f"无效导航步骤 {source} → {target}")
            self.routes[source].append((target, steps))
        for route in self.expand(config.get("recoveries", [])):
            source, target, steps = route["from"], route["to"], route["steps"]
            if (source not in self.scenes or target not in self.scenes or source == target
                    or not steps or source in self.recoveries.get(target, {})):
                raise ValueError(f"无效恢复路线 {source} → {target}")
            for step in steps:
                (op, params), = step.items()
                if not (op in ("ui_check", "ui_wait") or op == "ui_click"
                        and set(params) in ({"path"}, {"path", "hit_test"})):
                    raise ValueError("恢复路线只允许明确路径的导航点击和界面检查")
            self.recoveries.setdefault(target, {})[source] = steps

        # 弹窗可能保留下层控件的激活状态。按配置的前景到背景顺序合批。
        self.batches = []
        for name, scene in self.scenes.items():
            options = scene.copy()
            options.pop("stable_ms", None)
            items = options.pop("items")
            if not 1 <= len(items) <= 50:
                raise ValueError(f"场景 {name} 需要 1 到 50 个 UI 条件")
            if not self.batches or options != scope or len(checks) + len(items) > 50:
                scope, checks, groups = options, [], []
                self.batches.append(({**scope, "items": checks}, groups))
            start = len(checks)
            checks.extend(items)
            groups.append((name, slice(start, len(checks))))

    def _path(self, path, chain=()):
        if not isinstance(path, str) or not path:
            raise ValueError(f"无效控件路径 {path!r}")
        if not path.startswith("$"):
            return path
        name, slash, suffix = path[1:].partition("/")
        if name not in self.paths:
            raise ValueError(f"未定义控件路径 ${name}")
        if name in chain:
            raise ValueError(f"控件路径循环引用 {' → '.join((*chain, name))}")
        return self._path(self.paths[name], (*chain, name)) + slash + suffix

    def expand(self, value):
        if isinstance(value, list):
            return [self.expand(item) for item in value]
        if isinstance(value, dict):
            if "fallback_paths" in value:
                paths = value["fallback_paths"]
                if not isinstance(paths, list) or not paths:
                    raise ValueError("fallback_paths 需要非空路径数组")
                value = {**value, "fallback_paths": [self._path(path) for path in paths]}
            return {key: self._path(item) if key in ("path", "root") and isinstance(item, str)
                    else self.expand(item) for key, item in value.items()}
        return value

    def current(self, check, *, optional=False):
        for params, groups in self.batches:
            rows = check(params)["items"]
            for name, span in groups:
                items = rows[span]
                for item in items:
                    if item.get("reason") in ("ambiguous_selector", "scan_truncated"):
                        raise ValueError(f"无法判定场景 {name}，{item['reason']} {item['selector']}")
                if all(item["pass"] for item in items):
                    return name
        if not optional:
            raise ValueError(f"当前界面未匹配任何场景（{'、'.join(self.scenes)}）")

    def _route(self, source, target):
        queue = deque([(source, [])])
        seen = {source}
        while queue:
            current, route = queue.popleft()
            if current == target:
                return route
            for dest, steps in self.routes[current]:
                if dest not in seen:
                    seen.add(dest)
                    queue.append((dest, [*route, (dest, steps)]))
        raise ValueError(f"没有可达的导航路线 {source} → {target}")

    def goto(self, target, check, perform, nav, entry, deadline):
        if target not in self.scenes:
            raise ValueError(f"未定义导航场景 {target}")
        mark = time.monotonic()
        source = self.current(check, optional=True)
        settling = source is None
        while not source and time.monotonic() + 0.1 < min(deadline, mark + 1.5):
            time.sleep(0.1)
            source = self.current(check, optional=True)
        if not source:
            raise ValueError(f"当前界面未匹配任何场景（{'、'.join(self.scenes)}）")
        visited = nav["route"] = [source]

        def repaired(code, start, origin, dest, step):
            entry.setdefault("repairs", []).append({
                "code": code, "step": step, "from": origin, "to": dest,
                "ms": elapsed(start),
            })

        if settling:
            repaired("scene_settled", mark, None, source, len(entry["steps"]) + 1)
        for dest, steps in self._route(source, target):
            first = len(entry["steps"])
            for step in steps:
                (op, params), = step.items()
                perform(op, params)
            redirects = self.recoveries.get(dest, {})
            observed = None
            if redirects:
                observed = self.current(check, optional=True)
                while observed in (None, visited[-1]) and time.monotonic() + 0.1 < deadline:
                    time.sleep(0.1)
                    observed = self.current(check, optional=True)
                if observed in redirects:
                    start = time.monotonic()
                    visited.append(observed)
                    perform("ui_wait", self.scenes[observed])
                    issued = {path for s in entry["steps"][first:] if s["op"] == "ui_click"
                              for path in (s["path"], s.get("selectedPath"))}
                    for step in redirects[observed]:
                        (op, params), = step.items()
                        if op == "ui_click":
                            if params["path"] in issued:
                                raise ValueError(f"恢复路线不能重复点击 {params['path']}")
                            issued.add(params["path"])
                        perform(op, params)
                elif observed != dest:
                    raise ValueError(f"未到达 {dest}，实际前景为 {observed or '未知'}")
            perform("ui_wait", self.scenes[dest])
            if observed in redirects:
                if self.current(check) != dest:
                    raise ValueError(f"恢复后前景与 {dest} 不符")
                repaired("scene_redirect", start, observed, dest, first + 1)
            visited.append(dest)
