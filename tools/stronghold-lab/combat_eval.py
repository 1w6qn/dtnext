"""Run the first-party basic simulator and settle its output in the Rust lab."""
import argparse
import json
from pathlib import Path
import statistics

from combat_core import ATTESTED, BACKEND, Catalogue, simulate, verified_inputs
from train import digest, positive, write_once
from wave_eval import connect, enter_battle, source_receipts


def purchase(state, catalogue, policy):
    if policy == "empty":
        return None
    eligible = []
    for index, action in enumerate(state["actions"]):
        if action["kind"] != "buy_operator":
            continue
        form = catalogue.form(action["chessId"])
        if form is None or (policy == "ground_only" and form.kind == "lord"):
            continue
        eligible.append((index, action, form))
    # Buying a third copy and obtaining an air-capable guard are deliberate baseline choices.
    if eligible:
        return max(eligible, key=lambda e: (e[1]["copies"] >= 2, e[2].kind == "lord",
                                            e[2].stats.atk, -e[1]["price"], -e[0]))[0]
    if state["operatorCount"] >= 2 and state["shopLevel"] == 1 and state["steps"] < 4:
        return next((i for i, row in enumerate(state["actions"]) if row["kind"] == "upgrade"), None)
    if state["steps"] < 2 and state["coin"] > 1:
        return next((i for i, row in enumerate(state["actions"]) if row["kind"] == "refresh"), None)
    return None


def evaluate_episode(call, catalogue, levels, seed, policy):
    state = call("reset", seed=seed)
    key_log = []
    trace = {"seed": seed, "rounds": []}
    while not state["done"]:
        prep = []
        while (choice := purchase(state, catalogue, policy)) is not None:
            prep.append(choice)
            state = call("step", action=choice)
            if state["phase"] != "preparation" or state["reward"] != 0:
                raise RuntimeError("unexpected phase or reward during preparation")
        battle = enter_battle(call, state)
        result = simulate(battle, levels[battle["round"] - 1], catalogue, policy == "ground_only")
        row = {"round": battle["round"], "preparationActions": prep, "battleKey": battle["battleKey"],
               "defeated": result["defeated"], "escaped": result["escaped"]}
        trace["rounds"].append(row)
        state = call("reportBattle", battleKey=row["battleKey"], defeated=row["defeated"],
                     escaped=row["escaped"])
        if state["reward"] != state["life"] - battle["life"]:
            raise RuntimeError("battle result was not applied by the environment")
        key_log.append({"round": battle["round"], **result})
    return {
        "seed": seed, "policy": policy, "remainingLife": state["life"],
        "defeated": sum(round_["defeated"] for round_ in state["outcomes"]),
        "escaped": sum(round_["escaped"] for round_ in state["outcomes"]),
        "rounds": state["outcomes"], "combat": key_log, "trace": trace,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("env", "package", "wave-dir", "tables", "output"):
        parser.add_argument("--" + arg, required=True, type=Path)
    parser.add_argument("--seed", type=int, default=4139)
    parser.add_argument("--episodes", type=positive, default=8)
    args = parser.parse_args()
    if args.episodes > 256 or not 0 <= args.seed <= 2**64 - args.episodes:
        parser.error("max 256 episodes; starting seed and last seed must be u64")

    receipts = source_receipts(args.wave_dir)
    catalogue = Catalogue(verified_inputs(args.tables))
    levels = [json.loads((args.wave_dir / row["name"]).read_bytes()) for row in receipts]
    results = []
    with connect(args.env, args.package, args.wave_dir) as (call, spec):
        for seed in range(args.seed, args.seed + args.episodes):
            for policy in ("empty", "ground_only", "mixed"):
                results.append(evaluate_episode(call, catalogue, levels, seed, policy))
    means = {}
    for policy in ("empty", "ground_only", "mixed"):
        runs = [row for row in results if row["policy"] == policy]
        means[policy] = {key: statistics.mean(row[key] for row in runs)
                         for key in ("remainingLife", "defeated", "escaped")}
    write_once(args.output, {
        "environment": spec, "backend": BACKEND, "nativeParityVerified": False,
        "environmentSha256": digest(args.env), "evaluatorSha256": digest(Path(__file__)),
        "backendSha256": digest(Path(__file__).with_name("combat_core.py")),
        "waves": receipts, "tableHashes": ATTESTED, "episodesPerPolicy": args.episodes,
        "means": means, "episodes": results,
    })
    print(json.dumps({"backend": BACKEND, "episodesPerPolicy": args.episodes, "means": means}))


if __name__ == "__main__":
    main()
