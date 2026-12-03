"""Serial JSONL worker dedicated to native Regulation training data."""

import argparse
import json
from pathlib import Path
import re
import sys

from native_training import (
    DEFAULT_PIPE, NativeBridge, NativeTransportError, learn_pairs, observe_shop, validate_endpoint,
)
from native_wave_import import import_rounds
from offline_battle import probe as probe_offline_battle, probe_m01_scene

SCHEMA = "dtnext-stronghold-native-worker-v1"
REQUEST_LIMIT = 4096
ARTIFACT = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,119}\.jsonl?")
REQUEST_ID = re.compile(r"[A-Za-z0-9_.-]{1,80}")
DEVICE = re.compile(r"(?:CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])", re.IGNORECASE)
OPERATIONS = {
    "describe": set(),
    "observeShop": {"output"},
    "importRounds": {"capture", "output"},
    "probeOfflineRound": {"output", "seed"},
    "probeOfflineScene": {"output", "mode", "snapshot"},
    "runOfflineTrainingBattle": {"output"},
    "runOfflineRegulationBattle": {"output", "snapshot"},
    "learnShop": {"pairs", "output", "seed"},
    "close": set(),
}


def artifact(directory, name, suffix):
    if (not isinstance(name, str) or not ARTIFACT.fullmatch(name) or not name.endswith(suffix)
            or DEVICE.fullmatch(name.split(".", 1)[0])):
        raise ValueError(f"expected a simple artifact filename ending in {suffix}")
    path = directory / name
    if path.resolve() != path:
        raise ValueError("artifact links are not allowed")
    return path


def request_from(raw):
    def unique(items):
        result = {}
        for key, value in items:
            if key in result:
                raise ValueError("duplicate request field")
            result[key] = value
        return result

    row = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
    if not isinstance(row, dict):
        raise ValueError("expected a request object")
    return row


class Worker:
    def __init__(self, directory, wave_dir, endpoint, executable, timeout_ms, offline=None):
        self.directory = directory
        self.wave_dir = wave_dir
        self.endpoint = endpoint
        self.executable = executable
        self.timeout_ms = timeout_ms
        self.bridge = None
        self.offline = offline

    def close(self):
        if self.bridge is not None:
            bridge, self.bridge = self.bridge, None
            bridge.close()

    def output(self, name):
        path = artifact(self.directory, name, ".json")
        if path.exists():
            raise FileExistsError("output already exists")
        return path

    def dispatch(self, row):
        op = row.get("op")
        if not isinstance(op, str) or op not in OPERATIONS:
            raise ValueError("unsupported operation")
        if row.keys() - {"id", "op"} - OPERATIONS[op]:
            raise ValueError("unexpected operation field")
        if op == "describe":
            return {"schema": SCHEMA, "activity": "act3autochess", "version": "V3_1",
                    "mode": "mode_single_funny", "operations": sorted(OPERATIONS),
                    "bridgeConfigured": self.executable is not None,
                    "waveFixturesConfigured": self.wave_dir is not None,
                    "offlineRoundProbeConfigured": self.offline is not None and all(self.offline[:3]),
                    "offlineSceneProbeConfigured": self.offline is not None,
                    "gameplayActions": False, "battlePolicyTraining": False}
        if op == "close":
            self.close()
            return {"closed": True}
        output = self.output(row["output"])
        if op == "observeShop":
            if self.executable is None:
                raise ValueError("observeShop requires an explicit local endpoint and bridge executable")
            try:
                if self.bridge is None:
                    self.bridge = NativeBridge(self.executable, pipe=DEFAULT_PIPE, timeout_ms=self.timeout_ms)
                result = observe_shop(self.bridge, self.endpoint, self.timeout_ms, output)
            except NativeTransportError:
                self.close()
                raise
            return dict(result, artifact=output.name) if result["recorded"] else result
        if op in ("probeOfflineScene", "runOfflineTrainingBattle", "runOfflineRegulationBattle"):
            if self.offline is None:
                raise ValueError(f"{op} requires --offline-stage")
            mode = "regulation" if op == "runOfflineRegulationBattle" else row.get("mode", "training")
            if mode not in ("training", "regulation"):
                raise ValueError("mode must be training or regulation")
            snapshot = artifact(self.directory, row["snapshot"], ".json") if "snapshot" in row else None
            stage, _, _, resource_index = self.offline
            return {"artifact": output.name,
                    **probe_m01_scene(stage, output, training=mode == "training",
                                      run_battle=op != "probeOfflineScene", resource_index=resource_index,
                                      snapshot=snapshot)}
        if op == "probeOfflineRound":
            if self.offline is None or not all(self.offline[:3]):
                raise ValueError("probeOfflineRound requires --offline-stage, --env, --package and --wave-dir")
            stage, env, package, resource_index = self.offline
            return {"artifact": output.name,
                    **probe_offline_battle(stage, env, package, self.wave_dir, row.get("seed", 4139), output,
                                           resource_index=resource_index)}
        if op == "importRounds":
            if self.wave_dir is None:
                raise ValueError("importRounds requires pinned wave fixtures")
            capture = artifact(self.directory, row["capture"], ".jsonl")
            return {"artifact": output.name, **import_rounds(capture, self.wave_dir, output),
                    "trainingReady": False}
        seed = row.get("seed", 4139)
        if type(seed) is not int or not -(2**63) <= seed < 2**63:
            raise ValueError("seed must be a signed 64-bit integer")
        pairs = artifact(self.directory, row["pairs"], ".json")
        summary = learn_pairs(pairs, output, seed,
                              resolve_capture=lambda name: artifact(self.directory, name, ".json"))
        return {"artifact": output.name, "metric": "manual-demonstration-agreement-not-winrate", **summary}


def serve(worker, stream, send):
    while raw := stream.readline(REQUEST_LIMIT + 1):
        if len(raw) > REQUEST_LIMIT or not raw.endswith(b"\n"):
            send({"id": None, "ok": False, "error": "oversized or incomplete request line; worker stopped"})
            return 2
        request_id = None
        try:
            row = request_from(raw)
            candidate = row.get("id")
            if not isinstance(candidate, str) or not REQUEST_ID.fullmatch(candidate):
                raise ValueError("request id must contain 1..80 ASCII letters, digits, dots, hyphens or underscores")
            request_id = candidate
            value = worker.dispatch(row)
        except (OSError, ValueError, TypeError, KeyError, AttributeError, RecursionError, NativeTransportError) as error:
            send({"id": request_id, "ok": False, "error": str(error)[:300]})
            continue
        send({"id": request_id, "ok": True, "value": value})
        if row["op"] == "close":
            break
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work-dir", required=True, type=Path)
    parser.add_argument("--wave-dir", type=Path)
    parser.add_argument("--endpoint")
    parser.add_argument("--bridge-exe", type=Path)
    parser.add_argument("--offline-stage", type=Path)
    parser.add_argument("--resource-index", type=Path, help="Published Windows hot update list for the M01 resource audit")
    parser.add_argument("--env", type=Path, help="Rust Stronghold environment executable")
    parser.add_argument("--package", type=Path)
    parser.add_argument("--timeout-ms", type=int, default=4000)
    args = parser.parse_args()
    directory = args.work_dir.resolve()
    waves = args.wave_dir.resolve() if args.wave_dir else None
    bridge = args.bridge_exe.resolve() if args.bridge_exe else None
    if not directory.is_dir():
        parser.error("--work-dir must be an existing directory")
    if waves is not None and not waves.is_dir():
        parser.error("--wave-dir must be an existing directory")
    if (bridge is None) != (args.endpoint is None):
        parser.error("--endpoint and --bridge-exe must be provided together")
    if not 100 <= args.timeout_ms <= 10000:
        parser.error("--timeout-ms must be 100..10000")
    if bridge is not None:
        try:
            validate_endpoint(args.endpoint)
        except ValueError as error:
            parser.error(str(error))
        if not bridge.is_file():
            parser.error("--bridge-exe does not exist")
    offline = (args.offline_stage, args.env, args.package)
    if (args.env is not None or args.package is not None) and (not all(offline) or waves is None):
        parser.error("--offline-stage, --env, --package and --wave-dir are required together")
    if args.resource_index is not None and args.offline_stage is None:
        parser.error("--resource-index requires --offline-stage")
    worker = Worker(directory, waves, args.endpoint, bridge, args.timeout_ms,
                    (*offline, args.resource_index) if args.offline_stage is not None else None)
    try:
        return serve(worker, sys.stdin.buffer, lambda row: print(json.dumps(row, allow_nan=False), flush=True))
    finally:
        worker.close()


if __name__ == "__main__":
    raise SystemExit(main())
