
"""Score full V3_1 episodes on a declared, paired multi-mode evaluation set."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import statistics

from train import write_once

SCHEMA = "dtnext-stronghold-clear-plan-v1"
RESULT = "dtnext-stronghold-episode-outcomes-v1"
OBJECTIVE = "equal-mode-full-run-clear-rate-v1"
# V3_1 battleDataDict: maximum numbered phase for each mode in the pinned content.
ROUND_LIMITS = {
    "mode_training_2": 4,
    "mode_single_funny": 9,
    "mode_multi_funny": 14,
    **{f"mode_single_{n}": 14 if n <= 4 else 15 for n in range(1, 21)},
    **{f"mode_multi_{difficulty}": 15 for difficulty in ("normal", "hard", "abyss")},
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def hash_ok(value):
    return isinstance(value, str) and re.fullmatch("[a-f0-9]{64}", value) is not None


def terminal_reward(status, outcome, termination, round_no, limit):
    if status == "completed":
        require(termination == "natural" and outcome in ("clear", "defeat"),
                "completed episodes require an explicit natural clear or defeat")
        require(type(round_no) is int and 1 <= round_no <= limit, "invalid settlement round for the mode")
        require(outcome != "clear" or round_no == limit, "clear is missing the final round settlement")
        return int(outcome == "clear")
    require(status in ("blocked", "timeout", "interrupted", "no-report") and outcome is None
            and termination is None and round_no is None, "incomplete episodes cannot carry a settlement")
    return None


def score(plan, batch):
    require(plan.get("schema") == SCHEMA and batch.get("schema") == RESULT,
            "expected a full-run evaluation plan and terminal-outcome batch")
    require(plan.get("activity") == "act3autochess" and plan.get("version") == "V3_1"
            and (batch.get("activity"), batch.get("version"), batch.get("contentSha256")) ==
            (plan["activity"], plan["version"], plan.get("contentSha256")) and hash_ok(plan.get("contentSha256")),
            "content or game version differs from the plan")
    require(batch.get("backend") == plan.get("backend") == "offline-unity-autochess",
            "only the declared offline native evaluation backend is accepted")
    modes, seeds, policies = (plan.get(key) for key in ("modes", "seeds", "policies"))
    require(isinstance(modes, list) and 2 <= len(modes) <= len(ROUND_LIMITS)
            and all(isinstance(mode, str) and mode in ROUND_LIMITS for mode in modes)
            and len(set(modes)) == len(modes), "need at least two distinct V3_1 modes")
    require(isinstance(seeds, list) and 1 <= len(seeds) <= 4096
            and all(type(seed) is int and 0 <= seed < 2**64 for seed in seeds)
            and len(set(seeds)) == len(seeds), "invalid or duplicate held-out seeds")
    require(isinstance(policies, list) and len(policies) == 2 and all(hash_ok(p) for p in policies)
            and policies[0] != policies[1], "two different policy SHA-256 hashes are required")
    rows = batch.get("episodes")
    require(isinstance(rows, list) and len(rows) <= len(modes) * len(seeds) * len(policies),
            "invalid episode batch")
    expected = {(mode, seed, policy) for mode in modes for seed in seeds for policy in policies}
    entries = {}
    settlement_receipts = set()
    for row in rows:
        require(isinstance(row, dict), "expected an episode object")
        key = row.get("mode"), row.get("seed"), row.get("policySha256")
        require(type(key[1]) is int and key in expected and key not in entries, "unexpected or duplicated episode")
        status = row.get("status")
        result = terminal_reward(status, row.get("outcome"), row.get("termination"),
                                 row.get("settlementRound"), ROUND_LIMITS[key[0]])
        receipt = row.get("settlementSha256")
        if result is not None:
            require(hash_ok(receipt) and receipt not in settlement_receipts,
                    "completed episode must have a unique settlement receipt hash")
            settlement_receipts.add(receipt)
        else:
            require(receipt is None, "incomplete episode cannot cite terminal settlement")
        entries[key] = (status, result)
    by_mode = {}
    for mode in modes:
        metrics = {}
        for policy in policies:
            games = [entries.get((mode, seed, policy), ("missing", None)) for seed in seeds]
            labels = [result for _, result in games if result is not None]
            incomplete = {}
            for status, result in games:
                if result is None:
                    incomplete[status] = incomplete.get(status, 0) + 1
            metrics[policy] = {"planned": len(games), "completed": len(labels), "clears": sum(labels),
                               "defeats": len(labels) - sum(labels), "incomplete": incomplete,
                               "completedClearRate": statistics.mean(labels) if labels else None}
        by_mode[mode] = metrics

    def aggregate(selected):
        if not selected or any(by_mode[m][p]["completed"] != len(seeds) for m in selected for p in policies):
            return None
        return {p: statistics.mean(by_mode[m][p]["completedClearRate"] for m in selected) for p in policies}

    macro = aggregate(modes)
    round15_modes = [mode for mode in modes if ROUND_LIMITS[mode] == 15]
    round15 = aggregate(round15_modes)
    return {"objective": OBJECTIVE, "activity": plan["activity"], "version": plan["version"],
            "backend": plan["backend"], "contentSha256": plan["contentSha256"],
            "baselinePolicySha256": policies[0], "candidatePolicySha256": policies[1],
            "plannedSeedsPerMode": len(seeds), "byMode": by_mode, "completePairedCoverage": macro is not None,
            "modeRoundLimits": {mode: ROUND_LIMITS[mode] for mode in modes},
            "round15Modes": round15_modes, "round15MacroClearRate": round15,
            "macroClearRate": macro,
            "candidateDelta": macro[policies[1]] - macro[policies[0]] if macro else None,
            "settlementEvidenceVerified": False}


def read(path, limit):
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    require(len(data) <= limit, "input exceeds size limit")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("plan", "outcomes", "output"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    try:
        plan = read(args.plan, 256 * 1024)
        batch = read(args.outcomes, 64 * 1024 * 1024)
        result = score(json.loads(plan), json.loads(batch))
        result.update(planSha256=hashlib.sha256(plan).hexdigest(),
                      outcomesSha256=hashlib.sha256(batch).hexdigest())
        write_once(args.output, result)
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        parser.error(str(error))
    print(json.dumps({key: result[key] for key in ("objective", "completePairedCoverage", "macroClearRate",
                                                    "round15MacroClearRate")}))


if __name__ == "__main__":
    main()
