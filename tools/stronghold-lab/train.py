"""Self-contained linear Q-learning for DoctorateNext's preparation lab."""
import argparse
import hashlib
import json
import math
import random
import statistics
import subprocess
from contextlib import contextmanager
from pathlib import Path

SCHEMA = "dtnext-stronghold-prep-v1"
MODEL = "linear-q-v1"
KINDS = ["end_round", "buy_operator", "buy_item", "refresh", "upgrade", "equip"]
GAMMA = 0.97
RATE = 0.035
FEATURES = 10


def positive(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("must be positive")
    return number


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


@contextmanager
def connect(binary, package):
    with subprocess.Popen([str(binary.resolve()), "--package", str(package.resolve())],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                          encoding="utf-8", bufsize=1) as process:
        try:
            def call(op, **args):
                process.stdin.write(json.dumps({"op": op, **args}) + "\n")
                process.stdin.flush()
                reply = process.stdout.readline()
                if not reply:
                    raise RuntimeError(f"environment closed (exit={process.poll()})")
                response = json.loads(reply)
                if not response["ok"]:
                    raise RuntimeError(response["error"])
                return response["value"]

            spec = call("describe")
            if spec["schema"] != SCHEMA or spec["battleSimulated"] is not False:
                raise RuntimeError("unsupported environment contract")
            yield call, spec
        finally:
            if not process.stdin.closed:
                process.stdin.close()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def features(state, action):
    return (
        1.0, state["round"] / 3, min(state["coin"], 20) / 20,
        state["shopLevel"] / 6, min(state["operatorCount"], 10) / 10,
        min(state["itemCount"], 10) / 10, min(action.get("level", 0), 6) / 6,
        min(action.get("copies", 0), 2) / 2, min(action["price"], 15) / 15,
        float(action.get("special", False)),
    )


def value(weights, state, action):
    return sum(w * f for w, f in zip(weights[action["kind"]], features(state, action), strict=True))


def learned(weights, state):
    return max(range(len(state["actions"])),
               key=lambda index: value(weights, state, state["actions"][index]))


def buy_first(state):
    order = {"end_round": 2, "buy_operator": 5, "buy_item": 3, "refresh": 1, "upgrade": 4, "equip": 6}
    return max(range(len(state["actions"])), key=lambda index: (
        order[state["actions"][index]["kind"]],
        state["actions"][index].get("copies", 0),
        state["actions"][index].get("level", 0),
        -state["actions"][index]["price"],
    ))


def episode(env, spec, seed, choose, update=None):
    state = env("reset", seed=seed)
    initial = state["score"]
    total = 0
    limit = spec["rounds"] * (spec["maxActionsPerRound"] + 1)
    for length in range(1, limit + 1):
        if state["done"] or not state["actions"]:
            raise RuntimeError("invalid non-terminal action set")
        index = choose(state)
        action = state["actions"][index]
        following = env("step", action=index)
        reward = following["reward"]
        total += reward
        if update is not None:
            update(state, action, reward, following)
        if following["done"]:
            if following["actions"] or total != following["score"] - initial:
                raise RuntimeError("terminal actions or inconsistent score")
            return following["score"], length
        state = following
    raise RuntimeError("episode exceeded the advertised action limit")


def optimize(env, spec, count, seed):
    rng = random.Random(seed)
    weights = {key: [0.0] * FEATURES for key in KINDS}

    def update(state, action, reward, following):
        future = 0.0 if following["done"] else max(
            value(weights, following, item) for item in following["actions"])
        error = reward + GAMMA * future - value(weights, state, action)
        adjusted = weights[action["kind"]]
        for index, feature in enumerate(features(state, action)):
            adjusted[index] += RATE * error * feature
        if not all(math.isfinite(item) for item in adjusted):
            raise RuntimeError("non-finite model weights")

    scores = []
    for index in range(count):
        epsilon = max(0.06, 0.8 * (1.0 - index / count))

        def choose(state):
            if rng.random() < epsilon:
                return rng.randrange(len(state["actions"]))
            return learned(weights, state)

        result, _ = episode(env, spec, rng.getrandbits(63), choose, update)
        scores.append(result)
    if not any(item != 0 for items in weights.values() for item in items):
        raise RuntimeError("training produced unchanged weights")
    return weights, statistics.mean(scores)


def evaluate(env, spec, weights, count, seed):
    rng = random.Random(seed)
    metrics = {key: [] for key in ("trained", "buy_first", "random")}
    rows = []
    for _ in range(count):
        # Evaluation uses the high-bit seed domain; training always uses the low-bit domain.
        initial_seed = (1 << 63) | rng.getrandbits(63)
        action_rng = random.Random(initial_seed)
        policies = (("trained", lambda state: learned(weights, state)),
                    ("buy_first", buy_first),
                    ("random", lambda state: action_rng.randrange(len(state["actions"]))))
        row = {"seed": initial_seed}
        for name, policy in policies:
            score, steps = episode(env, spec, initial_seed, policy)
            metrics[name].append(score)
            row[name] = {"score": score, "steps": steps}
        rows.append(row)
    return {
        "objective": spec["objective"], "battleSimulated": False, "episodesPerPolicy": count,
        "evaluationSeed": seed, "means": {key: statistics.mean(scores) for key, scores in metrics.items()},
        "episodes": rows,
    }


def write_once(path, value):
    with path.open("x", encoding="utf-8") as handle:
        json.dump(value, handle, indent=2, ensure_ascii=False, allow_nan=False)
        handle.write("\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--env", required=True, type=Path)
    parser.add_argument("--package", required=True, type=Path)
    cmds = parser.add_subparsers(dest="command", required=True)
    train = cmds.add_parser("train")
    train.add_argument("--episodes", type=positive, default=256)
    train.add_argument("--output", type=Path, required=True)
    evaluate_cmd = cmds.add_parser("evaluate")
    evaluate_cmd.add_argument("--model", type=Path, required=True)
    evaluate_cmd.add_argument("--output", type=Path, required=True)
    for cmd in (train, evaluate_cmd):
        cmd.add_argument("--eval-episodes", type=positive, default=64)
        cmd.add_argument("--seed", type=int, default=4139)
    args = parser.parse_args()

    provenance = {"environmentSha256": digest(args.env), "trainerSha256": digest(Path(__file__))}
    with connect(args.env, args.package) as (env, spec):
        if args.command == "train":
            args.output.mkdir(parents=True, exist_ok=False)
            weights, train_mean = optimize(env, spec, args.episodes, args.seed)
            checkpoint = {
                "format": MODEL, "environment": spec, "provenance": provenance, "weights": weights,
                "training": {"episodes": args.episodes, "seed": args.seed, "rate": RATE, "gamma": GAMMA,
                             "meanScoreDuringTraining": train_mean},
            }
            result = evaluate(env, spec, weights, args.eval_episodes, args.seed)
            write_once(args.output / "model.json", checkpoint)
            write_once(args.output / "evaluation.json", result)
        else:
            with args.model.open(encoding="utf-8") as handle:
                checkpoint = json.load(handle)
            if checkpoint["format"] != MODEL or checkpoint["environment"] != spec:
                raise RuntimeError("model and environment specification differ")
            if checkpoint["provenance"] != provenance:
                raise RuntimeError("model executable or trainer SHA-256 differs")
            weights = checkpoint["weights"]
            if set(weights) != set(KINDS) or any(
                    len(items) != FEATURES or not all(math.isfinite(item) for item in items)
                    for items in weights.values()):
                raise RuntimeError("invalid model weights")
            result = evaluate(env, spec, weights, args.eval_episodes, args.seed)
            write_once(args.output, result)
    print(json.dumps({key: val for key, val in result.items() if key != "episodes"}, ensure_ascii=False))


if __name__ == "__main__":
    main()
