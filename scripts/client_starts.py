"""Capture and restore selected fields of a local test player."""

import json
import uuid
from pathlib import Path

from client_common import read_json


def field(value, path):
    try:
        for key in path.split("."):
            value = value[int(key)] if isinstance(value, list) else value[key]
        return value
    except (KeyError, TypeError, IndexError, ValueError) as error:
        raise ValueError(f"无法读取字段 {path}") from error


def start_path(directory, name):
    if not name.strip() or Path(name).name != name or ":" in name:
        raise ValueError("起点名称需要是单个文件名")
    return directory / f"{name}.start.json"


def read_start(directory, name):
    return read_json(start_path(directory, name))


class StartPoints:
    def __init__(self, admin, directory):
        self.admin = admin
        self.base = f"players/{admin.uid}"
        self.directory = directory

    def identity(self):
        page = self.admin.api(f"{self.base}/backups")
        return {"uid": self.admin.uid, "packageHash": page["currentPackageHash"]}

    def list(self):
        current = self.identity()
        entries = []
        for path in sorted(self.directory.glob("*.start.json")):
            data = read_json(path)
            entries.append({"name": path.name.removesuffix(".start.json"),
                            "compatible": data["player"] == current, "fields": list(data["values"])})
        return entries

    def read(self, keys):
        parts = {}
        values = {}
        for key in sorted(keys):
            section, dot, relative = key.partition(".")
            if not dot or not section.isidentifier() or section in ("client", "inbox", "dnExt"):
                raise ValueError(f"起点仅支持玩家分区字段：{key}")
            if section not in parts:
                parts[section] = self.admin.api(f"{self.base}/save/{section}")
            values[key] = field(parts[section]["value"], relative)
        return parts, values

    def save(self, name, fields):
        if not fields:
            raise ValueError("保存起点需要指定 setup.fields 或 --fields")
        path = start_path(self.directory, name)
        _, values = self.read(fields)
        snapshot = {"player": self.identity(), "values": values}
        self.directory.mkdir(parents=True, exist_ok=True)
        with path.open("x", encoding="utf-8") as out:
            json.dump(snapshot, out, ensure_ascii=False, indent=2)
        return {"name": name, "saved": list(values)}

    def restore(self, name, receipt):
        snapshot = read_start(self.directory, name)
        if snapshot["player"] != self.identity():
            raise ValueError("测试玩家或内容包与起点不匹配")
        values = snapshot["values"]
        parts, current = self.read(values)
        updates = {}
        for key, wanted in values.items():
            if current[key] == wanted:
                continue
            section, relative = key.split(".", 1)
            part = parts[section]
            parent, _, leaf = relative.rpartition(".")
            target = field(part["value"], parent) if parent else part["value"]
            target[int(leaf) if isinstance(target, list) else leaf] = wanted
            updates[section] = {"expected": part["guard"], "value": part["value"]}
        receipt.update(name=name, changed=list(updates), applied=[])
        # 所有分区先预览。提交按分区独立进 WAL，中断时保留每个已收到的回执。
        for apply in (False, True):
            for section, draft in updates.items():
                reply = self.admin.api(f"{self.base}/save/{section}", {**draft, "apply": apply})
                if apply and reply["applied"]:
                    receipt["applied"].append(section)
        restored = self.read(values)[1]
        if restored != values:
            receipt["diff"] = {key: {"expected": wanted, "actual": restored[key]}
                               for key, wanted in values.items() if restored[key] != wanted}
            raise ValueError("恢复后字段与起点不一致")

    def mail(self, draft):
        # 邮件回执独立于玩家备份。中断后保留尚未领取的同一封测试邮件。
        pending = [row for row in self.admin.inbox()
                   if not row["received"] and not row["expired"] and row["items"]]
        if pending:
            row = pending[0]

            def items(mail):
                return sorted((item["id"], item["count"]) for item in mail["items"])

            if (len(pending) != 1 or not row["editable"] or row["subject"] != draft["subject"]
                    or row["content"] != draft["content"] or items(row) != items(draft)):
                raise ValueError("有其他待领邮件，无法隔离本轮收取结果")
            return row["id"]
        preview = self.admin.api(f"{self.base}/mails/preview", {"draft": draft})
        sent = self.admin.api(f"{self.base}/mails/send", {
            "key": uuid.uuid4().hex, "draft": draft, "digest": preview["digest"],
        })
        return sent["id"]
