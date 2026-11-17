"""Trim debug-only PE sections in an explicitly owned private Wine deployment.

Default is inventory-only. --apply uses objcopy to a sibling temporary file,
checks the loaded image contract, then atomically replaces each validated file.
This is per-file safe, not a multi-file transaction; retain the package archive.
It never processes the game runtime, follows links, or edits a system Wine tree.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import struct
import subprocess
import tempfile
import time

MAX_FILE_BYTES = 128 * 1024 * 1024
MAX_TREE_BYTES = 4 * 1024 * 1024 * 1024
MAX_TREE_FILES = 30000
MAX_CANDIDATES = 6000
ARCH_DIRS = {"x86_64-windows", "i386-windows"}
FORBIDDEN = {"gameassembly.dll", "unityplayer.dll", "worker.exe"}
MARKER = b"Wine builtin DLL"


class TrimError(ValueError):
    pass


def need(condition, message):
    if not condition:
        raise TrimError(message)


def reparse(info):
    return stat.S_ISLNK(info.st_mode) or bool(getattr(info, "st_file_attributes", 0) & 0x400)


def no_link_parents(path):
    for part in (path, *path.parents):
        if part.exists() or part.is_symlink():
            need(not reparse(part.lstat()), "Link/reparse point in explicit path: " + str(part))


def read_bounded(path):
    no_link_parents(path)
    before = path.stat()
    need(stat.S_ISREG(before.st_mode) and 0 < before.st_size <= MAX_FILE_BYTES,
         "Not a bounded regular file: " + str(path))
    descriptor = os.open(path, os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0))
    with os.fdopen(descriptor, "rb") as stream:
        info = os.fstat(stream.fileno())
        need((info.st_dev, info.st_ino, info.st_size) == (before.st_dev, before.st_ino, before.st_size),
             "File identity changed while opening: " + str(path))
        data = stream.read(MAX_FILE_BYTES + 1)
    need(len(data) == before.st_size, "File changed while reading: " + str(path))
    return data, before


def parse_pe(data):
    need(64 <= len(data) <= MAX_FILE_BYTES and data[:2] == b"MZ", "Not a bounded DOS/PE image")

    def u16(offset):
        need(0 <= offset <= len(data) - 2, "Truncated PE uint16")
        return struct.unpack_from("<H", data, offset)[0]

    def u32(offset):
        need(0 <= offset <= len(data) - 4, "Truncated PE uint32")
        return struct.unpack_from("<I", data, offset)[0]

    pe = u32(60)
    need(64 <= pe <= min(1024 * 1024, len(data) - 24) and data[pe:pe + 4] == b"PE\0\0",
         "Invalid PE signature/offset")
    machine, count = u16(pe + 4), u16(pe + 6)
    need(machine in (0x14C, 0x8664) and 1 <= count <= 96, "Unsupported PE machine/section count")
    symbol_offset, symbol_count = u32(pe + 12), u32(pe + 16)
    need(symbol_count <= 1000000, "Excessive COFF symbol count")
    strings = b""
    if symbol_offset:
        string_offset = symbol_offset + symbol_count * 18
        need(string_offset <= len(data) - 4, "Truncated COFF symbols/string table")
        string_size = u32(string_offset)
        need(4 <= string_size <= 32 * 1024 * 1024 and string_offset + string_size <= len(data),
             "Invalid COFF string table size")
        strings = data[string_offset:string_offset + string_size]
    else:
        need(symbol_count == 0, "COFF symbols have no file offset")
    opt = pe + 24
    opt_size = u16(pe + 20)
    need(opt + opt_size + count * 40 <= len(data), "Truncated optional/section headers")
    magic = u16(opt)
    need((machine, magic) in ((0x14C, 0x10B), (0x8664, 0x20B)), "PE machine/magic mismatch")
    directory_base = opt + (112 if magic == 0x20B else 96)
    need(opt_size >= directory_base - opt, "Optional header is too short")
    directory_count = u32(directory_base - 4)
    need(directory_count <= 16 and directory_base + directory_count * 8 <= opt + opt_size,
         "Unsupported/truncated PE data directories")
    directories = [struct.unpack_from("<II", data, directory_base + i * 8) for i in range(directory_count)]
    need(len(directories) < 5 or directories[4] == (0, 0), "Refusing Authenticode-signed PE image")
    image_base = (struct.unpack_from("<Q", data, opt + 24)[0] if magic == 0x20B else u32(opt + 28))
    critical = {"machine": machine, "magic": magic, "entrypoint": u32(opt + 16),
                "imageBase": image_base, "subsystem": u16(opt + 68), "dllCharacteristics": u16(opt + 70),
                "sectionAlignment": u32(opt + 32), "fileAlignment": u32(opt + 36),
                "fileCharacteristics": u16(pe + 22) & ~(0x4 | 0x8 | 0x200)}
    sections, names, ranges = [], set(), []
    for index in range(count):
        offset = opt + opt_size + index * 40
        raw_name = data[offset:offset + 8].split(b"\0", 1)[0]
        if raw_name.startswith(b"/"):
            need(raw_name[1:].isdigit() and strings, "Invalid COFF long section name")
            name_offset = int(raw_name[1:])
            need(4 <= name_offset < len(strings), "COFF section name offset out of bounds")
            end = strings.find(b"\0", name_offset, min(name_offset + 257, len(strings)))
            need(end >= 0, "Unterminated/oversized COFF section name")
            raw_name = strings[name_offset:end]
        try:
            name = raw_name.decode("ascii")
        except UnicodeDecodeError as error:
            raise TrimError("Non-ASCII PE section name") from error
        need(name and name not in names and all(32 <= ord(c) <= 126 for c in name),
             "Empty/duplicate/invalid PE section name")
        names.add(name)
        size, rva, raw_size, raw_offset = struct.unpack_from("<IIII", data, offset + 8)
        flags = u32(offset + 36)
        need(rva + size <= 2**32 and raw_offset + raw_size <= len(data), "PE section bounds overflow")
        if raw_size:
            need(raw_offset >= opt + opt_size + count * 40, "PE section overlaps headers")
            need(all(raw_offset + raw_size <= start or raw_offset >= end for start, end in ranges),
                 "Overlapping PE raw sections")
            ranges.append((raw_offset, raw_offset + raw_size))
        debug = name.startswith((".debug", ".zdebug"))
        if debug:
            need(not flags & (0x20 | 0x20000000 | 0x80000000), "Debug-named section contains code/writable data")
        # Preserve all initialized section bytes, including alignment padding;
        # this is stricter than comparing only VirtualSize visible payloads.
        loaded = memoryview(data)[raw_offset:raw_offset + raw_size]
        sections.append({"name": name, "virtualSize": size, "rva": rva, "rawSize": raw_size,
                         "flags": flags, "debug": debug, "loadedSha256": hashlib.sha256(loaded).hexdigest()})
    for index, (rva, size) in enumerate(directories):
        if index in (4, 6) or not size:
            continue
        need(rva + size <= 2**32, "PE data directory bounds overflow")
        need(not any(section["debug"] and rva < section["rva"] + section["virtualSize"]
                     and rva + size > section["rva"] for section in sections),
             "Non-debug data directory refers to a debug section")
    need(not any(section["debug"] and section["rva"] <= critical["entrypoint"]
                 < section["rva"] + section["virtualSize"] for section in sections),
         "Entrypoint refers to a debug section")
    return {"critical": critical, "directories": directories, "sections": sections,
            "wineBuiltinMarker": MARKER in data[64:pe], "dosStubSha256": hashlib.sha256(data[64:pe]).hexdigest()}


def validate_stripped(before, after):
    need(before["critical"] == after["critical"], "Critical PE loader fields changed")
    need(before["wineBuiltinMarker"] and after["wineBuiltinMarker"], "Wine builtin marker missing/changed")
    need(before["dosStubSha256"] == after["dosStubSha256"], "Wine DOS stub changed")
    need(len(before["directories"]) == len(after["directories"]), "PE directory count changed")
    for index, (old, new) in enumerate(zip(before["directories"], after["directories"])):
        need(old == new or (index == 6 and new == (0, 0)), "Non-debug PE directory changed")
    need(any(section["debug"] for section in before["sections"]), "No debug sections to strip")
    need(not any(section["debug"] for section in after["sections"]), "objcopy left debug sections")
    def live(image):
        return [{key: value for key, value in section.items() if key != "debug"}
                for section in image["sections"] if not section["debug"]]
    need(live(before) == live(after), "Loaded PE sections/code/data/unwind/relocations changed")


def discover(root):
    root = Path(root).absolute()
    no_link_parents(root)
    root = root.resolve(strict=True)
    need(root.is_dir() and root.name == "wine" and "ark-native-worker" in root.parts,
         "Root must be an explicit private .../ark-native-worker/.../wine directory")
    need(not (os.name != "nt" and str(root).startswith(("/usr/", "/lib/", "/bin/", "/sbin/"))),
         "System Wine trees are forbidden")
    candidates, skipped_links, total_files, total_bytes = [], [], 0, 0
    for directory, directories, files in os.walk(root, followlinks=False):
        parent = Path(directory)
        for name in list(directories):
            path = parent / name
            if reparse(path.lstat()):
                directories.remove(name)
                skipped_links.append(str(path.relative_to(root)))
        for name in files:
            path = parent / name
            need(name.lower() not in FORBIDDEN, "Game/native worker runtime found; refusing tree: " + str(path))
            info = path.lstat()
            if reparse(info):
                skipped_links.append(str(path.relative_to(root)))
                continue
            need(stat.S_ISREG(info.st_mode), "Special file in private Wine tree: " + str(path))
            total_files += 1
            total_bytes += info.st_size
            need(total_files <= MAX_TREE_FILES and total_bytes <= MAX_TREE_BYTES, "Wine tree exceeds resource limits")
            if path.suffix.lower() not in (".dll", ".exe", ".sys") or not ARCH_DIRS.intersection(path.relative_to(root).parts):
                continue
            if info.st_size == 0:
                continue
            data, _ = read_bounded(path)
            if data[:2] != b"MZ":
                continue
            image = parse_pe(data)
            if image["wineBuiltinMarker"] and any(section["debug"] for section in image["sections"]):
                candidates.append(path)
                need(len(candidates) <= MAX_CANDIDATES, "Too many PE candidates")
    return root, candidates, {"scannedFiles": total_files, "treeBytesBefore": total_bytes,
                               "skippedLinks": skipped_links}


def write_report(path, report):
    no_link_parents(path)
    descriptor, temporary = tempfile.mkstemp(prefix="." + path.name + ".", suffix=".tmp", dir=path.parent)
    temporary = Path(temporary)
    try:
        with os.fdopen(descriptor, "w", encoding="utf8", newline="\n") as stream:
            json.dump(report, stream, ensure_ascii=False, indent=2, allow_nan=False)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
    finally:
        if temporary.exists():
            temporary.unlink()


def process_file(path, root, objcopy, apply):
    data, info = read_bounded(path)
    image = parse_pe(data)
    old_hash = hashlib.sha256(data).hexdigest()
    row = {"path": str(path.relative_to(root)), "beforeBytes": len(data), "beforeSha256": old_hash,
           "debugRawBytes": sum(section["rawSize"] for section in image["sections"] if section["debug"]),
           "debugSections": [section["name"] for section in image["sections"] if section["debug"]],
           "status": "dry-run"}
    if not apply:
        return row
    descriptor, temporary = tempfile.mkstemp(prefix="." + path.name + ".", suffix=".strip-tmp", dir=path.parent)
    os.close(descriptor)
    temporary = Path(temporary)
    try:
        result = subprocess.run([str(objcopy), "--strip-debug", str(path), str(temporary)],
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                timeout=30, check=False)
        need(result.returncode == 0, "objcopy failed: " + result.stderr[:2000].decode(errors="replace"))
        changed, _ = read_bounded(temporary)
        validate_stripped(image, parse_pe(changed))
        need(len(changed) < len(data), "Debug removal did not reduce file size")
        current, current_info = read_bounded(path)
        need((current_info.st_dev, current_info.st_ino, current_info.st_mtime_ns) ==
             (info.st_dev, info.st_ino, info.st_mtime_ns) and hashlib.sha256(current).hexdigest() == old_hash,
             "Original changed during stripping; refusing replacement")
        os.chmod(temporary, stat.S_IMODE(info.st_mode))
        os.utime(temporary, ns=(info.st_atime_ns, info.st_mtime_ns))
        os.replace(temporary, path)
        row.update(status="stripped", afterBytes=len(changed), afterSha256=hashlib.sha256(changed).hexdigest(),
                   savedBytes=len(data) - len(changed), loadedImageVerified=True)
        return row
    finally:
        if temporary.exists():
            temporary.unlink()


def run(root, objcopy, report_path, apply=False):
    report_path = Path(report_path).absolute()
    no_link_parents(report_path)
    need(report_path.parent.is_dir() and not report_path.exists(), "Report must be a new file in an existing directory")
    root, candidates, inventory = discover(root)
    objcopy = Path(objcopy).absolute()
    no_link_parents(objcopy)
    need(objcopy.is_file(), "Explicit objcopy executable not found")
    report = {"schemaVersion": 1, "root": str(root), "mode": "apply" if apply else "dry-run",
              "status": "running", "completed": False, "candidateCount": len(candidates),
              "inventory": inventory, "files": [], "savedBytes": 0,
              "note": "Per-file atomic replacement; no multi-file rollback. Retain original package archives."}
    write_report(report_path, report)
    started = time.perf_counter()
    try:
        for path in candidates:
            row = process_file(path, root, objcopy, apply)
            report["files"].append(row)
            report["savedBytes"] += row.get("savedBytes", 0)
        report.update(status="completed", completed=True, processedFiles=len(report["files"]),
                      elapsedSeconds=time.perf_counter() - started)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        report.update(status="failed", completed=False, error=str(error)[:2000],
                      failedPath=str(path.relative_to(root)), processedFiles=len(report["files"]),
                      elapsedSeconds=time.perf_counter() - started)
        write_report(report_path, report)
        raise TrimError("Partial operation failed; inspect " + str(report_path)) from error
    write_report(report_path, report)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True, type=Path)
    parser.add_argument("--objcopy", required=True, type=Path)
    parser.add_argument("--report", required=True, type=Path)
    parser.add_argument("--apply", action="store_true")
    args = parser.parse_args()
    try:
        report = run(args.root, args.objcopy, args.report, args.apply)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(json.dumps({"status": "failed", "completed": False, "error": str(error)[:2000]}))
        return 1
    print(json.dumps({key: report[key] for key in ("status", "mode", "candidateCount", "processedFiles", "savedBytes")}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
