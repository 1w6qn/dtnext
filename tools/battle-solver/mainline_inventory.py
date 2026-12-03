"""List playable main-story stage IDs from the official stage and zone tables."""

import argparse
from collections import Counter
import json
from pathlib import Path
import re


# The decoded FBO export has PascalCase keys and numeric enums. Game-data JSON
# uses camelCase and usually exports enum names, with zero sometimes left numeric.
MAIN_ZONES = {1: "MAINLINE", 11: "MAINLINE_ACTIVITY", 12: "MAINLINE_RETRO"}
MAIN_TYPES = {0: "MAIN", 2: "TRAINING", 5: "SUB"}
DIFFICULTY = {0: "NONE", 1: "NORMAL", 2: "FOUR_STAR", 4: "EASY", 8: "SIX_STAR", 15: "ALL"}
DIFF_GROUP = {0: "NONE", 1: "EASY", 2: "NORMAL", 4: "TOUGH", 7: "ALL"}


def read_records(path, key):
    table = json.loads(Path(path).read_bytes())
    canonical_key = key if key in table else key[0].upper() + key[1:]
    return table[canonical_key]


def normalized_fields(record):
    return {key[0].lower() + key[1:]: value for key, value in record.items()}


def load_inventory(stage_table: Path, zone_table: Path, *, all_stages=False) -> list[dict]:
    """Return one row per stageId, including distinct difficulties sharing a map."""
    zones = {}
    for zone_id, data in read_records(zone_table, "zones").items():
        zone = normalized_fields(data)
        zone_type = MAIN_ZONES.get(zone["type"], zone["type"])
        if zone_type in MAIN_ZONES.values():
            # ZoneIndex starts again at zero for each story arc.
            zones[zone_id] = (int(zone["zoneNameTitleCurrent"]), zone_type)
        elif all_stages:
            zones[zone_id] = (-1, zone_type)

    rows = []
    for stage_id, data in read_records(stage_table, "stages").items():
        stage = normalized_fields(data)
        zone_id = stage["zoneId"]
        if (not all_stages and zone_id not in zones) or stage.get("isStoryOnly") or not stage.get("levelId"):
            continue
        stage_type = MAIN_TYPES.get(stage["stageType"], stage["stageType"])
        # Historic vignette event stages AF, SA and SW share early story zones.
        if not all_stages and stage_type not in MAIN_TYPES.values():
            continue
        if stage["stageId"] != stage_id:
            raise ValueError(f"Stage ID differs from the table key: {stage_id}")
        chapter, zone_type = zones.get(zone_id, (-1, "UNLISTED"))
        code = stage.get("code") or stage_id
        prefix = re.match(r"[A-Za-z]+", code)
        rows.append({
            "stageId": stage_id, "code": code, "name": stage.get("name"),
            "levelId": stage["levelId"], "zoneId": zone_id, "zoneType": zone_type,
            "chapter": chapter, "family": prefix[0] if prefix else "main",
            "stageType": stage_type,
            "difficulty": DIFFICULTY.get(stage["difficulty"], stage["difficulty"]),
            "diffGroup": DIFF_GROUP.get(stage["diffGroup"], stage["diffGroup"]),
            "hardStagedId": stage.get("hardStagedId"), "sixStarStageId": stage.get("sixStarStageId"),
            "isPredefined": bool(stage.get("isPredefined")),
            "isHardPredefined": bool(stage.get("isHardPredefined")),
            "isSkillSelectablePredefined": bool(stage.get("isSkillSelectablePredefined")),
        })
    if not rows:
        raise ValueError("The stage and zone tables contain no playable main-story stages")
    return sorted(rows, key=lambda row: (row["chapter"], row["stageId"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage-table", type=Path, required=True)
    parser.add_argument("--zone-table", type=Path, required=True)
    parser.add_argument("--output", type=Path, help="Write the inventory to this JSON file (default: stdout)")
    args = parser.parse_args()
    rows = load_inventory(args.stage_table, args.zone_table)
    report = {
        "stageCount": len(rows), "codeCount": len({row["code"] for row in rows}),
        "levelCount": len({row["levelId"] for row in rows}),
        "byChapter": dict(sorted(Counter(row["chapter"] for row in rows).items())),
        "byFamily": dict(sorted(Counter(row["family"] for row in rows).items())),
        "stages": rows,
    }
    encoded = json.dumps(report, ensure_ascii=False, indent=2)
    if args.output is None:
        print(encoded)
    else:
        args.output.write_text(encoded + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
