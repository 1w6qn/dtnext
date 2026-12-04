"""Line-delimited request/reply transport for the preparation and wave environments."""
import json
import subprocess
from contextlib import contextmanager


@contextmanager
def environment(binary, package, wave_dir=None):
    command = [str(binary.resolve()), "--package", str(package.resolve())]
    if wave_dir is not None:
        command.extend(["--wave-dir", str(wave_dir.resolve())])
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
        def call(op, **args):
            line = json.dumps({"op": op, **args}, ensure_ascii=False).encode("utf-8")
            if len(line) > 4096:
                raise ValueError("request exceeds the environment limit of 4096 bytes")
            try:
                process.stdin.write(line + b"\n")
                process.stdin.flush()
                reply = process.stdout.readline()
            except OSError as error:
                raise RuntimeError(f"environment pipe failed (exit={process.poll()}): {error}") from error
            if not reply:
                raise RuntimeError(f"environment closed (exit={process.poll()})")
            try:
                response = json.loads(reply)
            except (UnicodeDecodeError, json.JSONDecodeError) as error:
                raise RuntimeError(f"invalid JSON reply to {op}") from error
            if not isinstance(response, dict) or type(response.get("ok")) is not bool:
                raise RuntimeError(f"invalid reply to {op}: missing success flag")
            if not response["ok"]:
                raise RuntimeError(response.get("error", f"environment rejected {op}"))
            if "value" not in response:
                raise RuntimeError(f"invalid reply to {op}: missing value")
            return response["value"]

        try:
            yield call, call("describe")
        finally:
            try:
                process.stdin.close()
            except BrokenPipeError:
                pass
            finally:
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
