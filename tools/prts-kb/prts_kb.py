#!/usr/bin/env python3
"""PRTS Wiki 机制知识库的本地同步与检索工具。

只使用标准库。页面清单见同目录 pages.json；快照写入 data/prts/，
索引生成到 docs/kb/index.md。用法见 README.md。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from datetime import datetime, timezone
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CONFIG_PATH = Path(__file__).with_name("pages.json")
DATA_DIR = ROOT / "data" / "prts"
PAGES_DIR = DATA_DIR / "pages"
INDEX_PATH = DATA_DIR / "index.json"
DOC_INDEX = ROOT / "docs" / "kb" / "index.md"

SITE = "https://prts.wiki"
API = SITE + "/api.php"
LICENSE_NAME = "CC BY-NC-SA 4.0"
LICENSE_URL = "https://creativecommons.org/licenses/by-nc-sa/4.0/"
USER_AGENT = "DoctorateNext-PRTS-KB/0.1 (local research)"
HEADERS = {
    "User-Agent": USER_AGENT,
    "Accept": "application/json",
    "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.8",
    "Referer": SITE + "/",
}


def eprint(*args: object) -> None:
    print(*args, file=sys.stderr)


def now_utc() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def load_config() -> dict:
    with CONFIG_PATH.open(encoding="utf-8") as f:
        return json.load(f)


def load_index() -> dict:
    if INDEX_PATH.exists():
        with INDEX_PATH.open(encoding="utf-8") as f:
            return json.load(f)
    return {"version": 1, "site": SITE, "pages": {}, "aliases": {}, "missing": []}


def atomic_write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(text, encoding="utf-8", newline="\n")
    os.replace(tmp, path)


def save_json(path: Path, obj: object, pretty: bool = False) -> None:
    if pretty:
        text = json.dumps(obj, ensure_ascii=False, indent=2) + "\n"
    else:
        text = json.dumps(obj, ensure_ascii=False, separators=(",", ":")) + "\n"
    atomic_write(path, text)


def http_json(params: dict, timeout: int = 90, retries: int = 4) -> dict:
    url = API + "?" + urllib.parse.urlencode(params)
    last: Exception | None = None
    for attempt in range(retries):
        req = urllib.request.Request(url, headers=HEADERS)
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                return json.loads(resp.read().decode("utf-8"))
        except urllib.error.HTTPError as exc:
            last = exc
            if exc.code in (429, 500, 502, 503, 504) and attempt < retries - 1:
                retry_after = exc.headers.get("Retry-After")
                wait = int(retry_after) if retry_after and retry_after.isdigit() else 2**attempt
                eprint(f"HTTP {exc.code}，{wait}s 后重试")
                time.sleep(wait)
                continue
            raise
        except (urllib.error.URLError, TimeoutError) as exc:
            last = exc
            if attempt < retries - 1:
                wait = 2**attempt
                eprint(f"请求失败（{exc}），{wait}s 后重试")
                time.sleep(wait)
                continue
            raise
    raise RuntimeError(f"请求失败：{last}")


def chunks(items: list[str], size: int) -> list[list[str]]:
    return [items[i : i + size] for i in range(0, len(items), size)]


def resolve_alias(aliases: dict[str, str], title: str) -> str:
    seen = set()
    while title in aliases and title not in seen:
        seen.add(title)
        title = aliases[title]
    return title


def query_pages(titles: list[str]) -> dict:
    """批量查询页面存在性与当前修订号。"""
    result: dict = {"pages": {}, "aliases": {}, "missing": []}
    for chunk in chunks(titles, 50):
        data = http_json(
            {
                "action": "query",
                "titles": "|".join(chunk),
                "prop": "info|revisions",
                "rvprop": "ids|timestamp",
                "redirects": "1",
                "format": "json",
                "formatversion": "2",
            }
        )
        query = data.get("query", {})
        for item in query.get("normalized", []):
            result["aliases"][item["from"]] = item["to"]
        for item in query.get("redirects", []):
            result["aliases"][item["from"]] = item["to"]
        for page in query.get("pages", []):
            if "missing" in page:
                result["missing"].append(page["title"])
                continue
            revisions = page.get("revisions") or []
            result["pages"][page["title"]] = {
                "pageid": page["pageid"],
                "lastrevid": page.get("lastrevid"),
                "timestamp": revisions[0]["timestamp"] if revisions else None,
            }
    return result


class TextExtractor(HTMLParser):
    """把 MediaWiki 渲染后的 HTML 压成可检索的纯文本。"""

    VOID = {"br", "img", "hr", "meta", "link", "input", "source", "area", "base", "col", "embed"}
    SKIP_TAGS = {"script", "style", "noscript", "audio", "video"}
    SKIP_CLASSES = {
        "mw-editsection",
        "navbox",
        "navbox-styles",
        "toc",
        "printfooter",
        "catlinks",
        "mw-jump-link",
        "reference",
        "mw-cite-backlink",
    }
    HEADINGS = {"h1": 1, "h2": 2, "h3": 3, "h4": 4, "h5": 5, "h6": 6}

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.lines: list[str] = []
        self.buf: list[str] = []
        self.prefix = ""
        self.open: list[tuple[str, bool]] = []
        self.skip = 0
        self.in_pre = False
        self.in_cell = 0
        self.cell_count = 0
        self.list_depth = 0

    def _flush(self) -> None:
        text = re.sub(r"[ \t\r\f\v]+", " ", "".join(self.buf)).strip()
        if text:
            for part in text.split("\n"):
                part = part.rstrip()
                if part:
                    self.lines.append(self.prefix + part)
        self.buf = []
        self.prefix = ""

    def _start_skip(self) -> None:
        self.skip += 1

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        tag = tag.lower()
        if tag in self.VOID:
            if not self.skip and tag == "br":
                if self.in_cell:
                    self.buf.append(" ")
                else:
                    self._flush()
            return
        if self.skip:
            self.skip += 1
            self.open.append((tag, True))
            return
        attr = {k: (v or "") for k, v in attrs}
        classes = set(attr.get("class", "").split())
        style = attr.get("style", "").replace(" ", "").lower()
        if (
            tag in self.SKIP_TAGS
            or classes & self.SKIP_CLASSES
            or "display:none" in style
            or "visibility:hidden" in style
        ):
            self._start_skip()
            self.open.append((tag, True))
            return
        self.open.append((tag, False))

        if tag in self.HEADINGS:
            self._flush()
            self.prefix = "#" * self.HEADINGS[tag] + " "
            return
        if tag == "li":
            self._flush()
            depth = max(0, self.list_depth - 1)
            self.prefix = "  " * depth + "- "
            return
        if tag in ("ul", "ol", "dl"):
            self._flush()
            self.list_depth += 1
            return
        if tag == "dt":
            self._flush()
            self.prefix = "- "
            return
        if tag == "dd":
            self._flush()
            self.prefix = "  "
            return
        if tag == "tr":
            self._flush()
            self.cell_count = 0
            self.prefix = "| "
            return
        if tag in ("td", "th"):
            if self.in_cell == 0 and self.cell_count:
                self.buf.append(" | ")
            self.cell_count += 1
            self.in_cell += 1
            return
        if tag == "caption":
            self._flush()
            self.prefix = "表："
            return
        if tag == "pre":
            self._flush()
            self.in_pre = True
            return
        if tag in ("p", "div", "section", "article", "blockquote", "figure", "figcaption", "table"):
            if self.in_cell:
                self.buf.append(" ")
            else:
                self._flush()
            return

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        tag = tag.lower()
        self.handle_starttag(tag, attrs)
        if tag not in self.VOID:
            self.handle_endtag(tag)

    def handle_endtag(self, tag: str) -> None:
        tag = tag.lower()
        if tag in self.VOID:
            return
        if self.open:
            open_tag, skipped = self.open.pop()
        else:
            open_tag, skipped = tag, False
        if skipped:
            self.skip = max(0, self.skip - 1)
            return
        if tag in self.HEADINGS:
            self._flush()
            return
        if tag in ("li", "dt", "dd", "tr", "caption"):
            self._flush()
            return
        if tag in ("ul", "ol", "dl"):
            self._flush()
            self.list_depth = max(0, self.list_depth - 1)
            return
        if tag in ("td", "th"):
            self.in_cell = max(0, self.in_cell - 1)
            return
        if tag == "pre":
            self.in_pre = False
            self._flush()
            return
        if tag in ("p", "div", "section", "article", "blockquote", "figure", "figcaption", "table"):
            if self.in_cell:
                self.buf.append(" ")
            else:
                self._flush()

    def handle_data(self, data: str) -> None:
        if self.skip:
            return
        if self.in_pre:
            self.buf.append(data)
            return
        text = re.sub(r"\s+", " ", data)
        if text.strip() or (self.buf and text):
            self.buf.append(text)

    def result(self) -> str:
        self._flush()
        text = "\n".join(self.lines)
        text = re.sub(r"[ \t]+\n", "\n", text)
        text = re.sub(r"\n{3,}", "\n\n", text)
        return text.strip() + "\n"


def extract_text(html: str) -> str:
    parser = TextExtractor()
    parser.feed(html)
    parser.close()
    return parser.result()


def fetch_page(title: str) -> dict:
    data = http_json(
        {
            "action": "parse",
            "page": title,
            "prop": "text|wikitext|sections|revid|displaytitle",
            "redirects": "1",
            "format": "json",
            "formatversion": "2",
        }
    )
    if "error" in data:
        raise RuntimeError(f"{title}: {data['error'].get('code')} {data['error'].get('info')}")
    page = data["parse"]
    text = extract_text(page.get("text", ""))
    return {
        "title": page["title"],
        "pageid": page["pageid"],
        "revid": page.get("revid"),
        "displaytitle": page.get("displaytitle", page["title"]),
        "sections": [
            {
                "number": s.get("number", ""),
                "line": s.get("line", ""),
                "level": s.get("level", ""),
                "anchor": s.get("anchor", ""),
            }
            for s in page.get("sections", [])
        ],
        "text": text,
        "wikitext": page.get("wikitext", ""),
    }


def sha256(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def page_filename(pageid: int, title: str) -> str:
    safe = re.sub(r'[\\/:*?"<>|]', "-", title).strip().replace(" ", "_")
    return f"{pageid}_{safe}.json"


def wiki_url(title: str, revid: int | None = None) -> str:
    url = SITE + "/w/" + urllib.parse.quote(title.replace(" ", "_"))
    if revid:
        url += "?oldid=" + str(revid)
    return url


def topic_map(config: dict) -> tuple[dict[str, list[str]], dict[str, str]]:
    """返回 页面→主题 和 主题 id→标题。"""
    pages: dict[str, list[str]] = {}
    titles: dict[str, str] = {}
    for topic in config["topics"]:
        titles[topic["id"]] = topic["title"]
        for page in topic["pages"]:
            pages.setdefault(page, []).append(topic["id"])
    return pages, titles


@dataclass(frozen=True)
class PagePlan:
    requested: str
    resolved: str
    topics: list[str]
    remote: dict | None
    local: dict | None
    status: str


def plan_pages(config: dict, index: dict) -> tuple[dict[str, str], list[PagePlan]]:
    page_topics, _ = topic_map(config)
    remote = query_pages(list(page_topics))
    aliases = {**index.get("aliases", {}), **remote["aliases"]}
    local_pages = index.get("pages", {})
    plan = []
    for requested, topics in page_topics.items():
        resolved = resolve_alias(aliases, requested)
        info = remote["pages"].get(resolved)
        old = local_pages.get(resolved)
        if info is None:
            status = "missing_remote"
        elif not old or not old.get("file") or not (PAGES_DIR / old["file"]).is_file():
            status = "missing_local"
        elif old.get("revid") != info["lastrevid"]:
            status = "stale"
        else:
            status = "current"
        plan.append(PagePlan(requested, resolved, topics, info, old, status))
    return aliases, plan


def cmd_sync(args: argparse.Namespace) -> int:
    config = load_config()
    index = load_index()
    aliases, plan = plan_pages(config, index)
    new_pages: dict = {}
    missing: list[str] = []
    fetched = skipped = failed = 0

    for item in plan:
        resolved, info, old = item.resolved, item.remote, item.local
        if item.status == "missing_remote":
            missing.append(resolved)
            print(f"[缺失] {item.requested} -> {resolved}")
            continue

        if item.status == "current" and not args.force:
            new_pages[resolved] = {**old, "topics": item.topics}
            skipped += 1
            continue

        if args.dry_run:
            print(f"[待抓取] {item.requested} -> {resolved} (r{info['lastrevid']})")
            fetched += 1
            continue

        print(f"[抓取] {item.requested} -> {resolved} (r{info['lastrevid']})")
        try:
            page = fetch_page(resolved)
        except Exception as exc:  # noqa: BLE001 - 单页失败不终止整批
            failed += 1
            eprint(f"  失败：{exc}")
            if old:
                new_pages[resolved] = {**old, "topics": item.topics}
            continue

        filename = page_filename(page["pageid"], page["title"])
        record = {
            "title": page["title"],
            "pageid": page["pageid"],
            "revid": page["revid"],
            "timestamp": info.get("timestamp"),
            "url": wiki_url(page["title"], page["revid"]),
            "license": LICENSE_NAME,
            "license_url": LICENSE_URL,
            "fetched_at": now_utc(),
            "sections": page["sections"],
            "sha256": {"text": sha256(page["text"]), "wikitext": sha256(page["wikitext"])},
            "text": page["text"],
            "wikitext": page["wikitext"],
        }
        save_json(PAGES_DIR / filename, record)
        new_pages[resolved] = {
            "pageid": page["pageid"],
            "revid": page["revid"],
            "timestamp": info.get("timestamp"),
            "file": filename,
            "topics": item.topics,
            "section_count": len(page["sections"]),
            "chars": len(page["text"]),
            "url": wiki_url(page["title"], page["revid"]),
        }
        fetched += 1
        time.sleep(args.delay)

    if args.dry_run:
        print(f"预览：待抓取 {fetched}，跳过 {skipped}，缺失 {len(missing)}")
        return 0

    index.update(
        {
            "version": 1,
            "site": SITE,
            "license": {"name": LICENSE_NAME, "url": LICENSE_URL},
            "generated_at": now_utc(),
            "pages": new_pages,
            "aliases": aliases,
            "missing": missing,
        }
    )
    save_json(INDEX_PATH, index, pretty=True)
    write_doc_index(index, config)
    print(
        f"完成：抓取 {fetched}，跳过 {skipped}，失败 {failed}，缺失 {len(missing)}；"
        f"清单 {INDEX_PATH.relative_to(ROOT)}，索引 {DOC_INDEX.relative_to(ROOT)}"
    )
    return 0 if failed == 0 else 1


def cmd_status(args: argparse.Namespace) -> int:
    _, plan = plan_pages(load_config(), load_index())
    stale = missing_local = missing_remote = ok = 0

    for item in plan:
        if item.status == "missing_remote":
            print(f"[远端缺失] {item.requested} -> {item.resolved}")
            missing_remote += 1
        elif item.status == "missing_local":
            print(f"[本地缺失] {item.resolved} (远端 r{item.remote['lastrevid']})")
            missing_local += 1
        elif item.status == "stale":
            print(f"[有更新] {item.resolved}: 本地 r{item.local.get('revid')} -> 远端 r{item.remote['lastrevid']}")
            stale += 1
        else:
            ok += 1
    print(f"一致 {ok}，有更新 {stale}，本地缺失 {missing_local}，远端缺失 {missing_remote}")
    return 0


def cmd_list(args: argparse.Namespace) -> int:
    config = load_config()
    index = load_index()
    pages = index.get("pages", {})
    for topic in config["topics"]:
        print(f"\n## {topic['title']} ({topic['id']})")
        print(topic["note"])
        for title in topic["pages"]:
            resolved = resolve_alias(index.get("aliases", {}), title)
            entry = pages.get(resolved)
            if entry:
                print(
                    f"  {title:<24} r{entry.get('revid')}  {entry.get('section_count', 0):>3} 节  "
                    f"{entry.get('chars', 0):>7} 字  {entry.get('file')}"
                )
            else:
                print(f"  {title:<24} 未抓取")
    return 0


def _heading_lines(lines: list[str]) -> list[tuple[int, int, str]]:
    result = []
    for i, line in enumerate(lines):
        match = re.match(r"^(#{1,6})\s+(.*)$", line)
        if match:
            result.append((i, len(match.group(1)), match.group(2).strip()))
    return result


def _section_key(number: object) -> tuple[int, ...]:
    parts: list[int] = []
    for part in str(number or "0").split("."):
        try:
            parts.append(int(part))
        except ValueError:
            parts.append(0)
    return tuple(parts) or (0,)


def _select_section(lines: list[str], sections: list[dict], spec: str) -> list[str]:
    exact = [s for s in sections if s.get("number") == spec]
    candidates = exact or [s for s in sections if str(s.get("number", "")).startswith(spec + ".")]
    if not candidates:
        raise SystemExit(f"没有匹配的章节号：{spec}")
    section = candidates[0]
    level = int(section.get("level") or 2)
    occurrence = sum(
        1
        for s in sections
        if s.get("level") == section.get("level")
        and s.get("line") == section.get("line")
        and _section_key(s.get("number")) < _section_key(section.get("number"))
    )
    headings = _heading_lines(lines)
    matches = [h for h in headings if h[1] == level and h[2] == section.get("line")]
    if not matches:
        raise SystemExit(f"正文中找不到章节标题：{section.get('line')}")
    start = matches[min(occurrence, len(matches) - 1)][0]
    end = len(lines)
    for index, heading_level, _ in headings:
        if index > start and heading_level <= level:
            end = index
            break
    return lines[start:end]


def cmd_show(args: argparse.Namespace) -> int:
    index = load_index()
    resolved = resolve_alias(index.get("aliases", {}), args.title)
    entry = index.get("pages", {}).get(resolved)
    if not entry:
        eprint(f"未收录：{args.title}（先运行 sync）")
        return 1
    path = PAGES_DIR / entry["file"]
    with path.open(encoding="utf-8") as f:
        page = json.load(f)
    lines = page["text"].splitlines()

    print(f"# {page['title']}")
    print(f"修订 {page.get('revid')} · {entry.get('timestamp') or '时间未知'} · {page.get('url')}")
    if resolved != args.title:
        print(f"重定向：{args.title} -> {resolved}")
    print()

    if args.section:
        lines = _select_section(lines, page.get("sections", []), args.section)
    if args.grep:
        pattern = re.compile(args.grep, re.IGNORECASE) if args.regex else None
        needle = args.grep.casefold()
        context = max(0, args.context)
        keep: set[int] = set()
        for i, line in enumerate(lines):
            hit = bool(pattern.search(line)) if pattern else needle in line.casefold()
            if hit:
                keep.update(range(max(0, i - context), min(len(lines), i + context + 1)))
        lines = [line for i, line in enumerate(lines) if i in keep]
    if args.max_lines and len(lines) > args.max_lines:
        lines = lines[: args.max_lines]
        lines.append(f"……（已截断，共 {len(page['text'].splitlines())} 行；用 --max-lines 0 查看全部）")
    print("\n".join(lines))
    return 0


def cmd_search(args: argparse.Namespace) -> int:
    config = load_config()
    index = load_index()
    page_topics, topic_titles = topic_map(config)
    pattern = re.compile(args.query, re.IGNORECASE) if args.regex else None
    needle = args.query.casefold()
    context = max(0, args.context)
    hits = 0

    for title in page_topics:
        resolved = resolve_alias(index.get("aliases", {}), title)
        entry = index.get("pages", {}).get(resolved)
        if not entry:
            continue
        if args.topic and args.topic not in entry.get("topics", []):
            continue
        path = PAGES_DIR / entry["file"]
        with path.open(encoding="utf-8") as f:
            page = json.load(f)
        lines = page["text"].splitlines()
        for i, line in enumerate(lines):
            matched = bool(pattern.search(line)) if pattern else needle in line.casefold()
            if not matched:
                continue
            hits += 1
            print(f"\n{page['title']}:{i + 1}")
            for j in range(max(0, i - context), min(len(lines), i + context + 1)):
                marker = ">" if j == i else " "
                print(f"  {marker} {lines[j]}")
            if hits >= args.limit:
                print(f"\n达到上限 {args.limit} 条，用 --limit 调整。")
                return 0
    if hits == 0:
        print("没有匹配内容。")
    return 0


def write_doc_index(index: dict, config: dict) -> None:
    pages = index.get("pages", {})
    aliases = index.get("aliases", {})
    missing = set(index.get("missing", []))
    updated = index.get("generated_at", "")
    total = len(pages)
    out: list[str] = []

    def add(*lines: str) -> None:
        out.extend(lines)

    add(
        "# PRTS 机制知识库",
        "",
        "> 数据来源：[PRTS Wiki](https://prts.wiki/)，按 "
        f"[{LICENSE_NAME}]({LICENSE_URL}) 使用并署名。页面由社区维护，"
        "本快照固定到抓取时的修订号；机制结论仍需与官方内容包、当期公告及游戏内实测交叉核对。",
        "",
        f"> 同步时间：{updated} · 页面数：{total} · "
        "检查更新：`python tools/prts-kb/prts_kb.py status`",
        "",
        "## 用法",
        "",
        "```powershell",
        "python tools/prts-kb/prts_kb.py sync                 # 增量抓取清单中的页面",
        "python tools/prts-kb/prts_kb.py status               # 比对远端修订",
        "python tools/prts-kb/prts_kb.py list                 # 查看本地收录",
        "python tools/prts-kb/prts_kb.py show 作战机制 --section 2.8",
        "python tools/prts-kb/prts_kb.py search 仇恨 --context 1",
        "python tools/prts-kb/prts_kb.py index                # 重新生成本页",
        "```",
        "",
        "页面清单与主题在 [tools/prts-kb/pages.json](../../tools/prts-kb/pages.json)；"
        "原始快照（wikitext + 渲染文本）保存在 [data/prts/pages/](../../data/prts/pages/)。",
        "",
        "## 主题",
        "",
        "| 主题 | 页面 | 说明 |",
        "| --- | ---: | --- |",
    )
    for topic in config["topics"]:
        count = sum(1 for title in topic["pages"] if resolve_alias(aliases, title) in pages)
        add(f"| [{topic['title']}](#{topic['id']}) | {count}/{len(topic['pages'])} | {topic['note']} |")
    add("")

    for topic in config["topics"]:
        add(f'<a id="{topic["id"]}"></a>', "", f"## {topic['title']}", "", f"> {topic['note']}", "")
        add("| 页面 | 修订 | 更新时间 | 章节 | 本地文件 |", "| --- | ---: | --- | ---: | --- |")
        for title in topic["pages"]:
            resolved = resolve_alias(aliases, title)
            entry = pages.get(resolved)
            if not entry:
                state = "远端缺失" if resolved in missing else "未抓取"
                add(f"| {title} | — | — | — | {state} |")
                continue
            label = title if resolved == title else f"{title} → {resolved}"
            local = f"[{entry['file']}](../../data/prts/pages/{entry['file']})"
            add(
                f"| [{label}]({wiki_url(resolved, entry.get('revid'))}) | "
                f"r{entry.get('revid')} | {(entry.get('timestamp') or '')[:10]} | "
                f"{entry.get('section_count', 0)} | {local} |"
            )
        add("")

    redirects = {k: v for k, v in aliases.items() if k != v}
    if redirects:
        add("## 重定向", "", "| 清单中的页面 | 实际落盘页面 |", "| --- | --- |")
        for src, dst in sorted(redirects.items()):
            add(f"| {src} | {dst} |")
        add("")

    add(
        "## 维护约定",
        "",
        "- 本页由 `prts_kb.py index` 生成，不要手工编辑；改主题或页面清单请改 `pages.json` 后重新 `sync`。",
        "- 快照用于离线检索规则与公式；引用结论时同时给出页面标题与修订号，便于回溯。",
        "- 活动、关卡与商店数值变化快，以内容包和当期公告为准，PRTS 仅作机制与历史依据。",
        "- 只抓取公开页面，不绕过登录、权限或验证码；请求间隔默认 1 秒。",
        "",
    )
    atomic_write(DOC_INDEX, "\n".join(out))


def cmd_index(args: argparse.Namespace) -> int:
    config = load_config()
    index = load_index()
    if not index.get("pages"):
        eprint("缺少本地索引。请先运行 pwsh -File tools/prts-kb/rebuild-index.ps1 从快照重建；现有文档未修改。")
        return 2
    write_doc_index(index, config)
    print(f"已生成 {DOC_INDEX.relative_to(ROOT)}")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="PRTS Wiki 机制知识库同步与检索")
    sub = parser.add_subparsers(dest="command", required=True)

    sync = sub.add_parser("sync", help="增量抓取清单页面")
    sync.add_argument("--force", action="store_true", help="忽略本地修订号，全部重抓")
    sync.add_argument("--dry-run", action="store_true", help="只显示将抓取的页面")
    sync.add_argument("--delay", type=float, default=1.0, help="页面之间的间隔秒数（默认 1.0）")
    sync.set_defaults(func=cmd_sync)

    status = sub.add_parser("status", help="比对远端修订号")
    status.set_defaults(func=cmd_status)

    listing = sub.add_parser("list", help="查看本地收录状态")
    listing.set_defaults(func=cmd_list)

    show = sub.add_parser("show", help="输出单页正文")
    show.add_argument("title")
    show.add_argument("--section", help="章节号，如 2.8 或 5.2.1")
    show.add_argument("--grep", help="只保留匹配行")
    show.add_argument("--regex", action="store_true", help="把 --grep 当作正则")
    show.add_argument("--context", type=int, default=1, help="--grep 的上下文行数")
    show.add_argument("--max-lines", type=int, default=0, help="最多输出行数，0 为不限")
    show.set_defaults(func=cmd_show)

    search = sub.add_parser("search", help="在本地快照中检索")
    search.add_argument("query")
    search.add_argument("--topic", help="只搜某个主题 id")
    search.add_argument("--regex", action="store_true", help="把查询当作正则")
    search.add_argument("--context", type=int, default=1, help="上下文行数")
    search.add_argument("--limit", type=int, default=40, help="最多命中条数")
    search.set_defaults(func=cmd_search)

    index = sub.add_parser("index", help="重新生成 docs/kb/index.md")
    index.set_defaults(func=cmd_index)

    return parser


def main(argv: list[str] | None = None) -> int:
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
        sys.stderr.reconfigure(encoding="utf-8")
    parser = build_parser()
    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
