"""Normalize a native LevelData JSON export for the solver; never change the Worker input."""
import argparse
import json
from pathlib import Path

# Native Newtonsoft settings encode these declared bools as 0/1. Do not
# coerce arbitrary integers, introduce defaults, remove null routes, or
# renumber route slots: the solver must see the real map topology.
BOOLEAN_FIELDS = {
    "m_defined", "mDefined", "useDb", "allowDiagonalMove", "randomizeReachOffset",
    "managedByScheduler", "blockFragment", "forceBlockWaveInBranch",
    "isUnharmfulAndAlwaysCountAsKilled", "dontBlockWave", "isNonebuildableLike",
    "reachableCheckIgnoreStartTile", "hidden", "notCountInTotal",
}


def normalize(value):
    if isinstance(value, list):
        for item in value:
            normalize(item)
    elif isinstance(value, dict):
        for name, item in value.items():
            if name in BOOLEAN_FIELDS and type(item) is int and item in (0, 1):
                value[name] = bool(item)
            elif name == "notCountInTotal" and isinstance(item, dict):
                for key in ("m_value", "mValue"):
                    if type(item.get(key)) is int and item[key] in (0, 1):
                        item[key] = bool(item[key])
                normalize(item)
            else:
                normalize(item)
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    source = json.loads(args.input.read_bytes())
    if not isinstance(source, dict) or not isinstance(source.get("levelId"), str):
        parser.error("Expected a native LevelData object with a levelId")
    blob = json.dumps(normalize(source), ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    with args.output.open("x", encoding="utf-8") as out:
        out.write(blob)


if __name__ == "__main__":
    main()
