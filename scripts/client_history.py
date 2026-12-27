"""Reuse successful local client checks within the same execution context."""

import hashlib
import json
import subprocess
import time
import uuid
from collections import Counter
from pathlib import Path


def _fingerprint(value):
    # 导航场景的键顺序决定前景优先级。
    return hashlib.sha256(json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode()).hexdigest()


def workspace_revision():
    root = Path(__file__).resolve().parents[1]
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root).decode().strip()
    status = subprocess.check_output([
        "git", "--no-optional-locks", "status", "--porcelain=v1", "--no-renames", "-z", "-uall",
        "--", ".cargo", "Cargo.toml", "Cargo.lock", "crates", "contracts", "scripts/*.py",
        "tools", "data", ":(exclude)data/prts",
    ], cwd=root)
    changes = {}
    for name in sorted({row[3:] for row in status.decode().split("\0") if row}):
        path = root / name
        changes[name] = hashlib.sha256(path.read_bytes()).hexdigest() if path.is_file() else None
    return f"{head}+{_fingerprint(changes)}" if changes else head


class History:
    def __init__(self, directory, ttl_seconds, identity):
        self.ttl_ms = ttl_seconds * 1000
        self.context = _fingerprint(identity)
        self.path = Path(directory) / f"{self.context}.json"
        self.cases = identity["cases"]

    def invalidate(self):
        self.path.unlink(missing_ok=True)

    def lookup(self):
        hits = []
        try:
            record = json.loads(self.path.read_bytes())
            saved = record["savedAtMs"]
            if (record["fingerprint"] != self.context or record["pass"] is not True
                    or type(saved) is not int or not 0 <= time.time_ns() // 1000000 - saved < self.ttl_ms):
                return None
            for case in self.cases:
                rows = record["cases"][case["name"]]
                expected = [step["request"]["path"] for step in case["steps"] if "request" in step]
                optional = Counter()
                for step in case["steps"]:
                    if "battle" not in step:
                        continue
                    spec = step["battle"]
                    # 原生录像槽不随字段起点恢复。优选代理或未绑定录像时必须重新检查。
                    if spec["strategy"] == "auto" or (spec["strategy"] == "replay" and not spec.get("replayHash")):
                        return None
                    expected.extend(("/quest/battleStart", "/quest/battleFinish"))
                    if spec["strategy"] == "replay":
                        optional["/quest/getBattleReplay"] += 1
                    elif spec["outcome"] == "win":
                        optional["/quest/saveBattleReplay"] += 1
                if (not isinstance(rows, list)
                        or any(row["checked"] is not True or row["status"] != 200 for row in rows)):
                    return None
                actual = Counter(row["path"] for row in rows)
                required = Counter(expected)
                if not required <= actual <= required + optional:
                    return None
                hits.append({"name": case["name"], "pass": True, "source": "history",
                             "history": {"savedAtMs": saved, "fingerprint": self.context, "requests": rows},
                             "ms": 0, "bridgeCalls": 0, "steps": [], "requests": []})
        except (FileNotFoundError, ValueError, KeyError, TypeError):
            return None
        return hits

    def store(self, results):
        cases = {result["name"]: [
            {key: row[key] for key in ("path", "status", "checked")}
            for row in result["requests"] if row.get("checked")
        ] for result in results}
        record = {"fingerprint": self.context, "pass": True, "savedAtMs": time.time_ns() // 1000000,
                  "cases": cases}
        self.path.parent.mkdir(parents=True, exist_ok=True)
        temp = self.path.with_suffix(f".{uuid.uuid4().hex}.tmp")
        try:
            temp.write_text(json.dumps(record, ensure_ascii=False), encoding="utf-8")
            temp.replace(self.path)
        finally:
            temp.unlink(missing_ok=True)
