# 官方数据表与内容包

本文说明当前提取、索引与查询入口。逐表字段、旧版本数量和格式调研见[原清单归档](../archive/common-docs-2026-11-17/data/01-tables.md)。

## 维护入口

- `tools/data-package/src/main.rs`：CLI、官方资源提取与包生成。
- `tools/data-package/src/indexer.rs`：schema 驱动的索引构建。
- `crates/dtnext-data/src/`：运行期包、记录、schema 与索引读取。
- 实际包的 `manifest.json`、`schema.json` 与 `index/`：本版本可用的表和字段。

## 构建与索引

从仓库根目录调用；将占位路径换成实际输入。命令按任务执行，已有内容包可直接复用。

```powershell
. ./scripts/env.ps1
cargo run -p data-package -- build --input "<dat目录>" --hot-update "<hot_update_list.json>" --output data
cargo run -p data-package -- index --package "data/pkg/<content_hash>" --schemas "<schema目录>"
```

`build` 按热更清单 CID 选择白名单表的资源，提取 TextAsset 载荷并识别 FBO 或 AES-JSON。`index` 为可识别的 FBO 表生成索引与 schema 元数据；缺 schema 或不支持索引的表可能跳过。

```text
data/pkg/<content_hash>/
  manifest.json
  tables/<table>.fbo 或 <table>.json
  schema.json
  index/<table>.<container>.idx
```

`schema.json` 与索引由索引步骤补充，不应仅凭目录存在就推断字段查询可用。工具会报告缺表，`build` 并非缺表即失败；需要判断某项能力时，看它实际依赖的表与索引。

卫戍协议共享与赛季结构可从匹配版本的 C# 类型声明补全 `activity_table` schema，再运行上述索引命令。脚本保留其他机制已有的 schema，覆盖 AutoChess 可达类型、嵌套版本字典和相关枚举。

```powershell
pwsh -NoProfile -File scripts/autochess-schema.ps1 -Reference "<客户端类型声明.cs>"
```

## 运行期查询

`Package::open` 打开内容包，FBO 和索引使用 mmap，JSON 表保留自身读取路径。常用接口为 `record`、`record_list`、`root_record`、`keys`、`enum_name`。

- 表、容器和字段名从本包 schema 或记录结构取得，不按旧 JSON 导出形状猜测。
- 缺 schema 的旧包可能以空 schema 打开，不能据此声称结构化字段查询成功。
- `keys` 的调用方在顺序影响状态或随机结果时显式排序。
- 游戏数值优先由规则读取内容包；解析层处理格式，规则层处理业务。

## 自定义内容

可为指定基础包追加一份最大 8 MiB 的 JSON。`base_content_hash` 取自该包的 `manifest.json`。切换基础包时，先按新包的 schema 和枚举核对记录，再更新此值。`records` 中每项指定 `table`、`container`、`id` 和 `fields`。字段名完全沿用 schema 中的拼写，枚举写整数，字典向量写成 `[{"Key": ..., "Value": ...}]`。同一容器中的 ID 必须唯一。省略可选字段可沿用现有规则的缺省值。[示例清单](../../config/custom-content.example.json)

| 内容 | 新增记录与现有流程 |
| --- | --- |
| 干员 | `character_table.Characters` 登记干员及精英阶段，`skill_table.Skills` 和 `skin_table.CharSkins` 可追加技能及皮肤。关卡首通、剧情奖励或种子邮件用 `CHAR` 发放干员。默认皮肤 ID 为 `<charId>#1`。 |
| 地图 | `stage_table.Stages` 登记关卡，`LevelId` 关联地图资源，`ZoneId` 关联现有区域或新增的 `zone_table.Zones`。可用 `UnlockCondition` 接在一关结算之后。`StageValidInfo` 和 `StageStartConds` 可为同一清单里的新关添加开放时间和开局条件。纯剧情节点使用 `IsStoryOnly: true`。 |
| 剧情 | `story_table.Stories` 登记 AVG 触发及完成条件，`NeedCommit: true` 允许客户端提交完成状态。`story_review_table.StoryReviews` 可登记回顾组、剧情脚本 ID 和解锁条件，首次阅读请求满足条件后会写入回顾条目。 |

离线检查会报告基础包哈希、自定义文件 SHA-256 和记录条数，并校验字段类型及干员、技能、区域、关卡等引用。通过后可在 TOML 顶层设置 `custom_content_path`，或用 `--custom-content` 启动。首次试用可使用独立存档目录。玩家已获得的干员和关卡进度含自定义 ID，恢复该存档时请使用配套内容文件。

```powershell
. ./scripts/env.ps1
$pkg = 'data/pkg/<基础包哈希>'
$content = 'config/custom-content.example.json'
cargo run -p dtnext-bin --bin dtnext -- --package $pkg --custom-content $content --check-custom-content
```

示例《潮线以外》的序章首通授予原创干员「渡灯」，并解锁普通关 `custom_lantern_path`。用战斗求解器可以读取自备的地图 JSON、验证网格和敌人路径，以及模拟部署。示例只使用单路、单波和一个原创敌人。

```powershell
$roster = Join-Path $env:TEMP 'dtnext-custom-content-roster.json'
'[{"charId":"char_9901_lantern","phase":0,"level":1}]' | Set-Content -Encoding utf8 $roster
cargo run -p battle-solver -- --package $pkg --custom-content $content --stage custom_lantern_path --levels tools/battle-solver/examples/level_dtnext_lantern.json --roster $roster --max-evaluations 4 --json
```

使用原生客户端时，客户端须安装相同 ID 的表项，以及相应的干员模型、头像、关卡数据、场景、AVG 文本等资源。剧情资源按 `GameData/Story/<剧情 ID>` 寻址，回顾的 `StoryTxt` 指向同一脚本。地图 JSON 示例用于离线模拟。客户端新增条目的注册及资产制作需要配套工具，现有[资源补丁](../resource-updates.md#客户端资源分发与历史配置)面向已进入热更清单的同名 bundle。

## 按需操作

`list` 用于单包 TextAsset 定位，`scan` 用于目录清点，`verify --package` 核对已登记文件、哈希、载荷与索引。缺表报告与已登记文件通过是两件事，按当前问题解释结果。完整参数用 `cargo run -p data-package -- --help` 查看。

资源发布链的 `current.json → releases/<id>/release.json` 与内容包目录不同，发布和启动导入见[资源更新](../resource-updates.md)。
