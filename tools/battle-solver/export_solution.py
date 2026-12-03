"""把一份求解结果导出为中文操作序列、MAA 作业或 BattleReplay。"""

import argparse
import json
import math
import sys
import tempfile
from pathlib import Path

from battle_replay_export import build_battle_replay
from maa_export import DEPLOY_ACTIONS, STAGE_CARD_NAMES, automatic_retreat_notice, render_maa, require_maa_retreats


FORMATS = {"text": "operations.txt", "maa": "maa.json", "battlereplay": "battleReplay.b64"}
STATUS = {
    "verified": "原生复验通关", "predicted": "模拟预测通关", "candidate": "待验证候选",
    "not-found": "未达到求解目标", "unverified": "原生验证未完成",
}
DIRECTIONS = {"up": "上", "right": "右", "down": "下", "left": "左"}


def read(path):
    return json.loads(path.read_bytes())


def timeline(solution):
    actions = solution["actions"]
    native = solution.get("native") or {}
    resolved = native.get("resolvedActions")
    if resolved is not None and (len(actions) != len(resolved) or any(
        any(action.get(key) != value for key, value in source.items())
        for action, source in zip(actions, resolved)
    )):
        raise ValueError("操作序列与原生执行记录不一致")
    previous = 0
    for step, action in enumerate(actions, 1):
        at = action["at"]
        if type(at) not in (int, float) or not math.isfinite(at) or at < previous:
            raise ValueError(f"第 {step} 步的游戏内时间无效")
        kind = action["type"]
        if not action.get("charId") or kind not in DEPLOY_ACTIONS | {"skill", "retreat", "tokenRetreat"}:
            raise ValueError(f"第 {step} 步的操作或目标无效")
        if kind == "stageDeploy" and (
            type(action.get("uniqueId")) is not int or not 0 <= action["uniqueId"] < (1 << 31)
        ):
            raise ValueError(f"第 {step} 步的关卡部署卡身份无效")
        if kind in DEPLOY_ACTIONS | {"tokenRetreat"} and any(
            type(action.get(k)) is not int or action[k] < 0 for k in ("row", "col")
        ):
            raise ValueError(f"第 {step} 步缺少有效的格子坐标")
        if kind in DEPLOY_ACTIONS and action.get("direction") not in DIRECTIONS:
            raise ValueError(f"第 {step} 步缺少有效的部署朝向")
        previous = at
    return actions


def character_rows(solution, actions, characters, forms):
    names = {}
    if characters:
        names.update(read(characters))
    if forms:
        names.update(read(forms)["patchChars"])
    for member in solution["squad"]:
        key = member.get("tmplId") or member["charId"]
        row = names.setdefault(key, {})
        for field in ("name", "profession"):
            if member.get(field):
                row.setdefault(field, member[field])
    for action in actions:
        if action.get("name"):
            names.setdefault(action["charId"], {}).setdefault("name", action["name"])
    return names


def map_height(solution, levels):
    height = solution.get("mapHeight")
    if levels:
        level_id = solution["levelId"]
        parts = level_id.split("/")
        if any(not part or part in (".", "..") or "\\" in part or ":" in part for part in parts):
            raise ValueError(f"无效的 levelId {level_id!r}")
        relative = f"{level_id}.json"
        flat = relative.lower().replace("/", "__")
        if levels.is_dir():
            candidates = [levels / relative, levels / relative.lower(), levels / flat]
            levels = next((path for path in candidates if path.is_file()), None)
        if not levels or levels.name.casefold() not in (Path(relative).name.casefold(), flat.casefold()):
            raise ValueError(f"--levels 中找不到 {level_id} 对应的地图")
        level = read(levels)
        if level.get("levelId") and level["levelId"].casefold() != level_id.casefold():
            raise ValueError("--levels 的关卡与求解结果不一致")
        rows = level["mapData"]["map"]
        if not isinstance(rows, list) or not rows or not all(isinstance(row, list) and row for row in rows):
            raise ValueError("关卡中缺少有效的地图")
        if height is not None and height != len(rows):
            raise ValueError("求解结果的地图高度与 LevelData 不一致")
        height = len(rows)
    if type(height) is not int or height <= 0:
        raise ValueError("旧版结果缺少地图高度，请用 --levels 指定对应关卡的 LevelData")
    return height


def candidate_proof(solution, source, override):
    if override is not None:
        return override
    candidates = []
    number = solution.get("candidate")
    if type(number) is int and number >= 0:
        dirname = f"{number:04d}"
        if source:
            candidates.append(source.parent / dirname)
        if solution.get("nativeOutput"):
            candidates.append(Path(solution["nativeOutput"]) / dirname)
    native = solution.get("native") or {}
    if native.get("report"):
        directory = Path(native["report"]).parent
        candidates.append(directory.parent if directory.name == "strict" else directory)
    for path in candidates:
        if (path / "strict" / "result.json").is_file() or (path / "result.json").is_file():
            return path
    raise ValueError("找不到入选候选的原生证据，请用 --proof-dir 指定候选目录")


def readable(solution, actions, names):
    native = solution.get("native") or {}
    lines = [
        f"{solution.get('code') or solution['stageId']}　{solution.get('stageName', '')}".rstrip(),
        f"{STATUS[solution['status']]}　关卡 {solution['stageId']}　种子 {solution['seed']}",
    ]
    if native.get("battleRank") is not None:
        lines.append(f"{native['battleRank']} 星　生命 {native['remainingLife']}/{native['maxLife']}　"
                     f"击败敌人 {native['validKilledEnemies']}　漏敌 {native['missedEnemies']}　"
                     f"游戏内用时 {native['completeTime']:.3f} 秒")
    elif solution.get("prediction"):
        p = solution["prediction"]
        lines.append(f"模拟结算　生命 {p['remainingLife']}/{p['maxLife']}　击败敌人 {p['killed']}　漏敌 {p['leaked']}")
    if solution.get("matrixScore") is not None:
        lines += ["", f"全息作战矩阵 {solution['matrixScore']} 分　{solution['matrixSeason']}",
                  *solution["runeList"]]

    squad = {m["charId"]: m for m in solution["squad"]}
    lines += ["", f"编队（{len(squad)} 人）"]
    for member in squad.values():
        details = [member["name"], f"精英 {member['phase']} 等级 {member['level']}"]
        if member.get("skillIndex") is not None and member["skillIndex"] >= 0 and member.get("skillId"):
            label = member.get("skillName") or member.get("skillId", "")
            level = member["skillLevel"]
            mastery = f"专精 {level - 7}" if level > 7 else f"等级 {level}"
            details.append(f"技能 {member['skillIndex'] + 1}「{label}」{mastery}")
        if member.get("potentialRank") is not None:
            details.append(f"潜能 {member['potentialRank'] + 1}")
        if member.get("favorPercent") is not None:
            details.append(f"信赖 {member['favorPercent']}%")
        if member.get("uniequipId"):
            details.append(f"模组 {member['uniequipId']} 等级 {member['uniequipLevel']}")
        lines.append("　".join(details))

    notice = automatic_retreat_notice(solution)
    heading = "原生复放中的玩家操作" if notice else "操作"
    lines += ["", f"{heading}（{len(actions)} 步）"]
    if notice:
        lines.append(f"{notice}直接照此手动操作会漏步，请使用包含主动撤退的复验方案。")
    lines.append("开局为 0 秒。格子按（行, 列）计，左下角为（0, 0）。")
    for index, action in enumerate(actions, 1):
        kind, char_id = action["type"], action["charId"]
        actor = squad.get(char_id, {})
        name = (action.get("name") or actor.get("name") or names.get(char_id, {}).get("name")
                or STAGE_CARD_NAMES.get(char_id) or char_id)
        pos = f"（{action['row']}, {action['col']}）" if "row" in action and "col" in action else ""
        if kind in ("tokenDeploy", "tokenRetreat"):
            owner = action["ownerCharId"]
            name = f"{squad.get(owner, {}).get('name', owner)}的召唤物「{name}」"
        if kind in DEPLOY_ACTIONS:
            description = f"部署{name}到{pos}，朝{DIRECTIONS[action['direction']]}"
        elif kind == "skill":
            label = action.get("skillName") or actor.get("skillName")
            description = f"{name}{pos} 开启" + (f"「{label}」" if label else "技能")
        else:
            description = f"撤退{name}{pos}"
        lines.append(f"{index:>3}. {action['at']:>8.3f} 秒　{description}")
    return "\n".join(lines) + "\n"


def export(args):
    source = None
    if args.solution == "-":
        solution = json.load(sys.stdin.buffer)
    else:
        source = Path(args.solution)
        if source.is_dir():
            source /= "solution.json"
        solution = read(source)
    selected = {item.strip().lower() for group in args.formats or [",".join(FORMATS)] for item in group.split(",")}
    if not selected <= FORMATS.keys():
        raise ValueError("可选格式为 text、maa、battleReplay")
    if args.out.exists():
        raise ValueError(f"输出目录已经存在，请指定新目录：{args.out}")
    actions = timeline(solution)
    if "maa" in selected:
        # Historic plans can also lack map dimensions. Report the missing commands first.
        require_maa_retreats(solution)
    names = character_rows(solution, actions, args.characters, args.forms)
    files = {}
    if "text" in selected:
        files[FORMATS["text"]] = readable(solution, actions, names).encode("utf-8")
    if "maa" in selected:
        doc = render_maa(solution, actions, names, map_height(solution, args.levels))
        doc["doc"]["details"] = STATUS[solution["status"]] + "（求解器）\n" + doc["doc"]["details"]
        files[FORMATS["maa"]] = (json.dumps(doc, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode("utf-8")
    if "battlereplay" in selected:
        if solution.get("status") != "verified":
            raise ValueError("BattleReplay 需要原生通关证据；候选方案可用 --format text,maa 导出")
        proof = candidate_proof(solution, source, args.proof_dir)
        files[FORMATS["battlereplay"]] = build_battle_replay(solution, proof).encode("ascii")
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.out.parent) as staging:
        bundle = Path(staging) / "export"
        bundle.mkdir()
        for filename, data in files.items():
            (bundle / filename).write_bytes(data)
        bundle.rename(args.out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("solution", help="solution.json 或其所在目录，用 - 从标准输入读取")
    parser.add_argument("--out", required=True, type=Path, help="新建的输出目录")
    parser.add_argument("--format", dest="formats", action="append", help="text、maa、battleReplay，可用逗号分隔，默认全部")
    parser.add_argument("--levels", type=Path, help="旧版结果所需的关卡 JSON 或 LevelData 目录")
    parser.add_argument("--characters", type=Path, help="为旧版结果补充召唤物名称和职业的 character_table.json")
    parser.add_argument("--forms", type=Path, help="为旧版升变干员补充职业的 char_patch_table.json")
    parser.add_argument("--proof-dir", type=Path, help="手动指定入选候选的原生证据目录，如 0002")
    args = parser.parse_args()
    try:
        export(args)
    except (ValueError, TypeError, KeyError, OSError, OverflowError) as error:
        parser.exit(2, f"导出失败：{error}\n")


if __name__ == "__main__":
    main()
