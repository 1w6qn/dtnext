"""Run only an explicitly staged, owned worker and retain a bounded diagnostic.

This is a Unity bootstrap probe, not a battle simulator. No status is promoted
to engineReady and no replay metadata is emitted as newly computed battle data.
"""
from __future__ import annotations
import argparse
from collections import deque
from itertools import islice
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

MAX_LOG = 2 * 1024 * 1024
MAX_UNITY_LOG = 64 * 1024 * 1024
MANAGED_EXCEPTION = re.compile(r"^(?P<type>(?:[A-Za-z_]\w*\.)*(?:[A-Za-z_]\w*)?Exception):(?:\s|$)")
REPORTED_EXCEPTION = re.compile(
    r"^(?:\[[^\]\r\n]{1,80}\]|[^\r\n]{1,200}:)\s+"
    r"(?P<type>(?:[A-Za-z_]\w*\.)*(?:[A-Za-z_]\w*)?Exception):(?:\s|$)")


def _exception_heading(line, following):
    if "Exception:" not in line:
        return None
    match = MANAGED_EXCEPTION.match(line)
    if match:
        return match
    # Contextual messages contain an exception only with a managed frame.
    contextual = REPORTED_EXCEPTION.match(line)
    if contextual and re.match(r"^\s+at\s+\S", following):
        return contextual
    return None


def inspect_unity_log(lines, resource_failure_tokens=()):
    """Scan once and retain only bounded exception context and first resource error."""
    lines = iter(lines)
    window = deque(line.rstrip("\r\n") for line in islice(lines, 14))
    found = []
    resource_failure = None
    number = 0
    while window:
        number += 1
        line = window[0]
        if resource_failure is None and resource_failure_tokens:
            folded = line.lower()
            if any(token in folded for token in resource_failure_tokens):
                resource_failure = {"line": number, "details": line[:500]}
        if len(found) < 64:
            match = _exception_heading(line, window[1] if len(window) > 1 else "")
            if match:
                excerpt = [line[:1000]]
                context = list(window)
                for i, following in enumerate(context[1:13], 1):
                    next_line = context[i + 1] if i + 1 < len(context) else ""
                    if not following.strip() or _exception_heading(following, next_line):
                        break
                    excerpt.append(following[:500])
                found.append({"type": match.group("type"), "line": number,
                              "details": "\n".join(excerpt)[:4000]})
        window.popleft()
        following = next(lines, None)
        if following is not None:
            window.append(following.rstrip("\r\n"))
    return found, resource_failure


def _request_high_qos(process):
    report = {"requested": "windows-high-qos", "platform": sys.platform, "verified": False}
    if os.name != "nt":
        return {**report, "reason": "HighQoS requires native Windows process scheduling"}
    import ctypes
    from ctypes import wintypes

    class PowerThrottlingState(ctypes.Structure):
        _fields_ = [("version", wintypes.DWORD), ("control", wintypes.DWORD), ("state", wintypes.DWORD)]

    power_throttling, execution_speed = 4, 1
    try:
        api = ctypes.WinDLL("kernel32", use_last_error=True)
        read, write = api.GetProcessInformation, api.SetProcessInformation
        for fn in (read, write):
            fn.argtypes = (wintypes.HANDLE, ctypes.c_int, ctypes.POINTER(PowerThrottlingState), wintypes.DWORD)
            fn.restype = wintypes.BOOL
        handle = int(process._handle)
        settings = PowerThrottlingState(version=1)
        args = (handle, power_throttling, ctypes.byref(settings), ctypes.sizeof(settings))
        if not read(*args):
            raise ctypes.WinError(ctypes.get_last_error())
        settings.control |= execution_speed
        settings.state &= ~execution_speed
        if not write(*args):
            raise ctypes.WinError(ctypes.get_last_error())
        settings = PowerThrottlingState(version=1)
        if not read(handle, power_throttling, ctypes.byref(settings), ctypes.sizeof(settings)):
            raise ctypes.WinError(ctypes.get_last_error())
        report.update(controlMask=settings.control, stateMask=settings.state,
                      verified=bool(settings.control & execution_speed) and not (settings.state & execution_speed))
    except (AttributeError, OSError) as error:
        report["reason"] = str(error)
    return report


def run(stage: Path, output: Path, script: Path | None, timeout: int, skip_pump: bool,
        owned_process_exit: bool = False, *, max_unity_log: int = MAX_LOG,
        resource_failure_tokens=(), low_latency=False, cancel_event=None):
    if type(max_unity_log) is not int or not MAX_LOG <= max_unity_log <= MAX_UNITY_LOG:
        raise ValueError("Unity diagnostic budget must be 2..64 MiB")
    stage = stage.resolve(strict=True)
    manifest_path = stage / "stage-manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8-sig"))
    if manifest.get("schemaVersion") != 1 or manifest.get("engineReady") is not False:
        raise ValueError("An explicit isolated stage manifest is required")
    source = Path(manifest["gameDir"]).resolve(strict=True)
    if stage == source or source in stage.parents:
        raise ValueError("Cannot execute the installed client or its subdirectories")
    if Path(manifest["output"]).resolve(strict=True) != stage:
        raise ValueError("Stage manifest output differs from selected directory")
    output = output.resolve()
    if output.exists():
        raise ValueError("Output directory must not already exist")
    if output == source or source in output.parents:
        raise ValueError("Diagnostic output must not be in the installed game")
    if script is not None:
        script = script.resolve(strict=True)
        if script.stat().st_size > 1024 * 1024:
            raise ValueError("Lua script exceeds 1 MiB")
    output.mkdir(parents=True)
    native = output / "native-report.json"
    stdout = output / "stdout.log"
    unity_log = native.with_suffix(".unity.log")
    command = [str(stage / "worker.exe"), "--report", str(native),
               "--timeout-seconds", str(timeout)]
    if script is not None:
        command += ["--script", str(script)]
    if owned_process_exit:
        command += ["--owned-process-exit"]
    env = os.environ.copy()
    env.pop("DTNEXT_WORKER_SKIP_PUMP", None)
    if skip_pump:
        env["DTNEXT_WORKER_SKIP_PUMP"] = "1"
    begin = time.monotonic()
    reason = None
    # Popen returns the only process this runner is allowed to terminate.
    with stdout.open("xb") as stream:
        process = subprocess.Popen(command, cwd=stage, env=env, stdout=stream,
                                   stderr=subprocess.STDOUT,
                                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            scheduling = _request_high_qos(process) if low_latency else None
            while process.poll() is None:
                if cancel_event is not None and cancel_event.is_set():
                    reason = "cancelled"
                    process.kill()
                    break
                if time.monotonic() - begin > timeout + 5:
                    reason = "parent-timeout"
                    process.kill()
                    break
                if stdout.stat().st_size > MAX_LOG or (unity_log.exists() and unity_log.stat().st_size > max_unity_log):
                    reason = "log-limit"
                    process.kill()
                    break
                try:
                    process.wait(timeout=0.05)
                except subprocess.TimeoutExpired:
                    continue
                break
            code = process.wait(timeout=5)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)
    raw = None
    diagnostic_errors = []
    if native.exists() and native.stat().st_size <= MAX_LOG:
        try:
            raw = json.loads(native.read_text(encoding="utf-8-sig"))
            if not isinstance(raw, dict):
                diagnostic_errors.append("native report: expected JSON object")
                raw = None
        except (ValueError, OSError) as error:
            diagnostic_errors.append("native report: " + str(error)[:300])
    exceptions = []
    exception_file = native.with_suffix(".exceptions.jsonl")
    if exception_file.exists():
        if not 0 < exception_file.stat().st_size <= MAX_LOG:
            diagnostic_errors.append("Native exception report is empty or exceeds its size limit")
        else:
            for index, line in enumerate(exception_file.read_text(errors="replace").splitlines()):
                if line:
                    try:
                        entry = json.loads(line)
                        if not isinstance(entry, dict):
                            raise ValueError("expected JSON object")
                        exceptions.append(entry)
                    except ValueError as error:
                        diagnostic_errors.append(f"exception line {index + 1}: {str(error)[:300]}")
                        break
    managed = []
    resource_failure = None
    if unity_log.exists():
        if unity_log.stat().st_size > max_unity_log:
            diagnostic_errors.append("Unity log exceeds diagnostic size limit")
        else:
            with unity_log.open(encoding="utf-8", errors="replace") as stream:
                managed, resource_failure = inspect_unity_log(stream, resource_failure_tokens)
    if resource_failure_tokens and (not unity_log.exists() or unity_log.stat().st_size == 0):
        diagnostic_errors.append("Native Unity log is absent or empty")
    task_passed = code == 0 and raw is not None and raw.get("phase") == "probe" and raw.get("status") == "passed"
    passed = (task_passed and reason is None and not diagnostic_errors and
              not exceptions and not managed and resource_failure is None)
    details = raw.get("details") if raw else None
    unity_ready = bool(passed and script is None and isinstance(details, dict)
                       and isinstance(details.get("results"), list) and details["results"]
                       and details["results"][0] == "unity-object-probe-v2"
                       and isinstance(details.get("mainThreadSteps"), int)
                       and details["mainThreadSteps"] >= 2
                       and isinstance(details.get("threadId"), int) and details["threadId"] > 0
                       and details["threadId"] == raw.get("mainThreadId"))
    summary = {"schemaVersion": 1, "status": "probe-passed" if passed else "blocked",
               "unityLogByteLimit": max_unity_log,
               "unityBootstrapReady": unity_ready,
               "engineReady": False, "battleStatsProduced": False,
               "exitCode": code, "exitCodeHex":f"0x{code & 0xffffffff:08x}",
               "elapsedSeconds": round(time.monotonic() - begin, 3),
               "terminationReason": reason, "nativeReport": raw,
               "requestedShutdownMode": "owned-process-after-task" if owned_process_exit else "unity-quit",
               "taskPassed": task_passed, "managedExceptions": managed,
               "exceptions": exceptions, "diagnosticErrors": diagnostic_errors,
               "resourceFailure": resource_failure, "stage": str(stage),
               "script": str(script) if script else "built-in native object / Null graphics probe"}
    if scheduling is not None:
        summary["scheduling"] = scheduling
    if cancel_event is not None:
        summary["processId"] = process.pid
    (output / "result.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n",
                                      encoding="utf-8")
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--script", type=Path)
    parser.add_argument("--low-latency", action="store_true", help="Request Windows HighQoS for the worker process")
    parser.add_argument("--timeout", default=20, type=int, choices=range(2, 121))
    parser.add_argument("--skip-pump", action="store_true",
                        help="Diagnostic: enter Unity without any IL2CPP pump hook")
    parser.add_argument("--owned-process-exit", action="store_true",
                        help="Explicit single-job policy: exit only the worker after its completed task report")
    args = parser.parse_args()
    try:
        result = run(args.stage, args.output, args.script, args.timeout, args.skip_pump,
                     args.owned_process_exit, low_latency=args.low_latency)
    except (OSError, ValueError, KeyError, json.JSONDecodeError) as error:
        print(json.dumps({"status": "invalid", "engineReady": False, "error": str(error)}))
        return 2
    print(json.dumps({"status": result["status"], "engineReady": False,
                      "unityBootstrapReady":result["unityBootstrapReady"],
                      "exitCode": result["exitCode"], "elapsedSeconds": result["elapsedSeconds"],
                      "report": str(args.output.resolve() / "result.json")}))
    return 0 if result["status"] == "probe-passed" else 3


if __name__ == "__main__":
    raise SystemExit(main())
