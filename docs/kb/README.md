# PRTS 机制知识库

本目录把 [PRTS Wiki](https://prts.wiki/) 中与私服实现相关的机制、公式和玩法规则抓成固定修订号的本地快照，供规则实现、审计和排查时离线检索。页面清单与主题见 [index.md](index.md)（生成文件）。

## 使用

在仓库根目录执行，Python 3.10+，只用标准库：

```powershell
# 增量同步清单中的页面，已有相同修订号会跳过
python tools/prts-kb/prts_kb.py sync

# 比对本地与 PRTS 当前修订，不下载正文
python tools/prts-kb/prts_kb.py status

# 查看收录情况
python tools/prts-kb/prts_kb.py list

# 按章节查看
python tools/prts-kb/prts_kb.py show 作战机制 --section 2.8
python tools/prts-kb/prts_kb.py show 游戏数据基础 --section 5.2.1

# 全文检索，默认带 1 行上下文
python tools/prts-kb/prts_kb.py search 仇恨
python tools/prts-kb/prts_kb.py search 元素损伤 --topic combat --context 2
```

`sync` 默认每页间隔 1 秒，只抓公开页面，不绕过登录、权限或验证码。单页失败不会中断整批，结束后会汇总失败与缺失页面。

## 常用入口

| 想查什么 | 命令 |
| --- | --- |
| 物理／法术／元素／真实伤害公式 | `python tools/prts-kb/prts_kb.py show 游戏数据基础 --section 5.2` |
| 攻速、重量、移速、阻挡半径 | `python tools/prts-kb/prts_kb.py show 游戏数据基础 --section 5.5` |
| 索敌概念、攻击范围与视野 | `python tools/prts-kb/prts_kb.py show 作战机制 --section 1` |
| 伤害、Buff、伤判与生命流失 | `python tools/prts-kb/prts_kb.py show 作战机制 --section 2` |
| 仇恨值与仇恨过滤器 | `python tools/prts-kb/prts_kb.py show 仇恨 --section 1` |
| 异常效果与抗性 | `python tools/prts-kb/prts_kb.py show 异常效果` |
| 元素损伤与爆发 | `python tools/prts-kb/prts_kb.py show 元素` |
| 部署费用与再部署惩罚 | `python tools/prts-kb/prts_kb.py show 部署费用` |
| 集成战略规则 | `python tools/prts-kb/prts_kb.py show 集成战略` |
| 跨页面找关键词 | `python tools/prts-kb/prts_kb.py search 元素损伤 --context 1` |

章节号对应 PRTS 页面自身的编号；页面改版后编号可能变化，用 `show <标题>` 先看章节标题，或改用 `search`。

## 目录

| 位置 | 内容 |
| --- | --- |
| `tools/prts-kb/pages.json` | 页面清单：主题、说明、PRTS 页面标题 |
| `data/prts/index.json` | 快照清单：页面→修订号、时间、本地文件、主题、别名 |
| `data/prts/pages/*.json` | 单页快照：元数据、章节、渲染文本、原始 wikitext、SHA256 |
| `docs/kb/index.md` | 生成的主题索引与页面表，含 PRTS 修订链接 |
| `tools/prts-kb/README.md` | 工具参数、清单格式与维护方式 |

## 收录原则

- 优先收录机制与规则：属性、伤害、攻速、位移、索敌、仇恨、异常、元素、费用、技能、关卡与玩法规则。
- 数值以官方内容包为准；PRTS 用于机制、公式、条件与历史规则，不替代内容包查表。
- 活动、卡池、商店等会随版本变化，引用时注明页面修订号；必要时再核对当期官方公告。
- 消歧义页只作导航，清单中替换为它指向的实质页面；纯前端动态生成的目录页不收。

## 快照格式

每个页面 JSON 包含：

- `title` / `pageid` / `revid` / `timestamp` / `url`：页面身份与固定修订链接。
- `sections`：PRTS 章节号、标题、层级，用于 `show --section`。
- `text`：由渲染 HTML 压成的纯文本，表格保留为 `|` 分隔行，适合检索。
- `wikitext`：原始模板文本，便于核对表格与模板参数。
- `sha256`：两类正文的摘要，用于判断内容是否变化。

索引文件由工具维护；不要手工改 `data/prts/index.json` 或 `docs/kb/index.md`。

## 引用与许可

PRTS 内容按 [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/) 提供，要求署名、非商业使用并以相同方式共享。引用本库结论时保留页面标题与修订号；对外分发快照时保留本说明与索引中的许可声明。

PRTS 页面由社区维护，修订时间与游戏客户端版本不一定同步。遇到与内容包、实测或官方公告冲突时，以版本证据为准，并在对应调研或审计记录中注明分歧。
