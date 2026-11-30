"""Evaluate fixed Regulation waves without inventing combat results."""
import argparse
from contextlib import contextmanager
import hashlib
import json
from pathlib import Path
import subprocess

from train import digest, write_once

COMMIT = "6f63c14e27b847ef74b53b00fe51fc322b3cd7ff"
LEVELS = (
    "568ff720be5eee4b78288bda664faa3058794676adcea91b1dc8b6b90fe31348",
    "a84c2cc0bb23766600ed98b9fa02b94c34d636cd9261c10f4fa0411dbd43d4a2",
    "4d146f8f481e6cdf0d9a87b0a03bedd8635ef21a6475e184ba320e97942e8f9b",
)


def source_receipts(directory):
    receipts = []
    for round_no, expected in enumerate(LEVELS, 1):
        name = f"level_act3autochess_{round_no:02}.json"
        actual = digest(directory / name)
        if actual != expected:
            raise ValueError(f"source checksum mismatch: {name}")
        receipts.append({"name": name, "sha256": actual})
    return receipts


@contextmanager
def connect(binary, package, directory):
    args = [str(binary.resolve()), "--package", str(package.resolve()),
            "--wave-dir", str(directory.resolve())]
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8", bufsize=1) as process:
        try:
            def call(op, **args):
                line = json.dumps({"op": op, **args})
                if len(line.encode("utf-8")) > 4096:
                    raise ValueError("wave request exceeds the environment limit")
                process.stdin.write(line + "\n")
                process.stdin.flush()
                reply = process.stdout.readline()
                if not reply:
                    raise RuntimeError(f"environment closed (exit={process.poll()})")
                value = json.loads(reply)
                if not value["ok"]:
                    raise RuntimeError(value["error"])
                return value["value"]

            spec = call("describe")
            if (spec["schema"] != "dtnext-stronghold-wave-replay-v1"
                    or spec["expectedSourceCommit"] != COMMIT
                    or spec["spawnCounts"] != [6, 15, 22]
                    or spec["requiresBattleOutcomes"] is not True
                    or spec["battleSimulated"] is not False):
                raise RuntimeError("unexpected wave replay specification")
            yield call, spec
        finally:
            if not process.stdin.closed:
                process.stdin.close()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def enter_battle(call, state):
    action = next(i for i, row in enumerate(state["actions"]) if row["kind"] == "end_round")
    following = call("step", action=action)
    if following["phase"] != "battle" or following["actions"] or following["reward"] != 0:
        raise RuntimeError("environment did not enter battle")
    return following


def no_defense(call, seed):
    state = call("reset", seed=seed)
    wave_evidence = []
    while not state["done"]:
        battle = enter_battle(call, state)
        if battle["roster"] or battle["equipment"]:
            raise RuntimeError("no-defense control must have an empty roster")
        wave_evidence.append({"round": battle["round"], "spawns": battle["spawns"], "routes": battle["routes"]})
        state = call("reportBattle", battleKey=battle["battleKey"], defeated=[],
                     escaped=[enemy["id"] for enemy in battle["spawns"]])
    return state, wave_evidence


def replay(call, trace):
    state = call("reset", seed=trace["seed"])
    wave_evidence = []
    for row in trace["rounds"]:
        if state["done"] or state["round"] != row["round"]:
            raise ValueError("trace round is incomplete or out of order")
        for action in row["preparationActions"]:
            if type(action) is not int or not 0 <= action < len(state["actions"]):
                raise ValueError("trace contains an invalid preparation action")
            if state["actions"][action]["kind"] == "end_round":
                raise ValueError("end_round is implicit in a replay")
            state = call("step", action=action)
        battle = enter_battle(call, state)
        if row["battleKey"] != battle["battleKey"]:
            raise ValueError("trace belongs to a different seed or action history")
        wave_evidence.append({"round": battle["round"], "spawns": battle["spawns"], "routes": battle["routes"]})
        state = call("reportBattle", battleKey=row["battleKey"],
                     defeated=row["defeated"], escaped=row["escaped"])
    if not state["done"]:
        raise ValueError("trace ended before terminal state")
    return state, wave_evidence


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--env", required=True, type=Path)
    parser.add_argument("--package", required=True, type=Path)
    parser.add_argument("--wave-dir", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--no-defense-seed", type=int)
    mode.add_argument("--trace", type=Path)
    args = parser.parse_args()

    receipts = source_receipts(args.wave_dir)
    trace_sha = None
    with connect(args.env, args.package, args.wave_dir) as (call, spec):
        if args.trace:
            raw = args.trace.read_bytes()
            trace_sha = hashlib.sha256(raw).hexdigest()
            trace = json.loads(raw)
            seed = trace["seed"]
            state, schedule = replay(call, trace)
            method = "externally-supplied-unverified-outcomes"
        else:
            seed = args.no_defense_seed
            state, schedule = no_defense(call, seed)
            method = "empty-board-all-leak-control"
    result = {
        "environment": spec, "environmentSha256": digest(args.env),
        "sources": receipts, "method": method, "traceSha256": trace_sha, "seed": seed,
        "remainingLife": state["life"], "escaped": sum(row["escaped"] for row in state["outcomes"]),
        "defeated": sum(row["defeated"] for row in state["outcomes"]),
        "outcomes": state["outcomes"], "schedule": schedule,
    }
    write_once(args.output, result)
    print(json.dumps({k: v for k, v in result.items() if k in (
        "method", "remainingLife", "escaped", "defeated", "outcomes")}, ensure_ascii=False))


if __name__ == "__main__":
    main()
