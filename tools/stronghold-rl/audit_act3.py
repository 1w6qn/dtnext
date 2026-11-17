"""Compare pinned act3 catalogues with the actual prepared baseline engine."""
import json
import subprocess

from bootstrap import WORK, VERSIONS, digest


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def audit():
    game = WORK / "game"
    activity_path = WORK / "data" / "act3" / "activity_table.json"
    target = VERSIONS["target"]
    provenance = read(WORK / "inputs.json")["inputs"]["targetActivity"]
    expected_url = (f"https://raw.githubusercontent.com/{target['dataRepository']}/"
                    f"{target['dataCommit']}/{target['activityTable']}")
    if provenance["url"] != expected_url or provenance["sha256"] != digest(activity_path):
        raise RuntimeError("Target activity table does not match its pinned provenance")
    activity = read(activity_path)
    entry = activity["basicInfo"][target["activity"]]
    data = activity["autoChessData"]
    from compile_act3 import source_sections
    season, _ = source_sections(activity)
    version = data["versionInfoDict"][target["version"]]
    if version["activityId"] != target["activity"]:
        raise RuntimeError("Target version and activity do not agree")
    url = (game / "shared" / "versions.js").as_uri()
    script = f"import {{VERSIONS}} from {json.dumps(url)}; console.log(JSON.stringify(VERSIONS.map(v => v.id)));"
    registered = json.loads(subprocess.run(["node", "--input-type=module", "-e", script],
                                          check=True, capture_output=True, text=True, encoding="utf-8").stdout)
    config = read(game / "data" / "config.json")
    changes = {}
    for name, filename, key in (("bands", "bands.json", "bandDataDict"),
                                ("bonds", "bonds.json", "bondInfoDict")):
        old = read(game / "data" / filename)
        new = data[key]
        changes[name] = {"baselineCount": len(old), "targetCatalogueCount": len(new),
                         "addedIds": sorted(new.keys() - old.keys()),
                         "absentIds": sorted(old.keys() - new.keys()),
                         "semanticsCompared": False,
                         "note": "Catalogue membership is not a mode-specific availability or implementation proof"}
    turns = data["turnInfoDataDict"]
    modes = config["modes"]
    common = {}
    for mode in sorted(turns.keys() & modes.keys()):
        rounds = turns[mode]
        common[mode] = {"baselineLastRound": modes[mode].get("lastRound"),
                        "targetLastRound": max(map(int, rounds)),
                        "targetBossRounds": sorted(int(k) for k, v in rounds.items() if v.get("isBossTurn")),
                        "fullRuleEquivalenceVerified": False}
    report = {"schema": "doctoratenext.stronghold-act3-audit.v1",
              "target": {"activity": entry["id"], "name": entry["name"],
                         "version": target["version"], "dataCommit": target["dataCommit"],
                         "tableSha256": digest(activity_path)},
              "baseline": {"activity": config["season"], "registeredVersions": registered},
              "catalogueDiff": changes,
              "sourceLayout": {"family": "AUTOCHESS", "version": target["version"],
                               "legacyBuilderFamily": "AUTOCHESS_SEASON"},
              "seasonBonds": {"count": len(season["bondInfoDict"]),
                              "metadataOnlyIds": sorted(data["bondInfoDict"].keys() - season["bondInfoDict"].keys())},
              "turnInfoDiff": {"additionalModeIds": sorted(turns.keys() - modes.keys()), "common": common},
              "targetEnvironmentReady": False,
              "blockingReasons": [
                  "Prepared engine registry has no act3autochess implementation",
                  "Legacy builder reads AUTOCHESS_SEASON; target data uses activity.AUTOCHESS[activity][version]",
                  "act3 catalogue, economy, effects and battle semantics need a versioned implementation",
                  "act3 observation/action mappings and native comparisons have not been validated"],
              "nextChecks": [
                  "Compile version-filtered act3 data through a build adapter; never hand-edit generated data",
                  "Map added bands and bonds to their effects, characters and requirements",
                  "Validate changed mode rounds, economy, rewards and terminal conditions",
                  "Replay identical snapshots and actions against native execution"]}
    destination = WORK / "reports" / "act3-compatibility.json"
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_text(json.dumps(report, ensure_ascii=False, indent=2) + chr(10), encoding="utf-8")
    return {"report": str(destination), "targetEnvironmentReady": False,
            "bands": changes["bands"], "bonds": changes["bonds"]}


if __name__ == "__main__":
    print(json.dumps(audit(), ensure_ascii=False, indent=2))
