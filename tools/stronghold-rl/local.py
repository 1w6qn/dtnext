"""Bounded local baseline checks; target act3 training stays explicitly gated."""
from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import math
import os
import subprocess
import sys
import time
from pathlib import Path

from bootstrap import WORK, VERSIONS, digest, prepare


HERE = Path(__file__).resolve().parent
GAME = WORK / "game"
PYROOT = GAME / "tools" / "rl" / "py"


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + chr(10), encoding="utf-8")


def artifact_dir(label):
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    path = WORK / "runs" / f"act2-{label}-{stamp}"
    path.mkdir(parents=True, exist_ok=False)
    return path


def command(args, log, timeout=180):
    env = {**os.environ, "PYTHONUTF8": "1", "PYTHONUNBUFFERED": "1",
           "PYTHONDONTWRITEBYTECODE": "1", "OMP_NUM_THREADS": "4"}
    start = time.monotonic()
    with log.open("w", encoding="utf-8") as output:
        subprocess.run([str(x) for x in args], cwd=GAME, env=env, stdout=output,
                       stderr=subprocess.STDOUT, check=True, timeout=timeout)
    return time.monotonic() - start


def assert_spec(spec):
    if spec["dataId"] != VERSIONS["baseline"]["expectedDataId"]:
        raise RuntimeError(f"Unexpected baseline dataId: {spec['dataId']}")


def smoke():
    prepare()
    out = artifact_dir("environment-smoke")
    seconds = command(["node", GAME / "tools/rl/smoke.mjs", "--matches", "2",
                       "--configs", "solo:NORMAL"], out / "node-smoke.log")
    log = (out / "node-smoke.log").read_text(encoding="utf-8")
    reports = [line for line in log.splitlines() if line.startswith(("random ", "legacy ", "teacher "))]
    if len(reports) != 3 or any("errors 0, failed 0, violations 0" not in line or "rejected 0" not in line for line in reports):
        raise RuntimeError(f"Environment smoke reported errors: {out}")
    if "teacher == legacy (survival/LP/win per seat): 2/2 matches" not in log:
        raise RuntimeError("Teacher and legacy seeded results differed")
    sys.path.insert(0, str(PYROOT))
    import numpy as np
    from spenv import AsyncPool, NodeEnv, masked_random
    envs = []
    pool = None
    batch_count = 0
    try:
        for i in range(2):
            env = NodeEnv({"envs": 2, "configs": ["solo:NORMAL"], "seed": 9100000 + i * 1000,
                           "obsVersion": 3, "check": True})
            envs.append(env)
            assert_spec(env.spec)
        pool = AsyncPool(envs)
        pool.reset()
        rng = np.random.default_rng(7)
        seen = [0, 0]
        while min(seen) < 8:
            batches = list(pool.poll(timeout=30))
            if not batches:
                raise RuntimeError("Timed out waiting for a Node batch")
            for i, batch in batches:
                if batch.errors or batch.rejected or batch.violations or not np.isfinite(batch.obs).all():
                    raise RuntimeError("Node batch reported errors or non-finite observations")
                seen[i] += 1
                batch_count += 1
                # Interleave synchronous control messages to exercise exclusive pipe ownership.
                if seen[i] == 3:
                    envs[i].set_configs(["solo:NORMAL"])
                    envs[i].stats()
                pool.step(i, masked_random(batch.mask, rng))
        spec = envs[0].spec
    finally:
        if pool is not None:
            pool.close()
        else:
            for env in envs:
                env.close()
    result = {"status": "passed", "activity": "act2autochess", "targetEnvironmentReady": False,
              "dataId": spec["dataId"], "observationDim": spec["dim"],
              "actions": spec["actions"], "nodeSmokeSeconds": seconds,
              "pythonPipeBatches": batch_count, "ownedNodeExitCodes": [e.p.poll() for e in envs]}
    write_json(out / "result.json", result)
    return {**result, "output": str(out)}


def tree_fingerprint():
    files = {}
    for name in ("data", "packs", "plugins", "schemas", "server", "shared", "tools/rl"):
        for path in sorted((GAME / name).rglob("*")):
            if path.is_file() and "__pycache__" not in path.parts:
                files[path.relative_to(GAME).as_posix()] = digest(path)
    raw = json.dumps(files, sort_keys=True, separators=(",", ":")).encode()
    return {"sha256": hashlib.sha256(raw).hexdigest(), "files": files}


def train(activity, max_steps):
    if activity != VERSIONS["baseline"]["activity"]:
        raise SystemExit("act3 training is blocked: a validated act3 environment is not implemented. Run audit first.")
    if not 8192 <= max_steps <= 100000:
        raise SystemExit("This local baseline command accepts 8192..100000 steps")
    prepare()
    import numpy as np
    import torch
    if not torch.cuda.is_available():
        raise RuntimeError("CUDA is required for this GPU baseline check")
    sys.path.insert(0, str(PYROOT))
    from model import SPNet, param_count, save
    from spenv import NodeEnv
    out = artifact_dir("ppo")
    env = NodeEnv({"envs": 1, "configs": ["solo:NORMAL"], "seed": 123, "obsVersion": 3})
    try:
        spec = env.spec
        assert_spec(spec)
    finally:
        env.close()
    torch.manual_seed(7)
    net = SPNet(spec)
    initial = out / "random-init.pt"
    save(initial, net, {"init": "random-local-smoke", "seed": 7})
    manifest = {"activity": activity, "targetEnvironmentReady": False, "init": "random",
                "purpose": "Validate local PPO mechanics, not policy quality or act3 support",
                "versions": VERSIONS, "spec": spec, "parameters": param_count(net),
                "python": sys.version, "torch": torch.__version__, "numpy": np.__version__,
                "gpu": torch.cuda.get_device_name(), "tree": tree_fingerprint()}
    write_json(out / "manifest.json", manifest)
    result_dir = out / "upstream"
    args = [sys.executable, HERE / "train_entry.py", out / "runtime.json",
            "--init", initial, "--out", result_dir, "--device", "cuda",
            "--procs", "2", "--envs", "8", "--rollout", "4096", "--minibatch", "256",
            "--max-steps", str(max_steps), "--hours", "0.15", "--epochs", "1",
            "--bc-kl", "0", "--check", "--ckpt-every", "1000000000",
            "--eval-every", "1000000000", "--curriculum", "fixed", "--mix", "hard1",
            "--eval-configs", "solo:HARD",
            "--eval-matches", "2", "--eval-chunks", "1", "--legacy-mates", "0",
            "--mem-frac", "0.4", "--hist-every", "1000"]
    write_json(out / "command.json", [str(x) for x in args])
    seconds = command(args, out / "trainer.log", timeout=660)
    events = [json.loads(line) for line in (result_dir / "train.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
    updates = [x for x in events if x.get("event") == "update"]
    if not updates or not any(x.get("event") == "end" for x in events):
        raise RuntimeError("Trainer did not complete a PPO update and clean end")
    for update in updates:
        if any(update.get(key, 0) for key in ("env_errors", "env_rejected", "env_violations")):
            raise RuntimeError("Trainer reported environment errors, rejections or violations")
        if any(not math.isfinite(update[key]) for key in ("pg", "vloss", "ent", "kl") if key in update):
            raise RuntimeError("PPO losses or diagnostics became non-finite")
    final = torch.load(result_dir / "model-last.pt", map_location="cpu", weights_only=True)
    state = net.state_dict()
    deltas = {name: float((value - state[name]).abs().max()) for name, value in final["state"].items()}
    if not all(math.isfinite(value) for value in deltas.values()):
        raise RuntimeError("Checkpoint contains non-finite weights")
    policy_delta = max(value for name, value in deltas.items() if not name.startswith("value."))
    if policy_delta == 0:
        raise RuntimeError("No policy weights changed")
    evaluations = list(result_dir.glob("eval-*.json"))
    if len(evaluations) != 1:
        raise RuntimeError("Final baseline evaluation is missing or ambiguous")
    evaluation = json.loads(evaluations[0].read_text(encoding="utf-8"))
    configs = evaluation.get("configs", {})
    if not configs or any(c["matches"] < 2 or c["errors"] or c["rejected"] for c in configs.values()):
        raise RuntimeError("Final evaluation was incomplete or reported environment errors")
    runtime = json.loads((out / "runtime.json").read_text(encoding="utf-8"))
    if any(code != 0 for code in runtime["nodeExitCodes"]):
        raise RuntimeError("An owned training environment exited unsuccessfully")
    result = {"status": "passed", "activity": activity, "targetEnvironmentReady": False,
              "purpose": manifest["purpose"], "steps": final["steps"], "updates": len(updates),
              "parameters": manifest["parameters"], "seconds": seconds,
              "maxPolicyWeightDelta": policy_delta, "lastUpdate": updates[-1],
              "evaluation": evaluation, "runtime": runtime}
    write_json(out / "result.json", result)
    return {k: v for k, v in {**result, "output": str(out)}.items() if k != "evaluation"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("smoke")
    sub.add_parser("audit")
    sub.add_parser("compile-act3")
    sub.add_parser("fetch-act3-runtime")
    sub.add_parser("compile-act3-roster")
    sub.add_parser("probe-act3-bodies")
    trigger_compile = sub.add_parser("compile-act3-triggers")
    trigger_compile.add_argument("--native-defaults", action="store_true")
    trigger_probe = sub.add_parser("probe-act3-triggers")
    trigger_probe.add_argument("--experimental", action="store_true")
    for name in ("native-status", "native-capture"):
        native = sub.add_parser(name)
        native.add_argument("--bridge-exe")
        native.add_argument("--pipe", default=r"\\.\pipe\dtnext-il2cpp-bridge")
        native.add_argument("--timeout-ms", type=int, default=10000)
    training = sub.add_parser("train")
    training.add_argument("--activity", required=True, choices=["act2autochess", "act3autochess"])
    training.add_argument("--max-steps", type=int, default=8192)
    args = parser.parse_args()
    if args.command in ("native-status", "native-capture"):
        from native_client import status, capture, NativeSnapshotError
        from native_transport import NativeTransportError
        try:
            result = {"native-status": status, "native-capture": capture}[args.command](
                args.bridge_exe, args.pipe, args.timeout_ms)
        except (NativeTransportError, NativeSnapshotError) as error:
            disconnected = isinstance(error, NativeTransportError)
            failure = {"status": "disconnected" if disconnected else "capture-rejected",
                       "nativeTrainingReady": False, "trainingAllowed": False,
                       "error": str(error)[:1024]}
            if disconnected:
                failure["nativeClientConnected"] = False
            print(json.dumps(failure, ensure_ascii=True, indent=2))
            raise SystemExit(2) from None
    elif args.command in ("compile-act3-triggers", "probe-act3-triggers"):
        from act3_trigger_pipeline import compile_triggers, probe_triggers
        result = compile_triggers(args.native_defaults) if args.command == "compile-act3-triggers" else probe_triggers(args.experimental)
    elif args.command in ("fetch-act3-runtime", "compile-act3-roster", "probe-act3-bodies"):
        from act3_runtime import fetch_inputs, compile_roster, probe_bodies
        result = {"fetch-act3-runtime": fetch_inputs, "compile-act3-roster": compile_roster,
                  "probe-act3-bodies": probe_bodies}[args.command]()
    elif args.command == "compile-act3":
        from compile_act3 import compile_catalogue
        result = compile_catalogue()
    elif args.command == "audit":
        from audit_act3 import audit
        result = audit()
    elif args.command == "smoke":
        result = smoke()
    else:
        result = train(args.activity, args.max_steps)
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
