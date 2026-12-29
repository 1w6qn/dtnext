"""Register a paired original CDN version response and hot-update list."""
import argparse
import csv
from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile

FIELDS = ("region", "version", "platform", "client_versions", "manifest_version", "bytes", "sha256", "file")
VERSION = re.compile(r"([0-9]{2}(?:-[0-9]{2}){5})[-_][0-9a-fA-F]{6,8}\Z")
CLIENT = re.compile(r"[0-9]+(?:\.[0-9]+)+\Z")
MANIFEST = re.compile(r"[A-Za-z0-9_-]{1,80}\Z")
PLATFORMS = ("Windows", "Android", "IOS")
LIMIT = 32 * 1024 * 1024


def read(path, limit):
    with path.open("rb") as file:
        data = file.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"文件过大：{path}")
    return data


def snapshot_pair(version, manifest):
    if not isinstance(version, dict) or not isinstance(manifest, dict):
        raise ValueError("版本响应与热更清单必须是 JSON 对象")
    release = version.get("resVersion", "")
    client = version.get("clientVersion", "")
    # 原版清单可以不声明此字段；CSV 的空值记录其缺席，不从 versionId 代填。
    identity = manifest.get("manifestVersion", "")
    if "manifestVersion" in manifest and not (
        isinstance(identity, str) and MANIFEST.fullmatch(identity)
    ):
        raise ValueError("热更清单的 manifestVersion 无效")
    match = VERSION.fullmatch(release) if isinstance(release, str) else None
    bundles = manifest.get("abInfos")
    if not (match and isinstance(client, str) and len(client) <= 64 and CLIENT.fullmatch(client)
            and release == manifest.get("versionId") and isinstance(bundles, list) and bundles):
        raise ValueError("版本响应与热更清单不匹配或缺少必要字段")
    year, *rest = (int(part) for part in match[1].split("-"))
    datetime(2000 + year, *rest)
    return release, client, identity


def register(root, platform, version_file, manifest_file):
    if platform not in PLATFORMS:
        raise ValueError(f"未知客户端平台：{platform}")
    version = json.loads(read(version_file, 64 * 1024).decode("utf-8-sig"))
    raw = read(manifest_file, LIMIT)
    manifest = json.loads(raw.decode("utf-8-sig"))
    release, client, identity = snapshot_pair(version, manifest)
    folder = root / platform
    idx = folder / "index.csv"
    rows = []
    columns = FIELDS
    if idx.exists():
        with idx.open(encoding="utf-8-sig", newline="") as file:
            reader = csv.DictReader(file)
            columns = tuple(reader.fieldnames or ())
            if not set(FIELDS).issubset(columns):
                raise ValueError("现有索引格式不兼容")
            rows = list(reader)
    relative = f"CN/{release}/hot_update_list.json"
    row = dict(zip(FIELDS, ("CN", release, platform, client, identity, str(len(raw)),
                            hashlib.sha256(raw).hexdigest(), relative)))
    existing = next((r for r in rows if (r["region"], r["version"], r["platform"]) ==
                     ("CN", release, platform)), None)
    if existing and any(existing[k] and existing[k] != row[k] for k in FIELDS if k != "file"):
        raise ValueError("现有索引已登记不同版本元数据；拒绝覆盖")
    path = folder / relative
    if path.exists() and read(path, LIMIT) != raw:
        raise ValueError("现有清单内容不同；拒绝覆盖")
    path.parent.mkdir(parents=True, exist_ok=True)
    if not path.exists():
        with path.open("xb") as file:
            file.write(raw)
    if existing and all(existing[k] == row[k] for k in FIELDS if k != "file"):
        return path
    if existing:
        existing.update(row)
        if "status" in columns:
            existing["status"] = "already_verified"
    else:
        rows.append(row)
        if "status" in columns:
            row["status"] = "already_verified"
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", newline="",
                                     dir=folder, delete=False) as file:
        temp = Path(file.name)
        writer = csv.DictWriter(file, fieldnames=columns)
        writer.writeheader()
        writer.writerows(rows)
        file.flush()
        os.fsync(file.fileno())
    try:
        os.replace(temp, idx)
    finally:
        temp.unlink(missing_ok=True)
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--platform", choices=PLATFORMS, required=True)
    parser.add_argument("--version-file", type=Path, required=True)
    parser.add_argument("--manifest", type=Path, required=True)
    args = parser.parse_args()
    print(register(args.root, args.platform, args.version_file, args.manifest))


if __name__ == "__main__":
    main()
