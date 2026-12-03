"""用一份初始编队在离线原生 Worker 上逐 tick 决策，并独立复放首个完美结算。"""
import argparse
import importlib
import json
import math
from pathlib import Path
import time

from verify_native import compile_request, replay_input, run_native


def save(path, obj):
    with path.open("x", encoding="utf-8") as stream:
        json.dump(obj, stream, ensure_ascii=False, indent=2, allow_nan=False)
        stream.write("\n")


def bounded(low, high):
    def parse(raw):
        value = int(raw)
        if not low <= value <= high:
            raise argparse.ArgumentTypeError(f"需要 {low} 到 {high} 之间的整数")
        return value
    return parse


def native_run(worker, dest, request, manifest, args, policy=None):
    payload = json.dumps(request, allow_nan=False, separators=(",", ":")).encode()
    experimental = request["stageId"] != replay_input.SUPPORTED_STAGE
    parsed = replay_input.parse_request(payload, experimental=experimental)
    result = run_native(worker, dest, payload, manifest, parsed, None, low_latency=args.low_latency,
                        replay_options={"tick_policy": policy, "capture_journal": True,
                                        "timeout": args.worker_seconds, "max_ticks": args.max_ticks})
    (dest / "request.json").write_bytes(payload)
    if result.get("status") != "completed":
        probe = dest / "probe/result.json"
        details = json.loads(probe.read_bytes()) if probe.is_file() else {}
        diagnostic = (details.get("nativeReport") or {}).get("details") or {}
        raise ValueError(f"{dest.name}: {result.get('error', result.get('status'))}. "
                         f"{str(diagnostic.get('error') or result.get('budget') or '')[:1500]}")
    return result


def action_key(op):
    return tuple(op[key] for key in ("op", "direction", "pos", "signiture"))


def replay_differences(gen, strict):
    fields = ("recordedLogs", "finishOutcome", "battleRank", "maxLifePoint", "completeProgress",
              "completeTime", "sceneProvenance")
    differences = [key for key in fields if gen.get(key) != strict.get(key)]
    if ({k: v for k, v in gen["outcome"].items() if k != "saveTime"}
            != {k: v for k, v in strict["outcome"].items() if k != "saveTime"}):
        differences.append("outcome")
    for key in ("gameAssemblySha256", "resourceIndexSha256", "resourceVersion"):
        if gen["provenance"][key] != strict["provenance"][key]:
            differences.append(key)
    for stream in ("important", "trivial"):
        for run in (gen, strict):
            start, end = run["rngStatesAtStart"][stream], run["rngStates"][stream]
            if (start["kind"] == "Torappu.LegacyRandom" and
                    (start["base"] != end["base"] or run["diagnostics"][stream + "BaseUnchanged"] is not True)):
                differences.append(stream + "InheritedBaseAdvanced")
        for phase in ("rngStatesAtStart", "rngStates"):
            a, b = gen[phase][stream], strict[phase][stream]
            # LegacyRandom overrides the draws. Its inherited base is initialized separately per process.
            part = "legacy" if a["kind"] == "Torappu.LegacyRandom" else "base"
            if a["kind"] != b["kind"] or a[part] != b.get(part):
                differences.append(f"{phase}.{stream}")
    if gen["diagnostics"]["nativeTicks"] != strict["diagnostics"]["nativeTicks"] or "tickPolicy" in strict:
        differences.append("strict-driver-or-ticks")
    return differences


def solve(args, dest, manifest):
    scenario = json.loads(args.input.read_bytes())
    allowed = {"stageId", "levelId", "squad", "seed", "expectedEnemies", "runeList"}
    if not isinstance(scenario, dict) or set(scenario) - allowed:
        raise ValueError("题面仅接收关卡、编队、种子、刷怪总数与可选符文")
    request = json.loads(compile_request({**scenario, "actions": []}))
    limits = {"tickUs": args.tick_us, "work": args.tick_work, "decisions": args.decisions, "actions": args.actions}
    summary = {"stage": scenario["stageId"], "seed": scenario["seed"], "limits": limits,
               "maxTicksPerBattle": args.max_ticks, "workerSecondsPerBattle": args.worker_seconds}
    save(dest / "scenario.json", scenario)
    save(dest / "budget.json", summary)
    started = time.monotonic()
    gen = native_run(args.worker, dest / "generation", request, manifest, args, limits)
    summary["generationSeconds"] = round(time.monotonic()-started, 3)
    policy, logs = gen["tickPolicy"], gen["recordedLogs"]
    summary.update(policy=policy, actualOperations=len(logs), provenance=gen["provenance"],
                   outcome=gen["outcome"], battleRank=gen["battleRank"], maxLife=gen["maxLifePoint"])
    if policy["errors"]:
        return {**summary, "status": "unscored-policy-error"}
    tickets = policy["submitted"]
    if any(ticket["sequence"] != i or ticket["receiptTick"] != ticket["decisionTick"] + 1
           for i, ticket in enumerate(tickets, 1)):
        return {**summary, "status": "unscored-ticket-mismatch"}
    accepted = [ticket for ticket in tickets if ticket["accepted"]]
    summary["nativeDeclines"] = len(tickets) - len(accepted)
    if len(accepted) != len(logs):
        return {**summary, "status": "unscored-journal-mismatch"}
    delta = gen["diagnostics"]["fixedDeltaTime"]
    actions = []
    for seq, (decision, op) in enumerate(zip(accepted, logs), 1):
        tick = round(op["timestamp"] / delta)
        if (action_key(decision["proposal"]) != action_key(op)
                or not decision["decisionTick"] <= tick <= decision["decisionTick"] + 1
                or abs(tick * delta - op["timestamp"]) > .001 or op.get("extraInfo") is not None):
            return {**summary, "status": "unscored-journal-mismatch"}
        actions.append({"sequence": seq, "proposalSequence": decision["sequence"], "decisionTick": decision["decisionTick"], "actualTick": tick, **op})
    save(dest / "actions.json", actions)
    outcome = gen["outcome"]
    perfect = (outcome["gameResult"] == 1 and outcome["remainingLifePoint"] == gen["maxLifePoint"]
               and outcome["missedEnemiesCnt"] == 0 and gen["battleRank"] == gen["finishOutcome"]["completeState"] == 3
               and gen["completeProgress"] == 1 and outcome["killedEnemiesCnt"] == scenario["expectedEnemies"])
    if not perfect:
        return {**summary, "status": "settled-no-perfect"}
    request["journal"]["metadata"]["standardPlayTime"] = math.ceil(gen["completeTime"])
    request["journal"]["logs"] = [{k: op[k] for k in ("timestamp", "op", "direction", "pos", "signiture")} for op in logs]
    strict = native_run(args.worker, dest / "strict", request, manifest, args)
    differences = replay_differences(gen, strict)
    return {**summary, "status": "unscored-replay-mismatch" if differences else "verified-perfect",
            "differences": differences, "strictProvenance": strict["provenance"],
            "verifiedSeconds": round(time.monotonic()-started, 3)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--worker", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--low-latency", action="store_true")
    parser.add_argument("--tick-us", type=bounded(1, 30000), default=4000)
    parser.add_argument("--tick-work", type=bounded(1, 4096), default=512)
    parser.add_argument("--decisions", type=bounded(0, 108000), default=18000)
    parser.add_argument("--actions", type=bounded(0, 1024), default=128)
    parser.add_argument("--max-ticks", type=bounded(4, 18000), default=18000)
    parser.add_argument("--worker-seconds", type=bounded(10, 120), default=120)
    args = parser.parse_args()
    runner = importlib.import_module("simulate-replay")
    dest = args.output.absolute()
    try:
        runner._no_reparse(dest)
        runner._no_reparse(args.worker.absolute())
        args.worker = args.worker.resolve(strict=True)
        manifest, installed = runner._stage(args.worker)
        dest = dest.resolve()
        if any(dest == root or root in dest.parents or dest in root.parents for root in (args.worker, installed)):
            raise ValueError("输出目录必须与 Worker 及安装目录分开")
        dest.mkdir(parents=True, exist_ok=False)
    except (OSError, ValueError) as error:
        parser.exit(2, f"{error}\n")
    try:
        summary = solve(args, dest, manifest)
    except (ValueError, OSError, KeyError, TypeError) as error:
        summary = {"status": "unscored", "error": str(error)}
    save(dest / "summary.json", summary)
    print(json.dumps({"status": summary["status"], "report": str(dest / "summary.json"),
                      **({"error": summary["error"]} if "error" in summary else {})}, ensure_ascii=True))
    return {"verified-perfect": 0, "settled-no-perfect": 1}.get(summary["status"], 2)


if __name__ == "__main__":
    raise SystemExit(main())
