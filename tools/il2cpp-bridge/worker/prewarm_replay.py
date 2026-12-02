"""Prewarm one isolated player, then dispatch one validated prepared Journal as data."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import shutil
import tempfile
import threading
import time
from uuid import UUID, uuid4

from replay_batch import battle_program


def _native_temp():
    if os.name != "nt":
        return None
    # The staged player can run at low integrity. Resolve LocalLow even when
    # the calling application redirects the Windows profile folders.
    import ctypes
    folder_id = ctypes.create_string_buffer(UUID("a520a1a4-1780-4ff6-bd18-167343c5af16").bytes_le)
    path = ctypes.c_wchar_p()
    err = ctypes.windll.shell32.SHGetKnownFolderPath(ctypes.byref(folder_id), 0, None, ctypes.byref(path))
    if err:
        raise OSError(f"Cannot locate the worker's LocalLow folder (HRESULT 0x{err & 0xffffffff:08x})")
    try:
        folder = Path(path.value) / "Temp"
        folder.mkdir(parents=True, exist_ok=True)
        return folder
    finally:
        ctypes.windll.ole32.CoTaskMemFree(path)


def _publish(path, data):
    partial = path.with_suffix(path.suffix + ".partial")
    with partial.open("xb") as stream:
        stream.write(data)
    os.replace(partial, path)


def _json_bytes(value):
    return (json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode("utf8")


def _envelope(token, task):
    bindings = task["bindings"]
    fields = (token, task["requestSha256"], bindings["stageId"], bindings["levelId"], bindings.get("sceneKey", ""),
              bindings["journalJson"], bindings["advancedJson"], str(task["ticks"]),
              "1" if bindings.get("predefinedSquad") else "0")
    encoded = [value.encode("utf8") for value in fields]
    return b"DTNEXT-REPLAY-1\n" + b"".join(str(len(value)).encode("ascii") + b"\n" + value for value in encoded)


def _program(api, scratch, token, batch_ticks, presentation_profile, experimental):
    # No request data is available when the trusted Lua program is fixed.
    bindings = dict(stageId="", levelId="", journalJson="", advancedJson="")
    if experimental:
        bindings["sceneKey"] = ""  # Enable the common native scene-accessor bootstrap.
    cap = api.EXPERIMENTAL_MAX_TICKS if experimental else api.DEFAULT_MAX_TICKS
    source = api.make_script(bindings, scratch / "native-result.json", cap, batch_ticks, "full", presentation_profile)
    template = (Path(__file__).resolve().parents[1] / "lua/worker/prewarm.lua").read_text(encoding="utf8")
    program = (battle_program(source, batch=False) + "local prewarmRoot=" + api.lua_string(scratch.as_posix())
               + "\nlocal prewarmToken=" + api.lua_string(token)
               + f"\nlocal prewarmMaxBytes={api.MAX_SCRIPT_BYTES}\nlocal prewarmTickCap={cap}\n" + template)
    api._need(len(program.encode("utf8")) <= api.MAX_SCRIPT_BYTES, "Prewarm program exceeds the native script budget")
    return program.encode("utf8")


def _collect_probe(api, scratch, root, probe):
    source = scratch / "probe"
    target = root / "probe"
    target.mkdir()
    for name in ("native-report.json", "native-report.unity.log", "native-report.exceptions.jsonl", "stdout.log"):
        path = source / name
        api._no_reparse(path)
        if path.is_file():
            shutil.copyfile(path, target / name)
    probe["script"] = str(root / "prewarm.lua")
    _publish(target / "result.json", _json_bytes(probe))
    return target


def run(api, stage, request_file, output, *, timeout=None, max_ticks=None, batch_ticks=120, db_profile="full",
        presentation_profile="full", experimental=False, low_latency=False, wait_seconds=30, cancel_event=None):
    """Wait for one named JSON file. Producers may atomically rename it after output/ready.json appears."""
    started = time.monotonic()
    deadline = 120 if timeout is None else timeout
    api._need(api._integer(deadline, 2, api.EXPERIMENTAL_MAX_TIMEOUT if experimental else 120)
              and api._integer(wait_seconds, 1, api.EXPERIMENTAL_MAX_TIMEOUT), "Invalid prewarm wall or input deadline")
    api._need(db_profile == "full" and presentation_profile in api.PRESENTATION_PROFILES
              and (not experimental or presentation_profile == "minimal") and api._integer(batch_ticks, 1, 240),
              "Prewarm requires full DB and the normal presentation/tick settings for the selected mode")
    api._need(max_ticks is None or api._integer(max_ticks, 4, api.EXPERIMENTAL_MAX_TICKS if experimental else api.DEFAULT_MAX_TICKS),
              "Invalid prewarm tick budget")
    stage, source, root = (Path(path).absolute() for path in (stage, request_file, output))
    for path in (stage, source, root):
        api._no_reparse(path)
    stage, source, root = stage.resolve(strict=True), source.resolve(), root.resolve()
    source_at_start = source.is_file()
    api._need(not source.exists() or source_at_start, "Prepared request path must be a file")
    manifest, game = api._stage(stage)
    api._verify_presentation_stage(stage, manifest, presentation_profile)
    api._need(not root.exists() and all(root != home and home not in root.parents and root not in home.parents
              for home in (stage, game)), "Prewarm requires a new output directory separate from the game and worker")
    api._need(source != root and (root not in source.parents or source == root / "request.json"),
              "Use an external prepared input path or the new output directory's request.json")
    root.mkdir(parents=True)
    received = ready = dispatched = None
    token = uuid4().hex
    result = {"schemaVersion": 1, "source": "native-il2cpp", "status": "blocked", "completed": False, "battleStatsProduced": False}
    with tempfile.TemporaryDirectory(prefix="dtnext-prewarm-", dir=_native_temp(), ignore_cleanup_errors=True) as temporary:
        scratch = Path(temporary).resolve()
        program = _program(api, scratch, token, batch_ticks, presentation_profile, experimental)
        (root / "prewarm.lua").write_bytes(program)
        (scratch / "prewarm.lua").write_bytes(program)
        cancel = threading.Event()
        job = wire = failure = None
        log_limit = (api.RUNNER.MAX_UNITY_LOG if deadline > 120 else 32 * 1024 * 1024) if experimental else api.RUNNER.MAX_LOG
        with ThreadPoolExecutor(max_workers=1) as pool:
            future = pool.submit(api.RUNNER.run, stage, scratch / "probe", scratch / "prewarm.lua", deadline, False, True,
                                 max_unity_log=log_limit,
                                 resource_failure_tokens=api.RESOURCE_FAILURES, low_latency=low_latency, cancel_event=cancel)
            try:
                while not future.done():
                    if cancel_event is not None and cancel_event.is_set():
                        raise ValueError("Prewarm cancelled by caller")
                    if ready is None and (scratch / "ready.json").is_file():
                        marker = api._json(api._read(scratch / "ready.json", 2048))
                        api._need(isinstance(marker, dict) and marker.get("schemaVersion") == 1
                                  and marker.get("session") == token and marker.get("phase") == "ready"
                                  and marker.get("dbProfile") == "full" and marker.get("configured") == marker.get("retained")
                                  and api._integer(marker.get("retained"), 1, 128)
                                  and api._integer(marker.get("initialized"), 1, marker["retained"]), "Invalid native prewarm readiness")
                        ready = time.monotonic()
                        _publish(root / "ready.json", _json_bytes(marker))
                    if job is None and source.is_file():
                        received = started if source_at_start else time.monotonic()
                        raw = api._read(source, api.MAX_REQUEST_BYTES)
                        _publish(root / "prepared-request.json", raw)
                        job = api._replay_job(stage, raw, root / "case", deadline, max_ticks, batch_ticks, db_profile,
                                              presentation_profile, experimental=experimental)
                        task = next(job)
                        wire = _envelope(token, task)
                        api._need(len(wire) <= api.MAX_SCRIPT_BYTES, "Prepared replay exceeds the data envelope budget")
                    if ready is not None and job is not None and dispatched is None:
                        _publish(scratch / "dispatch.bin", wire)
                        dispatched = time.monotonic()
                    if ready is not None and received is None and time.monotonic() - ready >= wait_seconds:
                        raise ValueError("Prewarm input deadline exceeded")
                    cancel.wait(0.01)
            except (ValueError, OSError, KeyError, RecursionError, KeyboardInterrupt) as error:
                failure = str(error) or "Prewarm cancelled by caller"
            finally:
                if not future.done():
                    cancel.set()
            try:
                probe = future.result()
            except (ValueError, OSError) as error:
                failure = failure or "Failed to start or collect the prewarmed worker: " + str(error)
                probe = {"schemaVersion": 1, "status": "blocked", "taskPassed": False, "diagnosticErrors": [failure]}
        probe_dir = _collect_probe(api, scratch, root, probe)
        witness_path = scratch / "input-witness.bin"
        witness_ok = False
        if wire is not None and witness_path.is_file():
            try:
                witness = api._read(witness_path, api.MAX_SCRIPT_BYTES)
                _publish(root / "input-witness.bin", witness)
                witness_ok = witness == wire
            except (ValueError, OSError) as error:
                failure = failure or "Invalid native prewarm witness: " + str(error)
        if dispatched is not None and job is not None:
            if probe.get("status") == "probe-passed" and (failure or not witness_ok):
                failure = failure or "Native prewarm witness differs from the validated prepared inputs"
                probe = dict(probe, status="blocked", diagnosticErrors=[*probe["diagnosticErrors"], failure])
                (probe_dir / "result.json").write_bytes(_json_bytes(probe))
            native = scratch / "native-result.json"
            if native.is_file():
                _publish(task["output"] / "native-result.json", api._read(native, api.MAX_RESULT_BYTES))
            result = api._finish_replay(job, probe, probe_dir, 0)
        elif failure is None:
            failure = "Native worker stopped before the prepared request was dispatched"
        if failure:
            result["error"] = failure
        result["probeReport"] = str(probe_dir / "result.json")
    ended = time.monotonic()
    result["prewarm"] = {"prepareToReadySeconds": None if ready is None else round(ready - started, 4),
                         "requestToResultSeconds": None if received is None else round(ended - received, 4),
                         "totalSeconds": round(ended - started, 4), "inputWitnessMatched": witness_ok}
    _publish(root / "result.json", _json_bytes(result))
    return result
