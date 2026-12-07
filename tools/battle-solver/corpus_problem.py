"""Adapt an operation-free corpus export to the solver and its public submission format."""

import argparse
import json
from pathlib import Path

from replay_format import compile_request, witnessed_stage_cards


def load(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def load_form_tables(characters_path, directory=None):
    root = directory or characters_path.parent
    skin_path, patch_path = root / "skin_table.json", root / "char_patch_table.json"
    if directory is None and not (skin_path.is_file() and patch_path.is_file()):
        return {}
    skins, patches = load(skin_path)["charSkins"], load(patch_path)
    return {
        skin_id: (skin["charId"], skin["tmplId"], patches["patchChars"].get(skin["tmplId"]))
        for skin_id, skin in skins.items()
        if skin.get("tmplId") in patches["infos"].get(skin["charId"], {}).get("tmplIds", ())
    }


def frozen_squad(problem, characters, form_skins=None):
    journal = problem["journal"]
    if "logs" in journal or journal["randomSeed"] != problem["randomSeed"]:
        raise ValueError("Expected an operation-free public problem with matching seeds")
    squad = journal["squad"]
    if not squad or len(squad) != len(problem["players"]):
        raise ValueError("Frozen squad and players disagree")
    members = []
    for i, (actor, slot) in enumerate(zip(problem["players"], squad)):
        if actor["squadIndex"] != i or actor["squad"] != slot or actor["charInstId"] != slot["charInstId"]:
            raise ValueError(f"Player {i} differs from the frozen journal")
        skin = slot["skinId"].partition("@")[0].partition("#")[0]
        recorded = slot.get("tmplId") or ""
        identity, form, patch = (form_skins or {}).get(slot["skinId"], (skin, skin, None))
        if identity not in characters or any(
            value and value != identity for value in (actor.get("charId"), slot.get("charId"))
        ):
            raise ValueError(f"Cannot resolve the frozen skin owner at slot {i}: {slot['skinId']}")
        if (recorded or identity) != form or (form != identity and not patch):
            raise ValueError(f"Frozen template and skin disagree at slot {i}: {recorded}, {slot['skinId']}")
        skills = (patch if form != identity else characters[identity])["skills"]
        skill_index = slot["skillIndex"]
        if (skill_index is None or skill_index < 0) and slot["skillId"]:
            raise ValueError(f"Frozen skill has no slot for {identity}")
        if skill_index is not None and skill_index >= 0 and (skill_index >= len(skills) or skills[skill_index]["skillId"] != slot["skillId"]):
            raise ValueError(f"Frozen skill disagrees with official character table for {identity}")
        members.append({
            **{k: slot[k] for k in ("skinId", "skillId", "skillIndex", "level",
                                     "phase", "potentialRank", "favorBattlePhase", "isAssistChar")},
            "tmplId": slot.get("tmplId"), "uniequipId": slot.get("uniequipId", ""),
            "uniequipLevel": slot.get("uniequipLevel", 0),
            "instId": slot["charInstId"], "charId": identity, "skillLevel": slot["skillLvl"],
        })
    if len({m["charId"] for m in members}) != len(members):
        raise ValueError("Duplicate character identity in frozen squad")
    return members


def solver_roster(members):
    roster = []
    for member in members:
        row = {k: v for k, v in member.items() if k != "isAssistChar"}
        if member["isAssistChar"]:
            raise ValueError("Current solver cannot represent this frozen assist")
        if not row["uniequipId"]:
            row["uniequipId"] = None
            row["uniequipLevel"] = None
        roster.append(row)
    return {"roster": roster}


def freeze(problem, members, plan):
    if plan.get("stageId") != problem["stageId"] or plan["levelId"].lower() != problem["levelId"].lower():
        raise ValueError("Proposal uses a different stage")
    ids = {member["charId"] for member in members}
    stage_cards = witnessed_stage_cards(plan)
    for action in plan["actions"]:
        if action.get("type") == "stageDeploy":
            card = stage_cards.get(action.get("uniqueId"))
            if not card or card["charId"] != action["charId"] or action["charId"] in ids:
                raise ValueError("Action does not match a witnessed stage card")
            continue
        token = action.get("type") in ("tokenDeploy", "tokenRetreat")
        owner = action.get("ownerCharId") if token else action["charId"]
        if owner not in ids or token and action["charId"] in ids:
            raise ValueError("Action references an operator outside the frozen squad")
    return {**plan, "seed": problem["randomSeed"], "levelId": problem["levelId"], "squad": members,
            "runeList": problem["journal"]["runeList"]}


def authored_logs(plan, native_result=None):
    actions = native_result.get("resolvedActions", plan["actions"]) if native_result else plan["actions"]
    native = native_result or {}
    cards = native.get("nativeTokenCards") or (native.get("feedback") or {}).get("tokenCards", [])
    stage_cards = native.get("nativeStageCards", [])
    if any(a.get("type") in ("tokenDeploy", "tokenRetreat", "stageDeploy") for a in actions):
        if (not native_result or not native_result.get("strictReplayed") or native_result.get("strictReplayRequired") is not False
                or native_result.get("status") not in ("verified", "not-cleared")):
            raise ValueError("Device and token operations require an independent replay of the authored actions")
        witness = {(r["charId"], r["uniqueId"], r["ownerCharId"], r["ownerUniqueId"])
                   for r in cards}
        owners = {m["charId"]: (1 << 31) | m["instId"] for m in plan["squad"]}
        for action in actions:
            if action.get("type") not in ("tokenDeploy", "tokenRetreat"): continue
            card = (action["charId"], action["uniqueId"], action["ownerCharId"], action["ownerUniqueId"])
            if card not in witness or owners.get(card[2]) != card[3] or card[1] in owners.values():
                raise ValueError("Token identity or owner disagrees with the native deck and frozen squad")
    return json.loads(compile_request({**plan, "actions": actions, "nativeTokenCards": cards,
                                       "nativeStageCards": stage_cards}))["journal"]["logs"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("roster", "freeze", "submission"))
    parser.add_argument("--problem", type=Path, required=True)
    parser.add_argument("--stage", required=True)
    parser.add_argument("--characters", type=Path, required=True, help="Official character_table.json")
    parser.add_argument("--form-tables", type=Path, help="Directory with skin_table.json and char_patch_table.json")
    parser.add_argument("--plan", type=Path)
    parser.add_argument("--result", type=Path, help="Native result for this authored plan")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        problem = load(args.problem)["cases"][args.stage]
        members = frozen_squad(problem, load(args.characters), load_form_tables(args.characters, args.form_tables))
        if args.mode == "roster":
            result = solver_roster(members)
        else:
            if not args.plan:
                raise ValueError("--plan is required")
            result = freeze(problem, members, load(args.plan))
            if args.mode == "submission":
                logs = authored_logs(result, load(args.result) if args.result else None)
                result = {"schemaVersion": 1, "plans": {args.stage: logs}}
        with args.output.open("x", encoding="utf-8") as out:
            json.dump(result, out, ensure_ascii=False, indent=2, allow_nan=False)
            out.write("\n")
    except (OSError, ValueError, KeyError, IndexError) as exc:
        parser.exit(2, f"{exc}\n")


if __name__ == "__main__":
    main()
