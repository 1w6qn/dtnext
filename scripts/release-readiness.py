"""用人工留痕判断桌面包是否满足稳定候选门禁；只读 UTF-8 标准输入。"""

import argparse
import json
import re
import statistics
import sys
from typing import NamedTuple, Optional, Tuple


class Case(NamedTuple):
    name: str
    environment: Optional[str]
    steps: dict


class Package(NamedTuple):
    version: Tuple[int, ...]
    sha256: str


class Attempt(NamedTuple):
    record: dict
    baseline: Optional[Package]
    evidence: str
    problem: Optional[str]
    recovered: bool

    @property
    def passed(self):
        return self.problem is None

    def can_replace(self, previous):
        keys = ("case", "input", "environment", "mode")
        return (not previous.passed
                and all(previous.record[key] == self.record[key] for key in keys)
                and previous.baseline == self.baseline)


# 预期结果固定，不能用只在某个执行记录里降低的标准换取通过。
CASES = {
    "cold": Case("冷机", "clean-win-x64", {
        "verify-source": "在无开发环境的全新 Windows x64 中确认包来源、摘要与发布者",
        "extract": "完整解压正式桌面候选包",
        "double-click": "双击包内原生入口，确实显示可操作的 GUI",
        "start-play": "按 GUI 入口使用隔离普通测试档进入可操控局面",
        "recover": "从可控可逆的错误返回，再按正常入口继续，无数据损失",
        "exit": "正常退出游戏和桌面，测试档可重新打开",
    }),
    "upgrade": Case("旧版升级与回退", "upgrade-win-x64", {
        "backup-old": "在独立旧版环境识别版本并留存可读原档及配置副本",
        "verify-source": "确认同类型新版候选包来源、摘要与发布者",
        "upgrade": "按桌面升级入口切换并看到候选版本",
        "open-old": "用新版打开旧档，比对原进度与配置",
        "restore-copy": "将旧备份恢复到独立槽，并核对内容与原档隔离",
        "roll-back": "按回退入口恢复旧程序并启动",
        "verify-old": "旧版再次载入升级前保留的档，核对内容与设置",
    }),
    "first-play": Case("第一次开玩", None, {
        "double-click": "双击候选包入口，桌面可操作",
        "choose-save": "从首页正常选择隔离普通测试档",
        "start-play": "由正常入口进入可操控关卡",
    }),
    "resume": Case("断线续局", None, {
        "start-session": "进入支持续局的关卡或活动，记下脱敏检查点",
        "disconnect": "在隔离环境造成一次可控断开，看到真实状态",
        "resume": "由续局入口回到原局，不误新建或结算",
        "verify-position": "对上原关卡及应保留的进度并继续操作",
    }),
    "shift": Case("换一班", None, {
        "open-base": "从所选测试档打开基建班表",
        "preview": "更换一班并核对人员、时间及冲突预览",
        "apply": "明确确认后只有预期班次改变",
        "read-back": "重开后读回相同班表，原无关房间不变",
    }),
    "replay": Case("找回放", None, {
        "find-replay": "从所选测试档找到目标回放",
        "play": "打开已知来源的实际录像，确认可播放",
        "seek": "使用时间轴跳到已知事件，画面位置正确",
    }),
    "restore": Case("恢复原档", None, {
        "create-backup": "留存一份可读备份和原档基准",
        "change-copy": "只对另一测试副本做可识别改动",
        "preview": "预览选择的备份与目标槽，确认不会覆盖原档",
        "restore": "恢复到新槽；重开后内容与备份相符，原档未变",
    }),
}
ENVIRONMENTS = {"clean-win-x64", "upgrade-win-x64", "win-x64"}
VERSION = re.compile(r"v?(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})")
DIGEST = re.compile(r"[0-9a-fA-F]{64}")
ALIAS = re.compile(r"[a-z][a-z0-9-]{0,31}")
PRIVATE = re.compile(r"[/\\:@]|[0-9]{6,}|[\r\n]|[^\S ]|[^\u0020-\u007e\u00a0-\ufffd]")
RECORD_KEYS = {
    "id", "case", "input", "session", "environment", "profile", "mode",
    "version", "sha256", "seconds", "misclicks", "evidence", "steps",
}
MAX_INPUT = 1024 * 1024


class Invalid(ValueError):
    pass


def check(ok, message):
    if not ok:
        raise Invalid(message)


def object_shape(value, required, optional=frozenset()):
    check(type(value) is dict and required <= value.keys() <= required | optional,
          "记录字段缺失或含未定义字段")
    return value


def bounded_int(value, lower, upper, field):
    check(type(value) is int and lower <= value <= upper, f"{field} 必须是 {lower} 至 {upper} 的整数")


def match(value, pattern, field):
    found = pattern.fullmatch(value) if type(value) is str else None
    check(found, f"{field} 格式不正确")
    return found


def version(value):
    return tuple(int(x) for x in match(value, VERSION, "version").groups())


def digest(value):
    return match(value, DIGEST, "SHA-256")[0].lower()


def note(value):
    check(type(value) is str and value == value.strip() and 1 <= len(value) <= 160
          and value.isprintable() and not PRIVATE.search(value),
          "预期外观察或证据摘要须为 1–160 字脱敏短句，不填路径、链接或长编号")


def unique_pairs(pairs):
    result = {}
    for name, value in pairs:
        check(name not in result, "JSON 有重复字段")
        result[name] = value
    return result


def reject_constant(_):
    raise Invalid("JSON 含非有限数值")


def upgrade_baseline(record, target):
    if record["case"] != "upgrade":
        check("baseline" not in record, "仅升级记录填写旧包")
        return None
    base = object_shape(record.get("baseline"), {"version", "sha256"})
    old_version = version(base["version"])
    message = "升级基线必须是更旧且不同的包"
    check(old_version < target.version, message)
    old_digest = digest(base["sha256"])
    check(old_digest != target.sha256, message)
    return Package(old_version, old_digest)


def validate_evidence(record):
    evidence = object_shape(record["evidence"], {"source", "sha256", "summary"})
    sources = ("native-ui",) if record["mode"] == "actual" else ("fixture", "static-audit")
    check(evidence["source"] in sources, "来源与真实／模拟分类不符")
    fingerprint = digest(evidence["sha256"])
    note(evidence["summary"])
    return fingerprint


def validate_steps(steps, case):
    name, expected = case.name, case.steps
    check(type(steps) is list and 0 < len(steps) <= len(expected), f"{name}：步骤须从头按顺序记录")
    first_problem = None
    recovered = False
    for step, action in zip(steps, expected):
        step = object_shape(step, {"action", "outcome", "observed"})
        check(step["action"] == action, f"{name}：应记录 {action}")
        check(step["outcome"] in ("ok", "failed", "recovered"), f"{name}：无法识别步骤结果")
        note(step["observed"])
        if step["outcome"] != "ok" and first_problem is None:
            first_problem = action
        recovered |= step["outcome"] == "recovered"
    if first_problem is None and len(steps) < len(expected):
        first_problem = tuple(expected)[len(steps)]
    return first_problem, recovered


def validate_record(record, target):
    r = object_shape(record, RECORD_KEYS, {"baseline", "retest_of"})
    for field in ("id", "case", "input", "session"):
        match(r[field], ALIAS, field)
    key = r["case"]
    check(key in CASES, "未知验收路线")
    case = CASES[key]
    name = case.name
    check(Package(version(r["version"]), digest(r["sha256"])) == target,
          f"{name}：记录与待验候选包版本或摘要不同")
    check(type(r["environment"]) is str and r["environment"] in ENVIRONMENTS
          and (case.environment is None or r["environment"] == case.environment), f"{name}：环境不符")
    check(r["profile"] == "ordinary" and r["mode"] in ("actual", "simulated"),
          f"{name}：须为隔离普通测试档并标明真实或模拟")
    baseline = upgrade_baseline(r, target)
    if "retest_of" in r:
        match(r["retest_of"], ALIAS, "retest_of")
    bounded_int(r["seconds"], 1, 43200, "seconds")
    bounded_int(r["misclicks"], 0, 999, "misclicks")

    fingerprint = validate_evidence(r)
    problem, recovered = validate_steps(r["steps"], case)
    check(fingerprint != target.sha256 and (baseline is None or fingerprint != baseline.sha256),
          "证据摘要不能使用发行包摘要")
    return Attempt(r, baseline, fingerprint, problem, recovered)


def validate(data, target):
    root = object_shape(data, {"schema", "attempts"})
    check(type(root["schema"]) is int and root["schema"] == 1, "不支持的记录格式版本")
    records = root["attempts"]
    check(type(records) is list and len(records) <= 300, "最多记录 300 次尝试")
    by_id, evidence, replaced, sessions = {}, set(), set(), {}
    for r in records:
        attempt = validate_record(r, target)
        key = r["case"]
        check(r["id"] not in by_id, f"{key}：重复尝试编号")
        check(attempt.evidence not in evidence, f"{key}：重复证据 SHA-256，不得重计同一观察")
        evidence.add(attempt.evidence)
        if r["mode"] == "actual":
            old_env = sessions.setdefault(r["session"], r["environment"])
            check(old_env == r["environment"], "一个真实会话不得同时代表多个测试环境")
        if previous := r.get("retest_of"):
            check(previous in by_id and previous not in replaced, f"{key}：复验引用须指向未复验的前序记录")
            check(attempt.can_replace(by_id[previous]),
                  f"{key}：复验必须对照同一输入、环境与升级基线下的失败，模拟不能清除真实阻断")
            replaced.add(previous)
        by_id[r["id"]] = attempt
    return by_id, replaced


def report_case(key, case, samples, replaced):
    passes = [attempt.record for attempt in samples if attempt.passed]
    failures = [attempt for attempt in samples
                if not attempt.passed and attempt.record["id"] not in replaced]
    if failures:
        first = failures[0]
        issue = case.steps[first.problem]
        recovery = "曾恢复，" if first.recovered else ""
        status = (f"阻断 {len(failures)} 次｜{first.record['id']}，{issue}｜"
                  f"{recovery}按 --steps {key} 重走并填写 retest_of")
    elif not passes:
        status = f"缺真实记录｜入口：{next(iter(case.steps.values()))}（--steps {key}）"
    else:
        status = "合格"

    timing = f"{statistics.median(r['seconds'] for r in passes):g}秒" if passes else "—"
    errors = sum(attempt.record["misclicks"] for attempt in samples)
    recoveries = sum(attempt.recovered for attempt in samples)
    print(f"{case.name}：{len(passes)}/{len(samples)}｜通过用时中位 {timing}｜误触 {errors}｜恢复 {recoveries}｜{status}")
    return bool(failures) or not passes


def report(by_id, replaced, target):
    ver, sha = target
    actual = [entry for entry in by_id.values() if entry.record["mode"] == "actual"]
    print(f"DTNext v{'.'.join(map(str, ver))} | Windows x64 桌面完整版 | SHA-256 {sha}")
    passed = sum(attempt.passed for attempt in actual)
    rate = f"{passed}/{len(actual)}（{passed / len(actual):.0%}）" if actual else "无"
    print(f"真实完成率 {rate}；模拟 {len(by_id) - len(actual)} 次，均不计入。")
    blocked = False
    # 复验只清除对应阻断，原尝试仍计入完成率、误触和恢复次数。
    for key, case in CASES.items():
        samples = [attempt for attempt in actual if attempt.record["case"] == key]
        blocked |= report_case(key, case, samples, replaced)
    print("不可标稳定：缺少真实验收或仍有阻断。" if blocked else "人工验收记录合格；可进入发布人复核，不代表已发布。")
    return int(blocked)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", help="待放行的项目版本 vX.Y.Z")
    parser.add_argument("--sha256", help="独立核对后的正式 Windows x64 桌面完整版外层 ZIP 摘要")
    parser.add_argument("--steps", choices=CASES, help="列出指定手工路线的动作编号及预期；不执行动作")
    args = parser.parse_args()
    if args.steps:
        if args.version or args.sha256:
            parser.error("--steps 不与候选参数同时使用")
        print("\n".join(f"{key}: {expected}" for key, expected in CASES[args.steps].steps.items()))
        return 0
    if args.version is None or args.sha256 is None:
        parser.error("需要 --version 和 --sha256，并从标准输入提供 JSON")
    try:
        target = Package(version(args.version), digest(args.sha256))
        raw = sys.stdin.buffer.read(MAX_INPUT + 1)
        check(len(raw) <= MAX_INPUT, "记录文件超过 1 MiB")
        data = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=unique_pairs,
                          parse_constant=reject_constant)
        return report(*validate(data, target), target)
    except Invalid as error:
        print(f"不可标稳定：{error}", file=sys.stderr)
    except (OSError, UnicodeError, ValueError, RecursionError):
        print("不可标稳定：输入须是有效的 UTF-8 JSON 记录", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
