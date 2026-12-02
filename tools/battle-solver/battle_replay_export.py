"""将求解器的原生复放证据导出为可离线导入的 battleReplay 字段。"""

import argparse
import base64
from datetime import datetime, timezone
import hashlib
import io
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from verify_native import compile_request, evicted_summon


def _recorded_logs(solution, request, generation):
    journal = request["journal"]
    original = json.loads((generation / "request.json").read_bytes())
    if (any(original[key] != request[key] for key in ("stageId", "levelId", "randomSeed"))
            or any(original["journal"][key] != journal[key] for key in ("squad", "runeList"))):
        raise ValueError("候选生成记录与严格复放的关卡、种子或编队不一致")

    records = json.loads((generation / "solver-feedback.json").read_bytes())["logs"]
    actors = {(1 << 31) | member["charInstId"]: member["charId"] for member in journal["squad"]}
    commands = journal["logs"]
    records_in_plan = []
    for index, record in enumerate(records):
        offset = len(records_in_plan)
        if solution.get("maxActions") == offset or (solution.get("maxSeconds") is not None
                                                     and record["timestamp"] > solution["maxSeconds"]):
            break
        if evicted_summon(records, index, actors):
            if offset >= len(commands) or any(record.get(k) != v for k, v in commands[offset].items()):
                continue
        records_in_plan.append(record)
    if len(records_in_plan) != len(commands):
        raise ValueError("原生 Journal 的玩家操作数与严格复放不一致")
    for index, (record, command) in enumerate(zip(records_in_plan, commands), 1):
        if (any(record.get(key) != value for key, value in command.items())
                or record.get("extraInfo") != command.get("extraInfo")):
            raise ValueError(f"第 {index} 条原生操作与严格复放不一致")
    return records_in_plan


def build_battle_replay(solution: dict, proof_dir: Path) -> str:
    """返回标准 Base64 ZIP。proof_dir 是 solution 中入选候选的证据目录。"""
    native = solution.get("native") or {}
    if (solution.get("status") != "verified" or native.get("status") != "verified"
            or native.get("strictReplayRequired") or not native.get("won")):
        raise ValueError("导出 BattleReplay 需要已由原生复放确认通关的解答")

    proof_dir = Path(proof_dir)
    strict = proof_dir / "strict" if native.get("strictReplayed") else proof_dir
    request_bytes = (strict / "request.json").read_bytes()
    output_bytes = (strict / "native-result.json").read_bytes()
    result = json.loads((strict / "result.json").read_bytes())
    provenance = result["provenance"]
    if (provenance != native.get("provenance")
            or provenance.get("requestSha256") != hashlib.sha256(request_bytes).hexdigest()
            or provenance.get("nativeOutputSha256") != hashlib.sha256(output_bytes).hexdigest()):
        raise ValueError("原生请求或结果的 SHA-256 与求解证据不一致")
    request, output = json.loads(request_bytes), json.loads(output_bytes)
    if (result.get("status") != "completed" or result.get("battleStatsProduced") is not True
            or output.get("source") != "native-il2cpp" or output.get("completed") is not True
            or output["diagnostics"].get("pendingLogs") != 0 or output["diagnostics"].get("retryLogs") != 0
            or "nativeAutoDeploy" in output or output["outcome"].get("gameResult") != 1):
        raise ValueError("所选证据缺少完整执行所有操作的原生通关结果")

    # The worker resolves the canonical case of the level path before compiling.
    if (solution["levelId"].casefold() != request["levelId"].casefold()
            or solution["stageId"] != request["stageId"]):
        raise ValueError("解答与严格复放的关卡不一致")
    compiled = json.loads(compile_request({**solution, "levelId": request["levelId"]}))
    if any(request[key] != compiled[key] for key in ("stageId", "levelId", "randomSeed", "players", "journal")):
        raise ValueError("解答的种子、编队或操作与严格复放输入不一致")

    journal = request["journal"]
    if native.get("strictReplayed"):
        journal["logs"] = _recorded_logs(solution, request, proof_dir / "generation")

    # AchieveJournal is serialized with request settings (Unix seconds). The
    # compressed BattleLog uses Json.NET DateTime text and a Unix-string header.
    metadata = output["outcome"].copy()
    for key in ("remainingCost", "remainingLifePoint", "killedEnemiesCnt", "missedEnemiesCnt",
                "validKilledEnemiesCnt"):
        if type(metadata.get(key)) is not int:
            raise ValueError(f"原生结算缺少有效的 {key}")
    if (type(metadata.get("standardPlayTime")) not in (int, float)
            or not 0 < metadata["standardPlayTime"] <= 3600):
        raise ValueError("原生结算缺少有效的游戏内时长")
    for key in ("stageId", "levelId"):
        if output[key] != request[key] or metadata[key] not in (None, request[key]):
            raise ValueError(f"原生结算的 {key} 与严格复放输入不一致")
        metadata[key] = request[key]
    seconds = metadata["saveTime"]
    if type(seconds) is not int or seconds <= 0:
        raise ValueError("原生结算缺少有效的保存时间")
    metadata["saveTime"] = datetime.fromtimestamp(seconds, timezone.utc).isoformat().replace("+00:00", "Z")
    journal["metadata"] = metadata

    header = request.get("replayHeader", {})
    if request["stageId"].startswith("camp_") and "campaignOnlyVersion" not in header:
        raise ValueError("剿灭录像缺少原始 campaignOnlyVersion")
    replay = {"campaignOnlyVersion": header.get("campaignOnlyVersion", 0),
              "timestamp": header.get("timestamp", str(seconds)), "journal": journal}
    if header.get("battleMeta") is not None:
        replay["battleMeta"] = header["battleMeta"]
    payload = json.dumps(replay, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode("utf-8")
    buf = io.BytesIO()
    with ZipFile(buf, "w") as archive:
        entry = ZipInfo("default_entry")
        entry.create_system = 0
        archive.writestr(entry, payload, compress_type=ZIP_DEFLATED)
    return base64.b64encode(buf.getvalue()).decode("ascii")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("proof_dir", type=Path, help="入选候选的证据目录，例如 0002")
    parser.add_argument("--solution", type=Path, help="默认读取候选上级目录中的 solution.json")
    parser.add_argument("--out", type=Path, required=True, help="输出 .b64 文件")
    args = parser.parse_args()
    try:
        solution = json.loads((args.solution or args.proof_dir.parent / "solution.json").read_bytes())
        replay = build_battle_replay(solution, args.proof_dir)
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(replay, encoding="ascii")
    except (ValueError, OSError, KeyError, TypeError, OverflowError) as exc:
        parser.exit(2, f"BattleReplay 导出失败：{exc}\n")


if __name__ == "__main__":
    main()
