"""Capture and learn from human shop actions in the native loopback client.

The tool does not launch clients, make purchases or issue any gameplay commands.
"""
import argparse
import hashlib
import json
from pathlib import Path
import random
import re
import sys
import time
import uuid

from train import digest, write_once

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SOURCE = HERE / "native_observation.lua"
SCHEMA = "dtnext-native-shop-observation-v1"
TOPIC = "stronghold-lab"
TRANSPORT = ROOT / "tools" / "stronghold-rl"
sys.path.insert(0, str(TRANSPORT))
from native_transport import DEFAULT_PIPE, NativeBridge, NativeTransportError


def require(condition, message):
    if not condition:
        raise ValueError(message)


def bounded(value, lo, hi):
    return type(value) is int and lo <= value <= hi


def validate_endpoint(endpoint):
    require(re.fullmatch(r"http://127\.0\.0\.1:[0-9]{1,5}", endpoint) is not None
            and 1024 <= int(endpoint.rsplit(":", 1)[1]) <= 65535,
            "only explicit http://127.0.0.1:PORT endpoints are accepted")


def collect(bridge, endpoint, timeout_ms):
    validate_endpoint(endpoint)
    code = SOURCE.read_text(encoding="utf-8")
    request_id = uuid.uuid4().hex
    code = code.replace("__REQUEST_ID__", json.dumps(request_id)).replace("__ENDPOINT__", json.dumps(endpoint))
    cursor = bridge.call("bridge_events", {"plugin": TOPIC, "limit": 1}).get("lastSeq")
    require(bounded(cursor, 0, 2**63 - 1), "bridge did not return an event cursor")
    ack = bridge.call("bridge_lua_eval", {"code": code, "chunk": f"stronghold-lab-{request_id}"})
    require(ack.get("queued") is True, "observation was not queued")
    deadline = time.monotonic() + timeout_ms / 1000
    while time.monotonic() < deadline:
        page = bridge.call("bridge_events", {"plugin": TOPIC, "since": cursor, "limit": 64},
                           timeout_ms=max(100, min(5000, int((deadline - time.monotonic()) * 1000))))
        events = page.get("events")
        require(isinstance(events, list) and len(events) <= 64, "invalid event page")
        for event in events:
            require(bounded(event.get("seq"), 0, 2**63 - 1), "invalid event sequence")
            cursor = max(cursor, event["seq"])
            if event.get("plugin") != TOPIC or event.get("kind") != "native-observation":
                continue
            raw = event.get("text")
            require(isinstance(raw, str) and len(raw.encode("utf-8")) <= 3500,
                    "native observation event was truncated or oversized")
            payload = json.loads(raw)
            require(isinstance(payload, dict), "invalid native observation event")
            if payload.get("requestId") == request_id:
                require(isinstance(payload.get("value"), dict), "native observation lacks a result")
                return payload["value"], request_id
        time.sleep(.05)
    raise ValueError("timed out waiting for the native main-thread observation")


def observation(row):
    require(row.get("status") == "ready", "native observation is not ready")
    require(row.get("activity") == "act3autochess" and row.get("mode") == "mode_single_funny"
            and re.fullmatch(r"act3autochess_m[0-9]{2}", row["stage"]) is not None,
            "not a supported Regulation fast-solo observation")
    limits = {"seed": (-2**31, 2**31 - 1), "round": (1, 15), "hp": (1, 255), "coin": (0, 255),
              "level": (1, 6), "refresh": (0, 2**31 - 1), "freeRefresh": (0, 127),
              "refreshPrice": (0, 255), "upgradePrice": (0, 255)}
    require(all(bounded(row.get(key), *limit) for key, limit in limits.items()), "invalid native numbers")
    goods = row.get("goods")
    require(isinstance(goods, list) and len(goods) <= 16, "invalid native offer list")
    slots = set()
    for offer in goods:
        require(bounded(offer.get("slot"), 0, 31) and offer["slot"] not in slots
                and bounded(offer.get("price"), 0, 255)
                and re.fullmatch(r"chess_[a-zA-Z0-9_]{1,74}", offer["chess"]) is not None
                and type(offer.get("frozen")) is bool, "invalid or duplicated native offer")
        slots.add(offer["slot"])
    return row


def identity(row):
    return tuple(row[key] for key in ("activity", "mode", "stage", "seed"))


def candidate_actions(row):
    # These are affordable candidates, not a claim that a move passes every server gate.
    entries = []
    for good in sorted(row["goods"], key=lambda x: x["slot"]):
        if good["price"] <= row["coin"]:
            entries.append({"kind": "buy", **good})
    price = 0 if row["freeRefresh"] else row["refreshPrice"]
    if price <= row["coin"]:
        entries.append({"kind": "refresh", "price": price})
    if row["level"] < 6 and row["upgradePrice"] <= row["coin"]:
        entries.append({"kind": "upgrade", "price": row["upgradePrice"]})
    return entries


def confirmed(before, after, action):
    require(identity(before) == identity(after) and before["round"] == after["round"]
            and before["hp"] == after["hp"], "scene, round or life changed")
    require(before["coin"] - after["coin"] == action["price"], "coin change does not match the label")
    kind = action["kind"]
    if kind == "buy":
        remaining = [row for row in before["goods"] if row["slot"] != action["slot"]]
        require(before["level"] == after["level"] and before["refresh"] == after["refresh"]
                and sorted(remaining, key=lambda row: row["slot"]) == sorted(after["goods"], key=lambda row: row["slot"]),
                "ordinary offer did not disappear as expected")
    elif kind == "refresh":
        require(before["level"] == after["level"] and before["refresh"] + 1 == after["refresh"],
                "missing single native refresh increment")
        require(after["freeRefresh"] == max(0, before["freeRefresh"] - 1), "free refresh did not match")
    else:
        require(after["level"] == before["level"] + 1, "missing single native level increment")


def load_capture(path):
    row = json.loads(path.read_bytes())
    require(row.get("schema") == SCHEMA and row.get("source") == "native-loopback-observation"
            and re.fullmatch(r"[0-9a-f]{32}", row["requestId"]) is not None,
            "capture is not from the native observation workflow")
    require(bounded(row["timeNs"], 1, 2**64 - 1), "invalid observation time")
    return row, observation(row["state"])


def example(before_file, after_file, label):
    a, before = load_capture(before_file)
    b, after = load_capture(after_file)
    require(a["requestId"] != b["requestId"] and 0 < b["timeNs"] - a["timeNs"] <= 120 * 10**9,
            "observations must be different and in order, no more than 120 seconds apart")
    require(a["endpoint"] == b["endpoint"] and a["probeSha256"] == b["probeSha256"],
            "client endpoint or observation script changed")
    actions = candidate_actions(before)
    targets = [i for i, action in enumerate(actions)
               if label == (f"buy:{action['slot']}" if action["kind"] == "buy" else action["kind"])]
    require(len(targets) == 1 and len(actions) > 1, "label is absent or no competing candidate exists")
    target = targets[0]
    confirmed(before, after, actions[target])
    return {"observation": before, "candidates": actions, "target": target,
            "captureHashes": [digest(before_file), digest(after_file)],
            "requestIds": [a["requestId"], b["requestId"]]}


def features(row, action):
    kind = action["kind"]
    return (1.0, kind == "buy", kind == "refresh", kind == "upgrade",
            row["round"] / 15, row["level"] / 6, min(row["coin"], 15) / 15,
            min(action["price"], 15) / 15,
            (action.get("slot", 0) / 16) if kind == "buy" else 0,
            action.get("chess", "").startswith("chess_char_"),
            action.get("frozen", False),
            (action["price"] == 0))


def fit(rows, seed):
    rng = random.Random(seed)
    groups = sorted({identity(row["observation"]) for row in rows})
    require(len(groups) >= 2 and len(rows) >= 4, "need at least four labels from at least two different games")
    rng.shuffle(groups)
    held = set(groups[:max(1, len(groups) // 5)])
    learn, test = [], []
    for row in rows:
        vector = [features(row["observation"], action) for action in row["candidates"]]
        (test if identity(row["observation"]) in held else learn).append((vector, row["target"]))
    require(len(learn) >= 2, "holdout left too few training examples")
    weights = [0.0] * len(learn[0][0][0])
    def predict(candidates):
        return max(range(len(candidates)), key=lambda i: sum(w*x for w, x in zip(weights, candidates[i], strict=True)))
    for _ in range(30):
        rng.shuffle(learn)
        for candidates, target in learn:
            guess = predict(candidates)
            if guess != target:
                for index, (a, b) in enumerate(zip(candidates[target], candidates[guess], strict=True)):
                    weights[index] += .1 * (a - b)
    return {"format": "native-shop-ranker-v1", "weights": weights,
            "trainExamples": len(learn), "holdoutExamples": len(test), "holdoutGames": len(held),
            "holdoutCorrect": sum(predict(x) == y for x, y in test),
            "metric": "manual-demonstration-agreement-not-winrate", "seed": seed,
            "nativeActionsAutomated": False}


def observe_shop(bridge, endpoint, timeout_ms, output):
    state, request_id = collect(bridge, endpoint, timeout_ms)
    if state.get("status") != "ready":
        return {"status": state.get("status"), "recorded": False}
    result = {"schema": SCHEMA, "source": "native-loopback-observation", "endpoint": endpoint,
              "requestId": request_id, "timeNs": time.time_ns(), "probeSha256": digest(SOURCE),
              "state": observation(state)}
    write_once(output, result)
    return {"status": "recorded", "recorded": True, "round": state["round"], "offers": len(state["goods"])}


def learn_pairs(manifest, output, seed, resolve_capture=None):
    raw = manifest.read_bytes()
    pairs = json.loads(raw)
    require(isinstance(pairs, list) and 4 <= len(pairs) <= 10000, "need 4..10000 labeled pairs")
    if resolve_capture is None:
        directory = manifest.resolve().parent
        resolve_capture = directory.joinpath
    rows = [example(resolve_capture(pair["before"]), resolve_capture(pair["after"]), pair["action"])
            for pair in pairs]
    require(len({row["requestIds"][0] for row in rows}) == len(rows), "duplicated starting observation")
    result = fit(rows, seed)
    result.update(pairManifestSha256=hashlib.sha256(raw).hexdigest(),
                  trainingCaptureHashes=[row["captureHashes"] for row in rows])
    write_once(output, result)
    return {key: result[key] for key in ("trainExamples", "holdoutExamples", "holdoutCorrect")}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    commands = ap.add_subparsers(dest="command", required=True)
    capture = commands.add_parser("observe")
    capture.add_argument("--endpoint", required=True)
    capture.add_argument("--bridge-exe", required=True, type=Path)
    capture.add_argument("--timeout-ms", type=int, default=4000)
    capture.add_argument("--output", required=True, type=Path)
    train = commands.add_parser("learn")
    train.add_argument("--pairs", required=True, type=Path,
                       help="JSON list of {before,after,action} with files relative to that list")
    train.add_argument("--output", required=True, type=Path)
    train.add_argument("--seed", type=int, default=4139)
    args = ap.parse_args()
    try:
        if args.command == "observe":
            validate_endpoint(args.endpoint)
            require(100 <= args.timeout_ms <= 10000, "timeout must be 100..10000 ms")
            require(args.bridge_exe.is_file(), "bridge executable not found")
            with NativeBridge(args.bridge_exe.resolve(), pipe=DEFAULT_PIPE, timeout_ms=args.timeout_ms) as bridge:
                result = observe_shop(bridge, args.endpoint, args.timeout_ms, args.output)
            if not result["recorded"]:
                print(json.dumps(result))
                return 2
            print(json.dumps({key: result[key] for key in ("status", "round", "offers")}))
        else:
            print(json.dumps(learn_pairs(args.pairs, args.output, args.seed)))
    except (OSError, ValueError, NativeTransportError, KeyError, TypeError) as error:
        print(json.dumps({"status": "blocked", "error": str(error)[:300], "recorded": False}))
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
