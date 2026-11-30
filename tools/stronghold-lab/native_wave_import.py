"""Normalize accepted local Stronghold round reports without inventing outcomes."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path

from train import write_once
from wave_eval import source_receipts

SCHEMA = "dtnext-stronghold-accepted-solo-round-v1"
MAX_BYTES = 65536


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def integer(value, low, high):
    return type(value) is int and low <= value <= high


def normalize(row, fixture):
    need(row.get("schema") == SCHEMA and row.get("source") == "accepted-loopback-client-report",
         "not an accepted local round record")
    need((row.get("activity"), row.get("version"), row.get("mode")) ==
         ("act3autochess", "V3_1", "mode_single_funny"), "unsupported round scope")
    round_no = row.get("round")
    need(integer(round_no, 1, 3), "invalid round")
    before, after = row.get("hpBefore"), row.get("hpAfter")
    need(integer(before, 1, 10000) and integer(after, 0, before), "invalid life values")
    wave = row.get("orderedWave")
    need(isinstance(wave, list) and 0 < len(wave) <= 1024, "invalid ordered wave")
    spawns, groups = [], set()
    for group in wave:
        count, action, enemy_type = (group.get(k) for k in ("count", "actionIndex", "enemyType"))
        key = group.get("enemyKey")
        need(integer(count, 1, 255) and integer(action, 0, 255) and integer(enemy_type, 0, 7)
             and group.get("round") == round_no and isinstance(key, str) and 0 < len(key) <= 128,
             "invalid spawn group")
        # Keep groups in received order; do not sort even when the fixture appears equivalent.
        identity = (action, enemy_type, key)
        need(identity not in groups and len(spawns) + count <= 1024, "ambiguous or oversized wave")
        groups.add(identity)
        standard = group.get("effectInstanceId") == 0 and group.get("fixedPosition") is None
        for idx in range(count):
            spawns.append({"nativeId": len(spawns) + 1, "actionIndex": action, "enemyType": enemy_type,
                           "enemyKey": key, "withinGroup": idx, "standard": standard,
                           "costsLife": group.get("fixedPosition") is None})

    reports = row["outcomes"]
    seen = {}
    for label in ("escaped", "killed", "escapedTokens"):
        ids = reports.get(label)
        need(isinstance(ids, list) and len(ids) <= 4096
             and all(integer(i, -2**31, 2**31-1) for i in ids), f"invalid {label} list")
        seen[label] = Counter(ids)
    actual_ids = set(range(1, len(spawns) + 1))
    for spawn in spawns:
        uid = spawn["nativeId"]
        killed, escaped = seen["killed"][uid], seen["escaped"][uid]
        spawn["outcome"] = ("conflict" if killed and escaped else
                            "escaped" if escaped else "killed" if killed else "unknown")
    life_cost = sum(spawn["costsLife"] and spawn["nativeId"] in seen["escaped"] for spawn in spawns)
    need(after == max(0, before - life_cost), "server life delta differs from ordinary leak settlement")

    lab_lookup = {}
    for action, spawn in enumerate(fixture["waves"][0]["fragments"][0]["actions"]):
        for ordinal in range(spawn["count"]):
            lab_lookup[(action, spawn["key"], ordinal)] = len(lab_lookup) + 1
    native_keys = [(s["actionIndex"], s["enemyKey"], s["withinGroup"]) for s in spawns]
    matched = (all(s["standard"] for s in spawns) and len(native_keys) == len(lab_lookup)
               and len(set(native_keys)) == len(native_keys) and set(native_keys) == set(lab_lookup))
    if matched:
        for spawn, identity in zip(spawns, native_keys, strict=True):
            spawn["labId"] = lab_lookup[identity]
    unknown = [s["nativeId"] for s in spawns if s["outcome"] == "unknown"]
    conflicts = [s["nativeId"] for s in spawns if s["outcome"] == "conflict"]
    anomalies = {key: sorted(set(seen[key]) - actual_ids) for key in ("escaped", "killed")}
    duplicates = {key: sorted(i for i, count in seen[key].items() if count > 1)
                  for key in ("escaped", "killed", "escapedTokens")}
    complete = not (unknown or conflicts or any(anomalies.values()) or any(duplicates.values()))
    partition = None
    if matched and complete and not seen["escapedTokens"]:
        partition = {
            "defeated": sorted(s["labId"] for s in spawns if s["outcome"] == "killed"),
            "escaped": sorted(s["labId"] for s in spawns if s["outcome"] == "escaped"),
        }
    return {
        "round": round_no, "stage": row["stage"], "stageSeed": row["stageSeed"],
        "band": row["band"], "contentHash": row["contentHash"], "board": row["board"],
        "life": {"before": before, "after": after, "delta": after - before},
        "spawns": spawns, "unreported": unknown, "conflicts": conflicts, "outOfWave": anomalies,
        "duplicates": duplicates, "escapedTokens": reports["escapedTokens"],
        "fixedFixtureMatched": matched, "placementComparable": False,
        "labPartition": partition,
    }


def import_rounds(capture, wave_dir, output):
    pins = source_receipts(wave_dir)
    fixtures = [json.loads((wave_dir / row["name"]).read_bytes()) for row in pins]
    records = []
    fingerprint = hashlib.sha256()
    with capture.open("rb") as stream:
        while raw := stream.readline(MAX_BYTES + 1):
            need(len(raw) <= MAX_BYTES and raw.endswith(b"\n") and len(records) < 10000,
                 "capture contains an oversized, partial or excessive record")
            fingerprint.update(raw)
            row = json.loads(raw)
            need(integer(row.get("round"), 1, 3), "invalid round")
            records.append(normalize(row, fixtures[row["round"] - 1]))
    need(bool(records), "no accepted rounds: do not synthesize interrupted results")
    summary = {"rounds": len(records), "matchedFixtures": sum(r["fixedFixtureMatched"] for r in records),
               "completeMappedPartitions": sum(r["labPartition"] is not None for r in records)}
    write_once(output, {
        "schema": "dtnext-stronghold-native-normalized-v1", "captureSha256": fingerprint.hexdigest(),
        "scope": "loopback-accepted-inputs-not-proof-of-native-client", "trainingReady": False,
        "sources": pins, "summary": summary, "records": records,
    })
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", required=True, type=Path)
    parser.add_argument("--wave-dir", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    print(json.dumps(import_rounds(args.capture, args.wave_dir, args.output)))


if __name__ == "__main__":
    main()
