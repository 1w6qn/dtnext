"""Fetch pinned research inputs without running upstream setup scripts."""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import stat
import subprocess
import urllib.request
import uuid
import venv
import zipfile
from pathlib import Path, PurePosixPath


REPO = Path(__file__).resolve().parents[2]
WORK = Path(__file__).resolve().parent / ".work"
VERSIONS = json.loads(Path(__file__).with_name("versions.json").read_text(encoding="utf-8"))
MAX_DOWNLOAD = 384 * 1024 * 1024
MAX_EXPANDED = 1024 * 1024 * 1024


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def download(url: str, destination: Path) -> dict:
    receipt = destination.with_name(destination.name + ".provenance.json")
    if destination.exists():
        if not receipt.is_file():
            raise RuntimeError(f"Existing input has no provenance receipt: {destination}")
        saved = json.loads(receipt.read_text(encoding="utf-8"))
        if saved["url"] != url or saved["sha256"] != digest(destination):
            raise RuntimeError(f"Existing input differs from its receipt: {destination}")
        return saved
    destination.parent.mkdir(parents=True, exist_ok=True)
    partial = destination.with_name(destination.name + ".partial")
    if partial.exists():
        raise RuntimeError(f"Incomplete prior download requires inspection: {partial}")
    request = urllib.request.Request(url, headers={"User-Agent": "DoctorateNext-local-rl"})
    size = 0
    with urllib.request.urlopen(request, timeout=120) as response, partial.open("xb") as output:
        while block := response.read(1024 * 1024):
            size += len(block)
            if size > MAX_DOWNLOAD:
                raise RuntimeError("Download exceeded the explicit size budget")
            output.write(block)
    partial.rename(destination)
    saved = {"url": url, "sha256": digest(destination), "bytes": size}
    receipt.write_text(json.dumps(saved, indent=2) + chr(10), encoding="utf-8")
    return saved


def extract(archive: Path, destination: Path, prefix: str) -> None:
    receipt = destination / ".doctorate-source.json"
    expected = {"archiveSha256": digest(archive), "prefix": prefix}
    if destination.exists():
        if not receipt.is_file() or json.loads(receipt.read_text(encoding="utf-8")) != expected:
            raise RuntimeError(f"Refusing to reuse an unverified source directory: {destination}")
        return
    destination.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive) as zipped:
        members = zipped.infolist()
        if len(members) > 50000 or sum(x.file_size for x in members) > MAX_EXPANDED:
            raise RuntimeError("Archive exceeds the extraction budget")
        for member in members:
            path = PurePosixPath(member.filename)
            mode = member.external_attr >> 16
            if (not path.parts or path.parts[0] != prefix or path.is_absolute()
                    or ".." in path.parts or chr(92) in member.filename
                    or stat.S_ISLNK(mode)):
                raise RuntimeError(f"Unsafe archive member: {member.filename}")
        # Normal inherited Windows ACLs are needed by later sandboxed processes.
        temporary = destination.parent / ("extract-" + uuid.uuid4().hex)
        temporary.mkdir()
        zipped.extractall(temporary)
        source = temporary / prefix
        (source / receipt.name).write_text(json.dumps(expected, indent=2) + chr(10), encoding="utf-8")
        source.rename(destination)
        temporary.rmdir()


def fetch() -> dict:
    baseline, target = VERSIONS["baseline"], VERSIONS["target"]
    result = {"schema": VERSIONS["schema"], "inputs": {}}
    for label, repository, commit in (
        ("rl", baseline["rlRepository"], baseline["rlCommit"]),
        ("game", baseline["gameRepository"], baseline["gameCommit"]),
    ):
        archive = WORK / "downloads" / f"{label}-{commit}.zip"
        provenance = download(f"https://codeload.github.com/{repository}/zip/{commit}", archive)
        extract(archive, WORK / "sources" / label, f"{repository.split('/')[-1]}-{commit}")
        result["inputs"][label] = {"repository": repository, "commit": commit, **provenance}
        print(f"Fetched {label}: {provenance['bytes']} bytes", flush=True)
    activity = WORK / "data" / "act3" / "activity_table.json"
    url = (f"https://raw.githubusercontent.com/{target['dataRepository']}/"
           f"{target['dataCommit']}/{target['activityTable']}")
    result["inputs"]["targetActivity"] = download(url, activity)
    output = WORK / "inputs.json"
    output.write_text(json.dumps(result, indent=2) + chr(10), encoding="utf-8")
    return {"inputs": str(output), "targetDataDownloaded": True, "targetEnvironmentReady": False}


def replace_once(path: Path, old: str, new: str) -> None:
    text = path.read_text(encoding="utf-8")
    if text.count(old) != 1:
        raise RuntimeError(f"Platform patch target drifted: {path.name}: {old[:70]}")
    path.write_text(text.replace(old, new), encoding="utf-8", newline=chr(10))


def prepare() -> dict:
    inputs = json.loads((WORK / "inputs.json").read_text(encoding="utf-8"))["inputs"]
    for label, key in (("rl", "rlCommit"), ("game", "gameCommit")):
        if inputs[label]["commit"] != VERSIONS["baseline"][key]:
            raise RuntimeError(f"Fetched {label} does not match versions.json")
    game = WORK / "game"
    receipt = WORK / "prepared.json"
    if game.exists():
        if not receipt.is_file():
            raise RuntimeError("Existing game directory has no preparation receipt; inspect before retrying")
        saved = json.loads(receipt.read_text(encoding="utf-8"))
        for relative, sha in saved["modifiedFiles"].items():
            if digest(game / relative) != sha:
                raise RuntimeError(f"Prepared file drifted: {relative}")
        if saved.get("runtimePatchVersion", 1) == 1:
            # Upgrade only a verified, tool-owned v1 workspace; retain old runs.
            python_root = game / "tools" / "rl" / "py"
            fix_eval_unregister(python_root / "eval.py")
            shutil.copy2(Path(__file__).with_name("windows_pool.py"), python_root / "windows_pool.py")
            for filename in ("eval.py", "windows_pool.py"):
                path = python_root / filename
                saved["modifiedFiles"][path.relative_to(game).as_posix()] = digest(path)
            saved["runtimePatchVersion"] = 2
            receipt.write_text(json.dumps(saved, indent=2) + chr(10), encoding="utf-8")
        return saved
    if not (WORK / "inputs.json").is_file():
        raise RuntimeError("Run fetch first")
    sources = WORK / "sources"
    shutil.copytree(sources / "game", game)
    old_rl = game / "tools" / "rl"
    if old_rl.exists():
        old_rl.rename(WORK / "original-tools-rl")
    shutil.copytree(sources / "rl" / "rl", old_rl)
    patches = []
    directory = game.relative_to(REPO).as_posix()
    for path in sorted((sources / "rl" / "patches").glob("*.patch")):
        for line in path.read_text(encoding="utf-8").splitlines():
            if line.startswith("+++ " ) and not line.startswith("+++ b/server/"):
                raise RuntimeError(f"Unexpected upstream patch path: {line}")
        command = ["git", "apply", f"--directory={directory}"]
        subprocess.run([*command, "--check", str(path)], cwd=REPO, check=True)
        subprocess.run([*command, str(path)], cwd=REPO, check=True)
        patches.append({"name": path.name, "sha256": digest(path)})
    python_root = old_rl / "py"
    shutil.copy2(Path(__file__).with_name("windows_pool.py"), python_root / "windows_pool.py")
    shutil.copy2(Path(__file__).with_name("runtime_compat.py"), python_root / "runtime_compat.py")
    spenv = python_root / "spenv.py"
    with spenv.open("a", encoding="utf-8") as stream:
        stream.write(chr(10) + "if os.name == 'nt':" + chr(10) + "    from windows_pool import AsyncPool" + chr(10))
    train = python_root / "train_ppo.py"
    replace_once(train, "from tb import Board, TYPES", "from tb import Board, TYPES" + chr(10) + "from runtime_compat import cpu_affinity")
    text = train.read_text(encoding="utf-8")
    if text.count("os.sched_getaffinity(0)") != 3:
        raise RuntimeError("Unexpected affinity call sites")
    train.write_text(text.replace("os.sched_getaffinity(0)", "cpu_affinity()"), encoding="utf-8", newline=chr(10))
    replace_once(train, "preexec_fn=lambda: os.sched_setaffinity(0, full_cpus)",
                 "**({} if os.name == 'nt' else {'preexec_fn': lambda: os.sched_setaffinity(0, full_cpus)})")
    evaluate = python_root / "eval.py"
    text = evaluate.read_text(encoding="utf-8")
    if text.count("os.sched_getaffinity(0)") != 1:
        raise RuntimeError("Unexpected eval affinity call sites")
    text = "from runtime_compat import cpu_affinity" + chr(10) + text.replace("os.sched_getaffinity(0)", "cpu_affinity()")
    evaluate.write_text(text, encoding="utf-8", newline=chr(10))
    fix_eval_unregister(evaluate)
    relevant = [game / line.split(" b/", 1)[1]
                for path in sorted((sources / "rl" / "patches").glob("*.patch"))
                for line in path.read_text(encoding="utf-8").splitlines() if line.startswith("+++ b/")]
    relevant += list(python_root.glob("*.py"))
    saved = {"status": "prepared", "runtimePatchVersion": 2, "activity": VERSIONS["baseline"]["activity"],
             "targetEnvironmentReady": False, "upstreamPatches": patches,
             "modifiedFiles": {p.relative_to(game).as_posix(): digest(p) for p in sorted(set(relevant))}}
    receipt.write_text(json.dumps(saved, indent=2) + chr(10), encoding="utf-8")
    return saved


def fix_eval_unregister(path):
    old = "                pool.sel.unregister(envs[i].p.stdout)"
    new = ("                if os.name == 'nt':" + chr(10)
           + "                    pool.unregister(i)" + chr(10)
           + "                else:" + chr(10)
           + "                    pool.sel.unregister(envs[i].p.stdout)")
    replace_once(path, old, new)


def environment() -> dict:
    root = WORK / "venv"
    python = root / ("Scripts/python.exe" if __import__("os").name == "nt" else "bin/python")
    if not python.exists():
        venv.EnvBuilder(with_pip=True, system_site_packages=True).create(root)
    wheelhouse = WORK / "wheelhouse"
    wheelhouse.mkdir(parents=True, exist_ok=True)
    dependencies = {"tensorboard": "2.21.0", "absl-py": "2.5.1",
                    "grpcio": "1.85.1", "markdown": "3.11.3", "tensorboard-data-server": "0.7.2"}
    receipts = {}
    import sys
    tag = f"cp{sys.version_info.major}{sys.version_info.minor}"
    for name, version in dependencies.items():
        response = subprocess.run(["curl.exe", "--fail", "--location", "--silent", "--show-error",
                                   "--connect-timeout", "10", "--max-time", "30",
                                   f"https://pypi.org/pypi/{name}/{version}/json"],
                                  check=True, capture_output=True, text=True, encoding="utf-8", timeout=40)
        metadata = json.loads(response.stdout)
        suffix = f"-{tag}-{tag}-win_amd64.whl" if name == "grpcio" else "-py3-none-any.whl"
        candidates = [item for item in metadata["urls"] if item["filename"].endswith(suffix)]
        if len(candidates) != 1:
            raise RuntimeError(f"No unique compatible wheel for {name}: {suffix}")
        item = candidates[0]
        mirror = item["url"].replace("https://files.pythonhosted.org/", "https://pypi.tuna.tsinghua.edu.cn/", 1)
        wheel = wheelhouse / item["filename"]
        if not wheel.exists():
            partial = wheel.with_name(wheel.name + ".partial")
            if partial.exists():
                raise RuntimeError(f"Prior wheel download needs inspection: {partial}")
            subprocess.run(["curl.exe", "--fail", "--location", "--silent", "--show-error",
                            "--connect-timeout", "10", "--max-time", "90",
                            "--output", str(partial), mirror], check=True, timeout=100)
            if digest(partial) != item["digests"]["sha256"] or partial.stat().st_size != item["size"]:
                raise RuntimeError(f"Wheel integrity mismatch: {name}")
            partial.rename(wheel)
        if digest(wheel) != item["digests"]["sha256"]:
            raise RuntimeError(f"Existing wheel integrity mismatch: {name}")
        receipts[name] = {"version": version, "url": item["url"], "downloadUrl": mirror, "sha256": digest(wheel)}
        print(f"Verified wheel: {wheel.name}", flush=True)
    (wheelhouse / "provenance.json").write_text(json.dumps(receipts, indent=2) + chr(10), encoding="utf-8")
    subprocess.run([str(python), "-m", "pip", "install", "--disable-pip-version-check",
                    "--no-index", "--find-links", str(wheelhouse),
                    *(f"{name}=={version}" for name, version in dependencies.items())], check=True)
    return {"python": str(python), "systemSitePackages": True,
            "globalPackagesModified": False, "wheelProvenance": str(wheelhouse / "provenance.json")}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["fetch", "prepare", "environment"])
    args = parser.parse_args()
    result = {"fetch": fetch, "prepare": prepare, "environment": environment}[args.command]()
    if args.command == "prepare":
        result = {key: value for key, value in result.items() if key != "modifiedFiles"}
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
