"""Explicit experimental scene preparation for an owned, audio-disabled worker."""
from __future__ import annotations
import argparse,concurrent.futures,hashlib,json,os
from pathlib import Path
from battle_scene_profile import build_battle_scene_profile,SCRIPT_BUNDLE_NAME

def profile_one(stage: str, name: str) -> dict:
    root=Path(stage); bundles=root/"worker_Data/StreamingAssets/AB/Windows"
    target=bundles/name; evidence_path=root/"scene-profiles"/(hashlib.sha256(name.encode()).hexdigest()+".json")
    try:
        if evidence_path.exists():
            evidence=json.loads(evidence_path.read_text())
            if hashlib.sha256(target.read_bytes()).hexdigest()!=evidence["outputSha256"]:
                raise ValueError("Previously profiled scene changed")
            return {"bundleName":name,"status":"profiled","evidence":str(evidence_path.relative_to(root)),"sceneKey":evidence["sceneKey"],"outputSha256":evidence["outputSha256"]}
        baseline=json.loads((root/"stage-manifest.json").read_text())["battleSceneProfile"]
        if name==baseline["sceneBundleName"]:
            evidence=baseline
            if hashlib.sha256(target.read_bytes()).hexdigest()!=evidence["outputSha256"]:raise ValueError("Baseline scene hash changed")
        else:
            data,evidence=build_battle_scene_profile(target.read_bytes(),(bundles/SCRIPT_BUNDLE_NAME).read_bytes(),profile="experimental-native-scene-v1",scene_bundle_name=name,script_bundle_name=SCRIPT_BUNDLE_NAME)
            temporary=target.with_name(target.name+".profile-partial");temporary.write_bytes(data);os.replace(temporary,target)
        evidence_path.parent.mkdir(exist_ok=True);evidence_path.write_text(json.dumps(evidence,indent=2),encoding="utf8")
        return {"bundleName":name,"status":"profiled","evidence":str(evidence_path.relative_to(root)),"sceneKey":evidence["sceneKey"],"outputSha256":evidence["outputSha256"]}
    except Exception as error:
        return {"bundleName":name,"status":"blocked","error":type(error).__name__+": "+str(error)}

def main():
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument("--stage",type=Path,required=True);parser.add_argument("--plan",type=Path,required=True);parser.add_argument("--workers",type=int,default=4);args=parser.parse_args()
    stage=args.stage.resolve(strict=True);manifest=json.loads((stage/"stage-manifest.json").read_text())
    if not manifest.get("audioSettingsProfile",{}).get("targetDisableAudio"):raise ValueError("Batch scene staging requires disabled native audio")
    plan=json.loads(args.plan.read_text());names=sorted({s["bundleName"] for s in plan["scenes"]});results={};counts={}
    with concurrent.futures.ProcessPoolExecutor(max_workers=max(1,min(args.workers,8))) as pool:
        jobs=[pool.submit(profile_one,str(stage),name) for name in names]
        for job in concurrent.futures.as_completed(jobs):
            value=job.result();results[value["bundleName"]]=value;counts[value["status"]]=counts.get(value["status"],0)+1
            if len(results)%50==0 or len(results)==len(jobs):print(json.dumps({"completed":len(results),"total":len(jobs),"counts":counts}),flush=True)
    catalog={"schemaVersion":1,"experimental":True,"counts":counts,"byStage":{s["stageId"]:{**s,**results[s["bundleName"]]} for s in plan["scenes"]},"missingScenes":plan["missingScenes"]}
    (stage/"scene-catalog.json").write_text(json.dumps(catalog,indent=2),encoding="utf8")
    print(json.dumps({"catalog":str(stage/"scene-catalog.json"),"counts":counts}))
if __name__=="__main__":main()
