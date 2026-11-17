"""Build and package the Android client bridge with caller-supplied tools.

No SDK, hook provider, APK or game library is downloaded. Successful compilation
and ELF checks are not an in-game compatibility or installation result.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import struct
import subprocess
import sys
from typing import Any


ROOT = Path(__file__).resolve().parents[3]
ANDROID = Path(__file__).resolve().parent
TARGET = "aarch64-linux-android"
ABI = "arm64-v8a"
DOBBY_COMMIT = "21f07a5ce184cda9346afb8009c07fe7e47390d0"
MAX_NATIVE_BYTES = 512 * 1024 * 1024
JAVA_PATH = Path("org/doctoratenext/bridge/Bridge.java")


class BuildError(ValueError):
    pass


def sha256(path: Path) -> str:
    result = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def regular_file(path: Path, label: str) -> Path:
    path = path.expanduser().resolve(strict=True)
    if not path.is_file():
        raise BuildError(f"{label} must be a regular file: {path}")
    return path


def host_tag() -> str:
    system = platform.system()
    if system == "Windows":
        return "windows-x86_64"
    if system == "Linux" and platform.machine().lower() in ("x86_64", "amd64"):
        return "linux-x86_64"
    if system == "Darwin":
        return "darwin-x86_64"
    raise BuildError("Use the Windows, Linux x86_64 or macOS NDK host toolchain")


def program(value: str, environment: dict[str, str], label: str) -> str:
    located = shutil.which(value, path=environment.get("PATH"))
    if located is None:
        raise BuildError(f"{label} was not found; provide its executable path")
    return str(regular_file(Path(located), label))


def run(command: list[str], environment: dict[str, str], *, capture: bool = False) -> str:
    result = subprocess.run(command, cwd=ROOT, env=environment, shell=False,
                            check=True, text=True, capture_output=capture)
    return result.stdout.strip() if capture else ""


def ndk_tools(ndk: Path, tag: str) -> tuple[Path, Path, str]:
    properties = regular_file(ndk / "source.properties", "NDK source.properties")
    text = properties.read_text(encoding="utf-8")
    match = re.search(r"^Pkg\.Revision\s*=\s*([0-9]+(?:\.[0-9]+)*)\s*$", text, re.M)
    if not match or int(match.group(1).split(".")[0]) < 27:
        raise BuildError("Android NDK r27 or newer is required")
    toolchain = regular_file(ndk / "build/cmake/android.toolchain.cmake", "Android CMake toolchain")
    suffix = ".exe" if tag.startswith("windows-") else ""
    # Use the real compiler, never the Windows .cmd API-level wrapper.
    clang = regular_file(ndk / f"toolchains/llvm/prebuilt/{tag}/bin/clang{suffix}", "NDK clang")
    return clang, toolchain, match.group(1)


def rust_environment(environment: dict[str, str], clang: Path, api: int,
                     root: Path = ROOT) -> dict[str, str]:
    environment = environment.copy()
    for name, path in (("CARGO_HOME", root / "tmp/rust/cargo"),
                       ("RUSTUP_HOME", root / "tmp/rust/rustup")):
        if name not in environment and path.is_dir():
            environment[name] = str(path)
    if environment.get("CARGO_HOME"):
        environment["PATH"] = str(Path(environment["CARGO_HOME"]) / "bin") + os.pathsep + environment.get("PATH", "")
    environment["CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"] = str(clang)
    flags = ["-C", f"link-arg=--target=aarch64-linux-android{api}",
             "-C", "link-arg=-Wl,-z,max-page-size=16384",
             "-C", "link-arg=-Wl,--no-undefined"]
    # Cargo gives encoded flags precedence. Preserve whichever form the caller
    # uses, including any spaces in an individual encoded argument.
    if "CARGO_ENCODED_RUSTFLAGS" in environment:
        previous = environment["CARGO_ENCODED_RUSTFLAGS"]
        environment["CARGO_ENCODED_RUSTFLAGS"] = (previous + "\x1f" if previous else "") + "\x1f".join(flags)
    else:
        previous = environment.get("RUSTFLAGS", "")
        environment["RUSTFLAGS"] = (previous + " " if previous else "") + " ".join(flags)
    return environment


def inspect_elf(path: Path) -> dict[str, Any]:
    path = regular_file(path, "Native library")
    size = path.stat().st_size
    if not 64 <= size <= MAX_NATIVE_BYTES:
        raise BuildError(f"Native library has an unsupported size: {path}")
    with path.open("rb") as stream:
        header = stream.read(64)
        if header[:7] != b"\x7fELF\x02\x01\x01":
            raise BuildError(f"Expected ELF64 little-endian library: {path}")
        elf_type, machine, version = struct.unpack_from("<HHI", header, 16)
        phoff = struct.unpack_from("<Q", header, 32)[0]
        ehsize, phsize, count = struct.unpack_from("<HHH", header, 52)
        if (elf_type, machine, version) != (3, 183, 1):
            raise BuildError(f"Expected AArch64 ET_DYN native library: {path}")
        if ehsize != 64 or phsize != 56 or not 1 <= count <= 4096 or phoff < 64 or phoff + count * phsize > size:
            raise BuildError(f"Invalid ELF program header bounds: {path}")
        loads = []
        for index in range(count):
            stream.seek(phoff + index * phsize)
            kind, flags, offset, virtual, _, filesz, memsz, alignment = struct.unpack("<IIQQQQQQ", stream.read(56))
            if kind != 1:
                continue
            if filesz > memsz or offset + filesz > size or alignment < 1 or alignment & (alignment - 1):
                raise BuildError(f"Invalid ELF PT_LOAD segment: {path}")
            if offset % alignment != virtual % alignment:
                raise BuildError(f"ELF PT_LOAD offset/address mismatch: {path}")
            loads.append({"offset": offset, "virtualAddress": virtual, "fileBytes": filesz,
                          "memoryBytes": memsz, "alignment": alignment, "flags": flags})
    if not loads:
        raise BuildError(f"Native library has no PT_LOAD segments: {path}")
    return {"class": 64, "endianness": "little", "type": "ET_DYN", "machine": "AArch64",
            "loadSegments": loads,
            "loadSegmentsAligned16KiB": all(row["alignment"] >= 16384 and
                row["offset"] % 16384 == row["virtualAddress"] % 16384 for row in loads)}


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(description=__doc__)
    result.add_argument("--ndk", type=Path, help="Existing NDK r27+; defaults to ANDROID_NDK_HOME")
    dobby = result.add_mutually_exclusive_group(required=True)
    dobby.add_argument("--dobby-source", type=Path, help=f"Clean official Dobby checkout at {DOBBY_COMMIT}")
    dobby.add_argument("--dobby-library", type=Path, help="Caller-supplied arm64 libdobby.so (provenance is not inferred)")
    result.add_argument("--output", required=True, type=Path, help="New packaging directory; must not exist")
    result.add_argument("--build-dir", type=Path, default=ROOT / "target/android-bridge-build")
    result.add_argument("--api", type=int, default=28)
    result.add_argument("--jobs", type=int, default=min(os.cpu_count() or 1, 8))
    result.add_argument("--cargo", default="cargo")
    result.add_argument("--cmake", default="cmake")
    result.add_argument("--ninja", default="ninja")
    return result


def build(args: argparse.Namespace, environment: dict[str, str] | None = None) -> dict[str, Any]:
    environment = dict(os.environ if environment is None else environment)
    if args.api < 28 or not 1 <= args.jobs <= 256:
        raise BuildError("API must be at least 28 and jobs must be in 1..=256")
    output = args.output.expanduser().absolute()
    if output.exists() or output.is_symlink():
        raise BuildError("Output must be a new directory")
    ndk_value = args.ndk or environment.get("ANDROID_NDK_HOME")
    if not ndk_value:
        raise BuildError("Provide --ndk or ANDROID_NDK_HOME; the build never downloads an NDK")
    ndk = Path(ndk_value).expanduser().resolve(strict=True)
    tag = host_tag()
    clang, toolchain, revision = ndk_tools(ndk, tag)
    environment = rust_environment(environment, clang, args.api)
    cargo = program(args.cargo, environment, "Cargo")
    build_dir = args.build_dir.expanduser().resolve()
    if output == build_dir or output in build_dir.parents:
        raise BuildError("Output must not contain the intermediate build directory")
    attachments = {"java/" + JAVA_PATH.as_posix(): regular_file(ANDROID / "src" / JAVA_PATH, "Bridge.java"),
                   "consumer-rules.pro": regular_file(ANDROID / "consumer-rules.pro", "Consumer rules"),
                   "bridge.h": regular_file(ANDROID / "bridge.h", "C bootstrap header")}
    commands: list[list[str]] = []
    source_commit = None
    dobby_mode = "prebuilt"
    if args.dobby_source:
        source = args.dobby_source.expanduser().resolve(strict=True)
        regular_file(source / "CMakeLists.txt", "Dobby CMakeLists.txt")
        git = program("git", environment, "Git")
        source_commit = run([git, "-C", str(source), "rev-parse", "HEAD"], environment, capture=True)
        if source_commit != DOBBY_COMMIT:
            raise BuildError(f"Dobby source must be pinned to {DOBBY_COMMIT}")
        if run([git, "-C", str(source), "status", "--porcelain", "--untracked-files=all"], environment, capture=True):
            raise BuildError("Dobby checkout must be clean; HEAD alone does not identify modified sources")
        cmake = program(args.cmake, environment, "CMake")
        ninja = program(args.ninja, environment, "Ninja")
        native_build = build_dir / "dobby"
        commands.append([cmake, "-S", str(source), "-B", str(native_build), "-G", "Ninja",
            f"-DCMAKE_MAKE_PROGRAM={ninja}", f"-DCMAKE_TOOLCHAIN_FILE={toolchain}",
            "-DCMAKE_BUILD_TYPE=Release", f"-DANDROID_ABI={ABI}", f"-DANDROID_PLATFORM=android-{args.api}",
            "-DANDROID_STL=c++_static", "-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON",
            "-DCMAKE_SHARED_LINKER_FLAGS=-Wl,-z,max-page-size=16384", "-DNearBranch=OFF",
            "-DDOBBY_DEBUG=OFF", "-DBUILD_TEST=OFF", "-DBUILD_EXAMPLE=OFF",
            "-DPlugin.SymbolResolver=OFF", "-DPlugin.Android.BionicLinkerUtil=OFF"])
        commands.append([cmake, "--build", str(native_build), "--target", "dobby", "--parallel", str(args.jobs)])
        dobby_library = native_build / "libdobby.so"
        dobby_mode = "pinned-source"
    else:
        dobby_library = regular_file(args.dobby_library, "Dobby library")
        inspect_elf(dobby_library)  # Reject a wrong ABI before compiling anything.
    commands.append([cargo, "build", "--manifest-path", str(ROOT / "Cargo.toml"),
        "-p", "il2cpp-bridge", "--release", "--lib", "--target", TARGET, "--locked",
        "--target-dir", str(build_dir / "cargo"), "--jobs", str(args.jobs)])
    for command in commands:
        run(command, environment)
    bridge_library = build_dir / "cargo" / TARGET / "release/libil2cpp_bridge.so"
    libraries = {"libil2cpp_bridge.so": bridge_library, "libdobby.so": dobby_library}
    facts = {name: {"sha256": sha256(regular_file(path, name)), "bytes": path.stat().st_size,
                    "elf": inspect_elf(path)} for name, path in libraries.items()}
    # No output directory exists until every compiler and native-library check succeeds.
    output.mkdir(parents=True, exist_ok=False)
    for name, path in libraries.items():
        target = output / "jniLibs" / ABI / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, target)
        if sha256(target) != facts[name]["sha256"]:
            raise BuildError(f"Packaged library digest mismatch: {name}")
    for name, path in attachments.items():
        target = output / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, target)
    report = {"schemaVersion": 1, "abi": ABI, "target": TARGET, "api": args.api,
        "ndkRevision": revision, "hostToolchain": tag, "deviceVerified": False,
        "dobby": {"mode": dobby_mode, "sourceCommit": source_commit,
                  "buildOptionsVerified": dobby_mode == "pinned-source"},
        "libraries": facts, "sources": {name: sha256(path) for name, path in attachments.items()},
        "cargoLockSha256": sha256(ROOT / "Cargo.lock"), "commands": commands}
    (output / "build.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return report


def main() -> int:
    try:
        args = parser().parse_args()
        report = build(args)
        print(json.dumps({"output": str(args.output.absolute()), "abi": ABI,
                          "deviceVerified": report["deviceVerified"]}, ensure_ascii=False))
        return 0
    except (BuildError, OSError, subprocess.CalledProcessError) as error:
        print(f"Android bridge build failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
