"""Resolve UI paths and navigate a client from its currently visible scene."""

from collections import deque


class Navigation:
    def __init__(self, config):
        self.paths = config.get("paths", {})
        self.paths = {name: self._path(path, (name,)) for name, path in self.paths.items()}
        self.scenes = self.expand(config.get("scenes", {}))
        self.routes = {name: [] for name in self.scenes}
        for route in self.expand(config.get("routes", [])):
            source, target, steps = route["from"], route["to"], route["steps"]
            if source not in self.scenes or target not in self.scenes:
                raise ValueError(f"导航路线包含未知场景 {source} → {target}")
            if not steps or any(len(step) != 1 or "goto" in step for step in steps):
                raise ValueError(f"无效导航步骤 {source} → {target}")
            self.routes[source].append((target, steps))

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
            return {key: self._path(item) if key in ("path", "root") and isinstance(item, str)
                    else self.expand(item) for key, item in value.items()}
        return value

    def current(self, check):
        for params, groups in self.batches:
            rows = check(params)["items"]
            for name, span in groups:
                items = rows[span]
                for item in items:
                    if item.get("reason") in ("ambiguous_selector", "scan_truncated"):
                        raise ValueError(f"无法判定场景 {name}，{item['reason']} {item['selector']}")
                if all(item["pass"] for item in items):
                    return name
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

    def goto(self, target, check, perform):
        if target not in self.scenes:
            raise ValueError(f"未定义导航场景 {target}")
        source = self.current(check)
        visited = [source]
        for dest, steps in self._route(source, target):
            for step in steps:
                (op, params), = step.items()
                perform(op, params)
            perform("ui_wait", self.scenes[dest])
            visited.append(dest)
        return visited
