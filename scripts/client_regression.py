"""Save a replayable local client plan without copying runtime observations."""

import hashlib
import json
import uuid

from client_starts import start_path


def _pick(source, *keys):
    return {key: source[key] for key in keys if key in source}


def _digest(value):
    data = json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(data.encode()).hexdigest()


def _snapshot(args):
    return json.loads(start_path(args.start_dir, args.restore_start).read_bytes())


def validate_regression(plan, args) -> None:
    if "regression" not in plan:
        return
    if args.reuse or args.changed is not None:
        raise ValueError("回归计划必须完整实跑，不能使用 --reuse 或 --changed")
    if args.select_only:
        return
    if args.instances or args.save_start:
        raise ValueError("回归计划需要单实例连接参数并恢复原起点，不能使用 --instances 或 --save-start")
    record = plan["regression"]
    args.restore_start = args.restore_start or record["restoreStart"]
    snapshot = _snapshot(args)
    if _digest(snapshot) != record["startHash"] or str(args.uid) != str(snapshot["player"]["uid"]):
        raise ValueError("回归起点内容或玩家不匹配，请核对 --start-dir、--restore-start 和 --uid")


def _replay_plan(navigation, setup, batch, results):
    # 准备失败时也需要一个场景，才能通过同一计划入口再次执行准备。
    cases = [_pick(case, "name", "group", "endpoints", "sources", "steps", "before", "after", "delta")
             for case in batch[:max(1, len(results))]]
    config = _pick(setup, "home", "fields", "client", "mail", "mailFor")
    if "mailFor" in config:
        names = {case["name"] for case in cases}
        # 原批次已启用的邮件属于起点准备，即使触发它的后续场景尚未执行。
        mail_for = [name for name in config.pop("mailFor") if name in names]
        if mail_for:
            config["mailFor"] = mail_for
    return {"navigation": _pick(navigation.config, "paths", "scenes", "routes", "recoveries"),
            "setup": config, "cases": cases}


def _fingerprint(plan, start_hash):
    # 其余对象按键归一化，导航场景顺序决定前景优先级。
    order = list(plan["navigation"].get("scenes", {}))
    return _digest([start_hash, order, plan["navigation"], plan["setup"], plan["cases"]])


def _outcome(row, results):
    setup = row.get("setup", {})
    repairs = [{"case": source.get("name"), **_pick(repair, "code", "step", "from", "to")}
               for source in [setup, *results] for repair in source.get("repairs", [])]
    outcome = {"pass": row["pass"], "repairs": repairs}
    if not row["pass"]:
        failed = next((result for result in results if not result["pass"]), setup)
        diagnosis = failed.get("diagnosis") or row.get("diagnosis", {})
        outcome["failure"] = {"case": failed.get("name"), **_pick(diagnosis, "code", "phase", "step")}
    return outcome


def save_regression(directory, navigation, setup, batch, worker, row, results) -> dict:
    plan = _replay_plan(navigation, setup, batch, results)
    start_hash = _digest(_snapshot(worker))
    fingerprint = _fingerprint(plan, start_hash)
    path = directory / f"{fingerprint}.json"
    record = {"fingerprint": fingerprint, "restoreStart": worker.restore_start,
              "startHash": start_hash, **_outcome(row, results)}
    if path.exists():
        previous = json.loads(path.read_bytes())
        old = previous.get("regression", {}) if isinstance(previous, dict) else {}
        if old.get("fingerprint") != fingerprint or _fingerprint(previous, old["startHash"]) != fingerprint:
            raise ValueError(f"已有文件与回归计划不一致，未覆盖 {path}")
        if "firstFailure" in old:
            record["firstFailure"] = _pick(old["firstFailure"], "case", "code", "phase", "step")
        if record == old:
            return {"path": str(path), **record}
    if "failure" in record:
        record.setdefault("firstFailure", record["failure"])

    directory.mkdir(parents=True, exist_ok=True)
    temp = path.with_suffix(f".{uuid.uuid4().hex}.tmp")
    try:
        temp.write_text(json.dumps({**plan, "regression": record}, ensure_ascii=False, indent=2), encoding="utf-8")
        temp.replace(path)
    finally:
        temp.unlink(missing_ok=True)
    return {"path": str(path), **record}
