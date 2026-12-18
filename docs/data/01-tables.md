# 官方数据表与内容包

## 维护入口

- `tools/data-package/src/main.rs`：CLI、输入参数与命令分发；[读取资源包](../../tools/data-package/src/bundles/)与[构建内容包](../../tools/data-package/src/package/)由各自模块处理。
- 打包、追加索引、离线校验和运行时加载共用[内容包清单](../../crates/dtnext-data/src/manifest.rs)。追加索引时保留其他阶段写入的元数据，清单的容器与条目总数同时计入已有索引和本次写入的索引。候选发布要求每张 FBO 表通过 schema 查找和索引构建，且全包至少产出一个索引容器。运行时可按需选择业务表。
- [索引构建](../../tools/data-package/src/package/index/containers.rs)和运行时按同一套 [FBO 字节读取](../../crates/dtnext-data/src/fbo.rs)定位字段和字符串。键中的无效 UTF-8 沿用离线索引的替换字符，运行时的字符串字段只返回合法 UTF-8。索引文件的编解码和校验见 [DPI1 格式](../../crates/dtnext-data/src/index/format.rs)。
- `data-package custom-content`：原创干员、关卡和剧情工程的初始化、校验及导出。
- `crates/dtnext-data/src/`：运行期包、记录、schema 与索引读取。
- 实际包的 `manifest.json`、`schema.json` 与 `index/`：本版本可用的表和字段。

## 构建与索引

从仓库根目录调用；将占位路径换成实际输入。命令按任务执行，已有内容包可直接复用。

```sh
cargo xtask run data-package build --input "<dat目录>" --hot-update "<hot_update_list.json>" --output data
cargo xtask run data-package index --package "data/pkg/<content_hash>" --schemas "<schema目录>"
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

清单的 `tables` 记录每张表的来源、解码方式、文件路径和载荷 SHA-256。构建器按表名排序，将每张表的 `表名:解码方式:载荷哈希` 加换行后依次输入 SHA-256，十六进制结果即目录名 `content_hash`。索引步骤向同一清单补充 schema 和容器信息。资源更新器另用 `release.json` 文件字节的 SHA-256 作为资源发布 ID。[构建实现](../../tools/data-package/src/package/build.rs) · [资源发布](../resource-updates.md)

每个可索引容器对应一份 DPI1 文件，同一张表可以有多个容器。32 字节小端头之后依次是记录偏移表、键偏移表和键字节池。两张偏移表各含 `count` 个 `u32`。清单记录生成的容器和文件，运行期通过表名与容器名选择索引。[DPI1 编解码](../../crates/dtnext-data/src/index/format.rs)

卫戍协议共享与赛季结构可从匹配版本的 C# 类型声明补全 `activity_table` schema，再运行上述索引命令。该命令保留其他机制已有的 schema，覆盖 AutoChess 可达类型、嵌套版本字典和相关枚举。

```sh
cargo xtask autochess-schema --reference "<客户端类型声明.cs>"
```

## 运行期查询

`Package::open` 打开内容包，FBO 和索引使用 mmap，JSON 表保留自身读取路径。常用接口为 `record`、`record_list`、`root_record`、`keys`、`enum_name`。

- `List::records` 按原序遍历有效表项。`record::rows`、`record::strings`、`record::key_values` 对缺失列表返回空迭代器，跳过不可读项。需要保留位置或拒绝坏项时逐项按下标读取。
- `Record::dict_record` 在首个匹配键处停止，缺值时返回空。`record::key_values` 保留所有有效键值对和重复键，适合跳过无效行后继续匹配。
- 表、容器和字段名从本包 schema 或记录结构取得，不按旧 JSON 导出形状猜测。
- 缺 schema 的旧包可能以空 schema 打开，不能据此声称结构化字段查询成功。
- `keys` 的调用方在顺序影响状态或随机结果时显式排序。
- 游戏数值优先由规则读取内容包；解析层处理格式，规则层处理业务。

## 行为字段账本

以国服 2.8.01 内容快照 [`c9e02612`](https://github.com/Kengxxiao/ArknightsGameData/tree/c9e02612fd2129653135c27b6e4409440caf14cf/zh_CN/gamedata/excel) 为对照，不把公开导出当作当前运行包或官服存档。合入新的消费路径时，同步更新本表的状态和验收条件。用运行包 `schema.json`、实际 `Package` 读取结果和调用端共同证明字段已用到，不能把文本搜索当成完工。

| 领域和字段 | 本版本对照／状态 | 消费、验收与回退 |
| --- | --- | --- |
| 新人 `OpenServer.Constant.ResFullOpenUnlockStageId`、`ResFullOpenDuration` | `main_00-10`／14；内容包可读，接入按包缓存的 [资源关规则](../../crates/dtnext-rules/src/activities/attendance/open_server/v3.rs) | 首次真实通关与结算同一候选态开钟；用两个不同门槛或时长的隔离包，查 0-10、1-10、过期、公共全开、重登、无配旧包。没有开始时间的旧导入档不当作刚解锁。 |
| 初始干员、钱包、公招标签 `InitCharIdList`／`InitPlayerGold`／`InitPlayerDiamondShard`／`InitRecruitTagList` | 有字段、发放时点未确认；四名干员、10000 龙门币、500 合成玉、标签 1–5 | 保留 [首登路径](../../crates/dtnext-rules/src/account/onboarding.rs)；要有登录、两段教学和公招首槽各节点实得变化才修改，不能把客户端常量直接灌入老档或新号。 |
| 新人礼包签到 `NewbieCheckInPackageList`、新人池 `NewbeeGachaPoolClient` | 分期礼包路径与免费新手签到不同；新人池 380／21 已读，保底节点待证 | 未确认付费订阅入口、权益回执或具体保底序号时不做新发奖或改计数。 |
| 生日 `LeapBirthdayRewardMonth/Day`、`BirthdaySettingShowStageId` | 2/28、`tr_05`；出生日期已能绑定，尚无生效的同版邮件附件/补发依据 | 不按「Show」字段推断服务端拒绝，也不猜邮件奖励。对照 2/29 本年判定、首登去重与错过补发。 |
| 信用 `GameDataConsts.CreditLimit` | 300；[只读诊断](../../crates/dtnext-rules/src/economy/credit_shop.rs)读取阈值，不是现行扣减上限 | [跨日商店刷新](../../crates/dtnext-rules/src/economy/credit_shop.rs)仍不改钱包。第一天超额是否原地保留或退还以及通知不能从常量推出；待有 299/300/301、首次跨日、再次跨日和旧档证据再接钱包写入。 |
| 理智 `PlayerApRegenSpeed` | 6 分钟/点；[理智时钟](../../crates/dtnext-rules-core/src/item/ap.rs)从生效包按秒读取 | 余额预览、扣除、发放、退款和同步共用周期。换包先用已记账周期或可证实的本地 360 秒旧周期结算，未满一格按比例向下换算；来源不明的旧导入档在切换时不追发。缺包或字段不可用时保留已记账周期，无记录沿用 360 秒兼容行为。 |
| 常规养成 EXP/COST、模组 `IsSpecialEquip` | EXP／养成成本已消费；专属模组的适用规则与基础属性不能混 | 先由 [养成](../../crates/dtnext-rules/src/account/char_growth.rs) 和 [模组](../../crates/dtnext-rules-core/src/equipment.rs) 的现有领域视图核查；规划器仅提示适用模式，不能按一个标记拒绝所有非专属玩法。 |
| 基建 `ManpowerDisplayFactor` | 360000；现有存档 raw 单位，声明与代码等价 | 不热切存档单位。异构包要显式拒绝或先做双向换算与回退；继续使用服务器/规划器共享规则。 |
| Mission `TemplateType`、普通 `CountEndTs` | 前者已读，样本与 `Param[0]` 等价；后者无正值，部分活动已消费期限 | 不新增重复条件；活动资格、领奖窗口和实发回执独立，保留一键领奖动态回扫。 |
| 集成战略勋章 `Template/UnlockParam` | 已导入；六种值原未派发：投钱、负载移动、协语、剧目、特区入场、严格节点（两枚） | 计数必须来自玩法实际成功事件。普通通关次数不能替代严格节点；达到阈值、结算回执、失败重试、区分模式分别核对。 |
| 连战 `MultipleActionOpen`、`DefaultMin/MaxMultipleBattleTimes` | 当前 true、1/10；Lua 已读，旧 Rust 2..=10 含协议保护 | 区分单战与新建批次，运行时只读生效包，不能改变在途回执。验证关闭新建仍允许单场，限制改变能从管理前置和战斗入口同时看到。 |
| 剧情、演习、掉落展示及活动期次 | `NeedCommit`、引导增量已读；旧练习券费用按版本规则被覆盖，展示奖励不是实发 | 沿用 [战斗策略](../../crates/dtnext-rules/src/combat/battle/policy.rs)；跨版本结算按原输入，遇到缺失的关键规则拒绝静默推断。 |
| 卫戍／Multiplay、好友与运营 | 状态机和提交顺序不是内容字段；赛季资料、好友上限等在本领域消费 | 玩法隔离；房间与玩家落盘回执分开，好友关系先落库再通知，已提交回放不重算。 |
| 桌面、CLI、Lua、AI 与发布信息 | 内容 hash 与资源 release ID 不等同于外挂规则实际生效版本 | 客户端使用管理端提供的实际规则摘要，不用本地资源表推测另一服务实例。信息缺失时显示未知，不伪造版本。 |

### 信用结转的证据闸门

- **表与行为分开验证。** 在持有真实 CN 2.8.01 内容包时，把 `DTNEXT_REGRESSION_PACKAGE` 指向同一个只读 `pkg/<contentHash>` 目录，运行 `cargo test --locked --offline -p dtnext-rules --lib credit_limit_loads_official_resource_package -- --ignored`。测试直接使用管理端调用的 accessor；它只验证 `CreditLimit=300`，不证明扣减或通知。已用同一实现读过两个本地真实 FBO：CN 2.8.01（资源 `26-12-04-09-50-50-85827892`）和 2.7.91（`26-11-13-06-34-18-84612175`），都是 300。
- **首超额的公开记载不一致。** [PRTS 采购中心](https://prts.wiki/w/采购中心#信用交易所) 区分国服首次保留、后续 04:00 清除；[PRTS 新人入门](https://prts.wiki/w/新人入门) 说首次返还，未明确是否是邮件附件；[Terra Wiki](https://arknights.wiki.gg/wiki/Credit) 的英文资料描述每日清除、第一次发提醒。因此这些二手记载不能确定同版本国服首次的余额落点、邮件类型或切日事务顺序。
- **商店进度、昨日可领信用和钱包是三件事。** `credit_shop::refresh_daily` 维护日期及累计消费基线，`social_credit::refresh_daily` 维护昨日可领奖励，消费和发放实际写 `status.socialPoint`。任何自动扣减都不能挂在展示过滤上，也不能将这些已有日期当作旧导入钱包的结转证明。
- **最小对照验收（待有获准的同区同版测试账户与脱敏采样）。** 留 299、300、301 点，分别记录 04:00 前以及之后第一次同步的 `status.socialPoint`、昨日可领值、是否有信件及其附件类型和数量；先查余额再领取；复测同日重登、不在线跨两日、第二次超额。记录区服、客户端版本、资源版本与时间，剔除账号标识与凭据。若证据支持写入，只在候选事务中同时推进钱包、结转日与提醒幂等键；没有可靠切日标记的旧导入不追扣。

## 自定义内容

可为指定基础包追加一份最大 8 MiB 的 JSON。`base_content_hash` 取自该包的 `manifest.json`。切换基础包时，先按新包的 schema 和枚举核对记录，再更新此值。`records` 中每项指定 `table`、`container`、`id` 和 `fields`。字段名完全沿用 schema 中的拼写，枚举写整数，字典向量写成 `[{"Key": ..., "Value": ...}]`。同一容器中的 ID 必须唯一。省略可选字段可沿用现有规则的缺省值。

| 内容 | 新增记录与现有流程 |
| --- | --- |
| 干员 | `character_table.Characters` 登记干员及精英阶段，`skill_table.Skills` 和 `skin_table.CharSkins` 可追加技能及皮肤。关卡首通、剧情奖励或种子邮件用 `CHAR` 发放干员。默认皮肤 ID 为 `<charId>#1`。 |
| 地图 | `stage_table.Stages` 登记关卡，`LevelId` 关联地图资源，`ZoneId` 关联现有区域或新增的 `zone_table.Zones`。可用 `UnlockCondition` 接在一关结算之后。`StageValidInfo` 和 `StageStartConds` 可为同一清单里的新关添加开放时间和开局条件。纯剧情节点使用 `IsStoryOnly: true`。 |
| 剧情 | `story_table.Stories` 登记 AVG 触发及完成条件，`NeedCommit: true` 允许客户端提交完成状态。`story_review_table.StoryReviews` 可登记回顾组、剧情脚本 ID 和解锁条件，首次阅读请求满足条件后会写入回顾条目。 |

服务端可以用 `--package <基础包> --custom-content <清单> --check-custom-content` 单独校验记录和表间引用。通过后在 TOML 顶层设置 `custom_content_path`，或用 `--custom-content` 启动。首次试用可使用独立存档目录。恢复已含自定义 ID 的存档时，使用配套内容文件。

### 创作、检查和导出

`init` 写入绑定选定基础包的空白 `custom-content.json`。至少添加一条实际记录再运行 `check` 或 `build`。工程、输出目录须使用新名称。

先创建 `run/` 目录，并将下方占位符替换为基础包哈希。

```sh
cargo xtask run data-package custom-content init --package "data/pkg/<基础包哈希>" --project run/custom-project
cargo xtask run data-package custom-content schema --package "data/pkg/<基础包哈希>" --table character_table --container Characters
cargo xtask run data-package custom-content check --package "data/pkg/<基础包哈希>" --project run/custom-project
cargo xtask run data-package custom-content build --package "data/pkg/<基础包哈希>" --project run/custom-project --output run/custom-build
```

在工程的 `custom-content.json` 编辑表项。普通关地图按 `levels/<LevelId>.json` 放置，AVG 脚本按 `stories/<剧情 ID>.txt` 放置。若回顾引用独立原创脚本，也可按其 `StoryTxt` 放置。可选 `assets.json` 用数组登记原创美术、模型、场景或预构建 bundle，每项写 `address` 和工程内相对路径 `file`。`check` 会检查地图网格、剧情文本、路径与地址冲突；`schema` 可查询当前包的字段名和嵌套类型。

| 导出文件 | 用途 |
| --- | --- |
| `server/custom-content.json` | 服务端可直接加载的原始清单，SHA-256 与被校验的文件一致。 |
| `client/tables/` | 按表、容器和 ID 分组的新增记录，供客户端注册工具导入。 |
| `client/asset-catalog.json`、`client/assets/` | 资源地址、SHA-256、大小和原创文件。LevelData 与 AVG 以 `GameData/Levels/<LevelId>` 和 `GameData/Story/<剧情 ID>` 寻址。 |
| `client/unity/DoctorateNextCustomBundles.cs` | Unity 编辑器脚本，用于将地图 JSON 和 AVG 文本制作成 Windows64 TextAsset bundle。 |
| `client/check-native.lua` | 通过 PC Lua 桥只读核对新增表项是否已注册。记录多于 128 条时会增加后续脚本。 |

上述校验针对工程和服务端内容，不能证明原生场景可加载或敌人路径可通行。[离线战斗规划](../../tools/battle-plan/README.md)读取资源发布和配套关卡，不会自动纳入工程里的自定义地图。

### Unity 打包与原生核对

将导出的 `.cs` 放进自有 Unity 工程的 `Assets/Editor/`。使用与目标相符、已安装 Windows 构建模块的编辑器。脚本读取并校验目录中的 JSON 和 TXT 源，按明确地址打进 `dtnext-custom-content.bundle`。`supplied` 类型的素材仍可在各自的制作工程处理。bundle 输出需位于 `Assets` 和 `Packages` 之外，并使用一个尚未创建的目录。[Unity BuildAssetBundles API](https://docs.unity3d.com/cn/2021.3/ScriptReference/BuildPipeline.BuildAssetBundles.html)

```sh
"<Unity 编辑器路径>" -batchmode -quit -buildTarget Win64 -projectPath "<工程路径>" -executeMethod DoctorateNext.CustomContentBundles.Build -dtnCatalog "<仓库绝对路径>/run/custom-build/client/asset-catalog.json" -dtnBundleOutput "<输出目录>"
```

客户端接入需要将表项注册到对应原生数据库，并登记资源索引、干员模型、头像和关卡场景。原生关卡还须符合目标客户端使用的序列化格式。已有[资源补丁](../resource-updates.md#客户端资源分发与历史配置)面向已进入热更清单的同名 bundle。安装配套内容后可用已启用本地 Lua 调试的 PC 客户端执行只读核对。事件里的 `P` 表示表中有此 ID，`M` 表示缺失，`U` 表示当前客户端表结构不支持检查，`N` 表示表尚未初始化。每页按清单原始顺序检查最多 128 条。

```sh
cargo xtask run bridge-cli lua-eval --file "run/custom-build/client/check-native.lua" --chunk custom-content-native
cargo xtask run bridge-cli events --plugin lua --kind lua --limit 20
```

## 按需操作

`list` 用于单包 TextAsset 定位，`scan` 用于目录清点。用 `verify` 离线核对已登记的表、载荷哈希、索引和 schema，不写回文件：

```sh
data-package verify --package "<内容包目录>" --json
data-package verify --resource-root data/resources --release "<发布 ID>" --json
data-package verify --package "<内容包目录>" --require-table stage_table --optional-table building_data --json
data-package verify --package "<内容包目录>" --contract "<工作流依赖.json>" --json
```

- 不要求未登记的表默认存在，旧版或裁剪包仍可通过已登记文件校验。`--complete` 明确要求当前构建器的完整表清单。按工作流核对时，必选表未登记与任意已登记文件丢失是不同错误；可选表未登记只做提示，不能掩盖已登记文件损坏。
- `contentHash` 只标识表载荷，不包含 schema 与索引。`packageFingerprint` 则由实际读取的清单、表、schema、索引文件的路径及 SHA-256 计算；同载荷换 schema 也会改变指纹。可把已核对的值交给 `--expect-content-hash` 或 `--expect-fingerprint`。比较 `artifacts` 中的逐文件哈希可定位差异；没有发布校验时不推断客户端版本。
- `--resource-root` 先校验所选完整发布，未指定 `--release` 时只读当前指针，不回退到其他版本。报告分别给出发布 ID、客户端版本与资源版本，不用其中一项代替另一项。
- `--json` 输出包括 `packageIntegrity`、`workflow`、探针结果和含修复提示的 `issues`；有错误时仍为非零退出码。通过已登记文件校验不等于业务兼容，通过探针也只证明列出的依赖和代表记录。

工作流契约由各调用方维护。示例：

```json
{
  "version": 1,
  "requiredTables": ["stage_table"],
  "optionalTables": ["building_data"],
  "probes": [
    {"table": "stage_table", "container": "Stages", "key": "main_01-07", "field": "StageId", "type": "string"}
  ]
}
```

探针也可用 `class` 替换 `container` 和 `key` 读取 FBO 根字段，或用 `pointer`（JSON Pointer）替换其他选择字段读取 JSON 值。`type` 为 `string`、`integer`、`number`、`boolean`、`object`、`array`、`null` 之一（`null` 只用于 JSON）。FBO 探针选实际写入字段的代表记录，可用 `slot` 与 `schemaType` 进一步锁定布局。探针默认要求表存在；`optional: true` 只允许整表未登记，表已存在但探针不符仍报错。完整参数见 `data-package verify --help`。

资源发布链的 `current.json → releases/<id>/release.json` 与内容包目录不同，发布和启动导入见[资源更新](../resource-updates.md)。
