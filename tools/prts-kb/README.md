# prts-kb

PRTS Wiki 快照工具：按 [pages.json](pages.json) 增量抓取页面，保存 wikitext 与渲染文本，并生成 [docs/kb/index.md](../../docs/kb/index.md)。知识库的使用与收录原则见 [docs/kb/README.md](../../docs/kb/README.md)。

## 命令

```powershell
python tools/prts-kb/prts_kb.py sync [--force] [--dry-run] [--delay 1.0]
python tools/prts-kb/prts_kb.py status
python tools/prts-kb/prts_kb.py list
python tools/prts-kb/prts_kb.py show <标题> [--section 2.8] [--grep 文本 [--regex]] [--context 1] [--max-lines 0]
python tools/prts-kb/prts_kb.py search <文本> [--topic combat] [--regex] [--context 1] [--limit 40]
python tools/prts-kb/prts_kb.py index
```

- `sync`：批量查询当前修订号，只重抓变化的页面；`--force` 全部重抓，`--dry-run` 只列出待抓页面。
- `status`：只比对修订号，不下载正文；有更新时再运行 `sync`。
- `show`：输出本地正文；`--section` 使用 PRTS 章节号（如 `2.8`、`5.2.1`），`--grep` 过滤行。
- `search`：在渲染文本中做不区分大小写的子串或正则检索。
- `index`：仅根据现有快照重新生成索引，不访问网络。

## 页面清单

`pages.json` 的 `topics` 是有序数组，每项包含 `id`、`title`、`note` 和 `pages`。`pages` 填 PRTS 页面标题；重定向由工具自动解析并记入索引的别名表。

新增页面后运行 `sync`，索引会按主题顺序重建。删除页面时同时从清单移除；对应快照文件会留在 `data/prts/pages/`，不再出现在索引中，需要时手工清理。

## 抓取行为

- 使用 MediaWiki `action=query` 查询修订号，`action=parse` 获取渲染 HTML、wikitext 与章节。
- 请求头带工具标识、中文语言偏好与 PRTS Referer；默认每页间隔 1 秒，遇到 429/5xx 按退避重试。
- 单页失败保留旧快照并继续；汇总输出抓取、跳过、失败与缺失数量。
- 快照按 `pageid_标题.json` 写入 `data/prts/pages/`，标题中的文件系统非法字符替换为 `-`。

## 限制

- 只依赖标准库，不处理登录、验证码或权限页面。
- `text` 是面向检索的纯文本，复杂表格会压成 `|` 分隔行；精确模板参数看同一 JSON 中的 `wikitext`。
- PRTS 的修订时间与游戏客户端版本不保证同步，机制结论仍需结合内容包与实测。
