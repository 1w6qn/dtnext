"""Shared utilities for local client plans and reports."""

import hashlib
import json
import time
import uuid
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
SERVER_ROOTS = ("apps/console/", "apps/server/", "engine/", "foundation/", "protocol/", "rules/")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def elapsed(start):
    return round((time.monotonic() - start) * 1000)


def pick_fields(source, *keys):
    return {key: source[key] for key in keys if key in source}


def json_digest(value, *, sort_keys):
    data = json.dumps(value, ensure_ascii=False, sort_keys=sort_keys, separators=(",", ":"))
    return hashlib.sha256(data.encode()).hexdigest()


def read_json(path):
    return json.loads(path.read_bytes())


def write_json(path, value, *, indent=2, atomic=False):
    path.parent.mkdir(parents=True, exist_ok=True)
    body = json.dumps(value, ensure_ascii=False, indent=indent)
    if not atomic:
        path.write_text(body, encoding="utf-8")
        return
    temp = path.with_suffix(f".{uuid.uuid4().hex}.tmp")
    try:
        temp.write_text(body, encoding="utf-8")
        temp.replace(path)
    finally:
        temp.unlink(missing_ok=True)
