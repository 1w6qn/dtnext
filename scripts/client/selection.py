"""Select client scenarios from endpoint contracts and the working tree."""

import json
import re
import subprocess
from collections import defaultdict
from fnmatch import fnmatchcase

from common import ROOT, SERVER_ROOTS


SHARED_PACKAGES = (
    "engine/net/", "engine/shard/", "rules/game/", "rules/core/", "engine/state/",
    "engine/store/", "protocol/contract/", "foundation/json/", "foundation/data/",
    "foundation/client-bridge/",
)
ENDPOINTS = "protocol/endpoints/"


def endpoints(case):
    paths = {step["request"]["path"] for step in case["steps"] if "request" in step}
    for step in case["steps"]:
        if "battle" in step:
            spec = step["battle"]
            paths.update(("/quest/battleStart", "/quest/battleFinish"))
            if spec["strategy"] != "deploy":
                paths.add("/quest/getBattleReplay")
            if spec["strategy"] != "replay" and spec["outcome"] == "win":
                paths.add("/quest/saveBattleReplay")
    return paths.union(case.get("endpoints", []))


def _rows(data):
    for section in data.values() if isinstance(data, dict) else (data,):
        if isinstance(section, list):
            yield from (row for row in section if isinstance(row, dict) and "path" in row)


def _git(*args):
    result = subprocess.run(["git", "-c", "core.quotePath=false", *args], cwd=ROOT,
                            capture_output=True, encoding="utf-8")
    if result.returncode:
        raise ValueError(result.stderr.strip())
    return result.stdout


def _contract_file(name):
    return name.endswith(".json") and (name.startswith(ENDPOINTS) or name.rpartition("/")[0] == "protocol")


def contracts(revision=None):
    if revision:
        names = _git("ls-tree", "-r", "--name-only", revision, "--", ENDPOINTS).splitlines()
        contents = (_git("show", revision + ":" + name) for name in names if name.endswith(".json"))
    else:
        contents = (p.read_bytes() for p in sorted((ROOT / ENDPOINTS).glob("*.json")))
    return {row["path"]: row for data in contents for row in _rows(json.loads(data))}


def _changes(base):
    refs = base.split("..")
    if len(refs) > 2 or "..." in base or not all(refs):
        raise ValueError("请指定单个 Git 基线或 A..B 两个提交")
    commits = [_git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}").strip()
               for ref in refs]
    fields = _git("diff", "--name-status", "--no-renames", "-z", *commits, "--").split("\0")
    files = dict(zip(fields[1::2], fields[::2]))
    if len(commits) == 1:
        for name in _git("ls-files", "--others", "--exclude-standard", "-z").split("\0"):
            if name:
                files[name] = "A"
    return commits, dict(sorted(files.items()))


def _contract_changes(commits, name, status):
    def index(data):
        rows = defaultdict(list)
        for row in _rows(json.loads(data)):
            rows[row["path"]].append(row)
        return rows

    old = {} if status == "A" else index(_git("show", commits[0] + ":" + name))
    new = {}
    if status != "D":
        data = _git("show", commits[1] + ":" + name) if len(commits) == 2 else (ROOT / name).read_bytes()
        new = index(data)
    return {path for path in old.keys() | new.keys() if old.get(path) != new.get(path)}


def _rust_changes(commits, files):
    rust = [name for name in files if name.startswith(SERVER_ROOTS) and name.endswith(".rs")]
    paths = [f"{root}**/*.rs" for root in SERVER_ROOTS]
    generated = "protocol/contract/src/generated.rs"
    if generated in rust and any(_contract_file(name) for name in files):
        rust.remove(generated)
        paths.append(f":(exclude){generated}")
    if not rust:
        return {}
    # 保留 @@ 的函数名，改动只涉及函数体时也能定位处理器。
    patch = _git("diff", "--no-ext-diff", "--no-color", "--no-renames", "-U0",
                 "--src-prefix=a/", "--dst-prefix=b/", *commits, "--", *paths)
    chunks = re.split(r"(?m)^diff --git a/(.+) b/\1$", patch)
    changes = dict(zip(chunks[1::2], chunks[2::2]))
    if len(commits) == 1:
        for name in rust:
            if files[name] == "A" and name not in changes:
                changes[name] = (ROOT / name).read_text(encoding="utf-8")
    return changes


def _key(word):
    return word.lower().replace("_", "")


def _source_index(routes):
    modules, symbols = defaultdict(set), defaultdict(set)
    for path, row in routes.items():
        domain, _, action = row.get("handler", "").partition("::")
        parts = path.strip("/").split("/")
        for module in [domain, *parts[:-1]]:
            modules[_key(module)].add(path)
        encoder = f"{domain}_{action}_body" if row.get("response_fields") else None
        for symbol in (action, parts[-1], row.get("request"), row.get("response"), encoder):
            if symbol:
                symbols[_key(symbol)].add(path)
    return modules, symbols


def _source_domains(name):
    # 共享模块供多个域调用，不能按叶子文件名缩小范围。
    if name.startswith(("engine/net/src/accounts/", "foundation/data/src/resources/",
                        "rules/core/src/combat/", "rules/game/src/economy/grant/")):
        return
    layer, package, *parts = name.removesuffix(".rs").split("/")
    if layer == "rules" and package not in ("game", "core"):
        parts.append(package)
    # 路径组合优先于同名叶子，如 sandbox/v3/recruit 属于沙盒而非公开招募。
    domains = {
        "account/character": "operators",
        "act12side/mission": "act12side",
        "act20side/social": "act20side",
        "activities/battle": "activity_battle",
        "activities/missions": "activity_missions",
        "activities/shop": "default_activity",
        "attendance/checkin": "checkin",
        "autochess/economy": "autochess",
        "character/rotation": "char_rotation",
        "combat/fifth_anniv": "fifth_anniv",
        "enemy_duel/room": "enemy_duel",
        "halfidle/roster": "halfidle",
        "shop/template": "template_shop",
        "standalone/default": "default_activity",
        "story/collection": "story_collection_legacy",
        "story/review": "story_review",
    }
    if name.startswith("rules/game/src/"):
        domains.update({
            "battle/start": "combat",
            "mission/activity_claims": "mission",
            "mission/coop_claims": "mission",
            "progress/sources": "medal",
            "social/profile": "social",
        })
    if name.startswith("engine/net/src/server/"):
        domains.update({
            "activities/events": "event_routes",
            "modes/challenge": "challenge_modes",
        })
    for i in range(len(parts) - 1, 0, -1):
        parent, child = parts[i - 1], parts[i]
        if parent in ("autochess", "multiplay", "sandbox"):
            yield f"{parent}_{child}"
        if domain := domains.get(f"{parent}/{child}"):
            yield domain
    aliases = {"base": "building"}
    if layer in ("engine", "rules"):
        aliases["activities"] = "activity"
    for part in reversed(parts):
        yield aliases.get(part, part)


def _source_hits(name, patch, routes, modules, symbols):
    keys = (_key(domain) for domain in _source_domains(name))
    scope = next((modules[key] for key in keys if key in modules), set())
    # 每日签到规则与活动签到绑定同名，处理不同的请求。
    if name.endswith("/account/checkin.rs"):
        scope = {p for p in routes if p.startswith("/user/") and "checkin" in p.lower()}
    hits = set(re.findall(r'"(/[^"\s]+)"', patch)) & routes.keys()
    for word in set(re.findall(r"\b[A-Za-z_]\w*\b", patch)):
        paths = symbols.get(_key(word), set())
        wire_name = word[0].islower() and not word.islower()
        if wire_name:
            paths = {p for p in paths if p.endswith("/" + word)}
        if len(paths) == 1 and (wire_name or "_" in word or word.endswith(("Request", "Response"))):
            hits.update(paths)
        else:
            hits.update(paths & scope)
    return hits or scope


def _selection_evidence(cases, base):
    for case in cases:
        for key in ("sources", "endpoints"):
            values = case.get(key, [])
            if not isinstance(values, list) or not all(isinstance(v, str) and v for v in values):
                raise ValueError(f"{case['name']} 的 {key} 需要字符串数组")
    evidence = {"base": base, "changedFiles": [], "affectedEndpoints": [],
                "unmatchedEndpoints": [], "reasons": {}, "endpointSources": {}}
    if base is None:
        evidence["reasons"] = {case["name"]: ["全计划"] for case in cases}
        return evidence

    commits, files = _changes(base)
    evidence["commits"] = commits
    evidence["changedFiles"] = list(files)
    affected, shared = defaultdict(list), []
    for name, status in files.items():
        if name == "data/drop.json" or name.startswith("rules/drops/src/"):
            affected["/quest/battleFinish"].append(name)
        if (fnmatchcase(name, "scripts/client/*.py") or name.startswith("tools/il2cpp/bridge/")
                or name in ("Cargo.toml", "Cargo.lock")
                or name.startswith(SERVER_ROOTS) and name.endswith("/Cargo.toml")
                or _contract_file(name) and not name.startswith(ENDPOINTS)):
            shared.append(name)
        if name.startswith(ENDPOINTS) and name.endswith(".json"):
            for path in sorted(_contract_changes(commits, name, status)):
                affected[path].append(name)
    patches = _rust_changes(commits, files)
    if patches:
        routes = contracts(commits[1] if len(commits) == 2 else None)
        modules, symbols = _source_index(routes)
    for name, patch in patches.items():
        hits = _source_hits(name, patch, routes, modules, symbols)
        for path in hits:
            affected[path].append(name)
        if not hits and name.startswith(SHARED_PACKAGES):
            shared.append(name)

    covered = set()
    for case in cases:
        paths = endpoints(case)
        covered.update(paths)
        reasons = [f"端点 {path}" for path in sorted(paths & affected.keys())]
        reasons.extend(f"文件 {name}" for name in files
                       if any(fnmatchcase(name, pattern) for pattern in case.get("sources", [])))
        reasons.extend(f"共享变更 {name}" for name in shared)
        if reasons:
            evidence["reasons"][case["name"]] = reasons
    evidence.update(affectedEndpoints=sorted(affected), unmatchedEndpoints=sorted(affected.keys() - covered),
                    endpointSources=dict(sorted(affected.items())))
    return evidence


def select(cases, base=None):
    if len({c["name"] for c in cases}) != len(cases):
        raise ValueError("计划中的场景名称不能重复")
    evidence = _selection_evidence(cases, base)
    reasons = evidence["reasons"]
    groups = {c["group"] for c in cases if c["name"] in reasons and "group" in c}
    for case in cases:
        if "group" in case and case["group"] in groups:
            reasons.setdefault(case["name"], [f"同组 {case['group']}"])
    return [c for c in cases if c["name"] in reasons], evidence
