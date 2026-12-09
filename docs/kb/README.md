# PRTS 机制知识库

[主题索引](index.md)列出已收录的 [PRTS Wiki](https://prts.wiki/) 页面及固定修订链接。用快照离线查机制、公式和活动规则；数值以对应版本的内容包为准。Wiki 修订时间不等于客户端版本，和内容包、实测或官方公告有分歧时应注明。

## 检索

在仓库根目录运行。PowerShell 7.5+ 通过原生读取器使用官方 simdjson（固定版本 3.12.3）扫描快照。首次需要 GNU C++17 编译器（g++，也可用 CXX 指定）以及准备固定源码：

```powershell
pwsh -NoProfile -File tools/prts-kb/rebuild-index.ps1 -PrepareSimdjson
# 已缓存源码后，重建完全离线
pwsh -NoProfile -File tools/prts-kb/rebuild-index.ps1
```

下面是现有检索命令，使用 Python 3.10+，无需安装依赖：

```powershell
python tools/prts-kb/prts_kb.py list
python tools/prts-kb/prts_kb.py show 游戏数据基础 --section 5.2
python tools/prts-kb/prts_kb.py search 元素损伤 --topic combat --context 2
```

章节号沿用 PRTS 页面；改版后可用 `show <标题>` 查看当前快照中的章节。完整参数见各子命令的 `--help`。

## 更新快照

```powershell
python tools/prts-kb/prts_kb.py status
python tools/prts-kb/prts_kb.py sync
```

`status` 核对远端修订号和本地快照是否存在。`sync --dry-run` 只显示待更新页面，`sync` 下载这些页面并更新索引。单页失败时保留旧快照，批次结束后列出失败与缺失项。只需用本地快照重建索引时，运行上面的 `rebuild-index.ps1`，不使用在线同步缓存。

- [页面清单](../../tools/prts-kb/pages.json)按主题排列；增删页面后运行 `sync`。收录有实质规则的页面，不收消歧义页或纯动态目录。删除清单项不会删除旧快照。
- 本地快照索引 data/prts/index.json 不入库，记录修订号和本地文件。离线重建要求清单与快照标题一致；在线同步生成的别名和缺失项是本次同步的诊断，不从离线快照猜测。快照索引和[主题索引](index.md)均由工具生成，不手工修改。
- [单页快照](../../data/prts/pages/)包含固定修订链接、章节、正文和摘要。检索用 `text`；复杂表格和模板参数看 `wikitext`。

## 引用与许可

PRTS 内容按 [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) 提供。引用时保留页面标题与修订号；对外分发快照时保留署名与索引中的许可声明，限非商业使用，并以相同方式共享。
