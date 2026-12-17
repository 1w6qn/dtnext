# 路标档案馆调研

核对日期为 2026-11-29。以站点页面、可匿名读取的档案 JSON，以及发起者发布的实测为依据。

## 定位与功能

路标档案馆（路标 Wiki）是玩家发起的《明日方舟》机制统计与查阅项目。发起者里雪りあ于 2025-12-21 公开介绍该项目。站内「关于」列出里雪りあ、Shadowfax-YJ、fireflysentinel、无意相识、duanw 五位开发者，并提供联络方式、统计闲聊群、用户群和更新日志。本次所见最新站点更新为 2026-11-12 的卫戍协议出怪预览。 [项目介绍](https://www.bilibili.com/video/BV1Etq1BHE86/) · [关于与更新日志](https://www.lubiao.wiki/about#site-changelog)

| 入口 | 可查内容 |
| --- | --- |
| 档案 | 覆盖黑流树海、界园、萨卡兹、银凇、深蓝和猩红孤钻六个集成战略主题。物品详情可查效果、解锁条件、获取节点及其频次，部分条目还展示效果参数。 [主题入口](https://www.lubiao.wiki/) · [物品示例](https://www.lubiao.wiki/items/blackstream/%E8%97%8F%E5%93%81%3A%3Aprts-202) |
| 节点与机制速查 | 可查战斗收益及事件选项。黑流树海另有地图构造与频次、节点距起点的步数分布、实托邦、小八界、浪花、希望的沃土和节点标记等专题。 [节点](https://www.lubiao.wiki/nodes/rogue_6) · [机制](https://www.lubiao.wiki/mechanisms/rogue_6) |
| 藏品池 | 按主题、节点与来源查池成员及频次。黑流树海可切换本体和内容拓展一，另可按观测频次换算相对权重。 [藏品池](https://www.lubiao.wiki/pools/rogue_6) · [频率显示逻辑](https://www.lubiao.wiki/_nuxt/Bu2Zp0Bq.js) |
| 工具 | 黑流树海地图规划支持截图识别、地图编辑和节点预测。还提供界园树洞模拟、通宝计算器、先锋回费曲线及卫戍协议出怪预览。后者覆盖「规程 · 序列 I」及「盟约」上下半，按难度、回合、类型、模板查敌人及数量。 [工具目录](https://www.lubiao.wiki/tools) · [黑流路线规划](https://www.lubiao.wiki/tools/blackstream-route) · [卫戍出怪预览](https://www.lubiao.wiki/tools/garrison-spawn-preview) |

## 可采数据与取数入口

| 数据 | 可整理的字段 | 取得方式与边界 |
| --- | --- | --- |
| 主题目录与物品档案 | 主题 ID；物品名称、类型、分类、稀有度、效果、变体及效果值；部分条目的解锁条件、语义效果、主题配置与 Buff 参数 | 六个主题都可[从站点目录浏览](https://www.lubiao.wiki/)；仅[黑流](https://www.lubiao.wiki/data/archives/blackstream.json)和[萨卡兹](https://www.lubiao.wiki/data/archives/sarkaz.json)两份静态 JSON 已核实。效果参数不代表服务端已完整执行。 |
| 藏品池与物品来源 | 池 ID、名称、成员、稀有度、来源和适用节点；有数据时可查局数、发放次数、命中数及频次 | 优先取公开档案 JSON 中的 `pools`；[在线藏品池](https://www.lubiao.wiki/pools/rogue_6)可按版本、节点、来源查阅。区分池列出、实际观测和缺失数据。 |
| 战斗关卡与结算 | 版本、关卡 ID、普通／紧急等类别、关卡图、收益种类与数量 | [黑流节点目录](https://www.lubiao.wiki/nodes/rogue_6) → [战斗收益目录](https://www.lubiao.wiki/nodes/battles/rogue_6) → [关卡明细](https://www.lubiao.wiki/nodes/battle/rogue_6/ro6_n_3_3)。同名普通和紧急关用各自的 ID；不以名称合并。 |
| 非战斗节点与事件 | 节点类型、事件与选项、分支及可见收益；部分专题有出现频次 | 从[节点目录](https://www.lubiao.wiki/nodes/rogue_6)进入各类节点或从[机制速查](https://www.lubiao.wiki/mechanisms/rogue_6)交叉核对。只记录实际展示的字段，不把未列分支当作不存在。 |
| 地图构造与楼层机制 | 地图构型及观测频次、节点距起点步数、关卡资源、节点标记；实托邦、小八界、浪花、希望的沃土等机制 | [黑流地图构造](https://www.lubiao.wiki/mechanisms/map-constructions/rogue_6) · [机制与关卡资源表](https://www.lubiao.wiki/mechanisms/rogue_6) · [路线规划](https://www.lubiao.wiki/tools/blackstream-route)。工具内预测是推算结果，不是新的独立样本；用户截图及投稿原始记录未核实为公开数据。 |
| 卫戍协议出怪 | 剧本、上下半场、难度、回合、波次/模板、怪组种类、路线、数量、HP/ATK、Boss 与隐秘核心；部分组合有加成与装备明细 | [出怪预览](https://www.lubiao.wiki/tools/garrison-spawn-preview)。站点列「规程 · 序列 I」及「盟约」上下半；展示数值依选择条件计算，引用须同时记下模式、难度、回合和模板，不能跨版本照搬。 |
| 其他模拟器 | 界园树洞模拟、通宝计算、先锋回费曲线 | [工具目录](https://www.lubiao.wiki/tools)，只核对页面能力；未核实有独立下载包。 |
| 统计范围、方法及变更 | 数据集汇总、采集方法、版本边界、变更日志及授权信息 | [统计入口](https://www.lubiao.wiki/statistics) · [数据投稿](https://www.lubiao.wiki/submit) · [更新日志](https://www.lubiao.wiki/about#site-changelog) · [使用授权](https://www.lubiao.wiki/request)。已发布汇总不是全量逐局数据。 |

页面入口是供浏览的网页。抽查的页面 URL 通过 HTTP 返回前端应用壳，未确认稳定的结构化接口；`/sitemap.xml` 虽返回 HTTP 200，但本次返回的是 HTML，不是可枚举的 XML 站点地图。除明确核实的档案 JSON 外，上表均按页面查阅口径记录。

### 两份公开 JSON 的字段对照

| 分区 | 可用字段及处理建议 |
| --- | --- |
| `archive` | `slug`、`topic`、`topicId`。先按主题及版本区分来源，不靠中文名称跨主题关联。 |
| `classifier` | `items[]` 中有 `id`、`itemId`、`dataType`、`name`、`baseName`、`rawEffect`、`category` 等，按条目可有 `variant`、`rarity`、`effectNumber`、`displayValue`、`topicItem`、`topicBuffs` 或 `semanticEffect`。保留原始效果文本与站方解析的区别；站内 `id` 不是服务端物品 ID，`itemId` 也应和对应版本内容包比对。黑流带 `versionedCollectibles.dlc1`。 |
| `prts` | `source`、`syncedAt`、`topics`。这些是同步进档案的二次数据；核实解锁条件等细节时可回查原始 PRTS 来源与游戏内容表。 |
| `pools` | `pools[]` 含池 ID、名称、`collectibles`、排序与类别；部分附 `officialCode`、`usageChannels`、`sourceReferences`、`observedDistribution`。黑流有 `defaultVersionId` 和 `dataVersions.dlc1`，萨卡兹本次响应没有版本分层。没有观测字段的池仍可列为待核候选。 |

本次两个端点均匿名返回 HTTP 200、`application/json`、`schemaVersion: 2`。黑流有 **451 条分类记录／70 个本体池定义**，萨卡兹有 **644 条分类记录／8 个池定义**。分类记录含变体、参数行等，不是去重后的藏品数；池定义数也不是有统计样本的池数。

如需制作可复核的证据表，建议按 `主题 / 版本 / 游戏 ID / 场景或来源 / 取值 / 证据类型 / 样本口径 / 更新时间 / 来源链接` 整理。将游戏配置、站方整理、玩家观测、工具推算分别标记；缺值留空，不填零。优先使用对此主题、版本和场景有直接覆盖的记录。

## 公开数据与统计口径

- 站方列出统计群定向采集和程序自动化收集两种主要来源。黑流树海地图投稿另经玩家核对，提交范围跟随当前楼层和视角，站方说明投稿只收地图 JSON。站点部署公布截至 2026-10-21 的全站汇总为 5,919 局、1,100,208 条已发布观测、58 个数据集。查单项时以该表自己的样本数及更新时间为准。本次访问时「数据陈列」和「统计委托」两页均显示准备中。 [统计方式](https://www.lubiao.wiki/submit) · [统计入口](https://www.lubiao.wiki/statistics) · [站点部署汇总](https://www.lubiao.wiki/) · [数据陈列](https://www.lubiao.wiki/insights) · [统计委托](https://www.lubiao.wiki/commission)
- 已核对两个可匿名读取的 `/data/archives/*.json`，均为 `schemaVersion: 2`，包含 `archive`（主题标识）、`classifier`（物品分类与效果）、`prts`（同步的 PRTS 字段与时间）和 `pools`（成员、来源、观测）。两档的 PRTS 同步时间均为 2026-08-24 17:07 UTC。黑流档案提供 `pools.pools`（本体）和 `pools.dataVersions.dlc1`（内容拓展一，站方按北京时间 2026-10-16 16:00 分界），默认版本为 `dlc1`。这些文件随站点前端发布，本次未查到版本化公开 API 或兼容承诺。 [黑流 JSON](https://www.lubiao.wiki/data/archives/blackstream.json) · [萨卡兹 JSON](https://www.lubiao.wiki/data/archives/sarkaz.json) · [版本入口](https://www.lubiao.wiki/pools/rogue_6)
- `observedDistribution` 区分样本数、抽取或发放次数、各成员的命中数与频率。成员可因额外证据补录，频次可以仍为空。界面的相对权重是按最小非零频次归一到 100 的换算值。内容拓展一对符合条件的池默认启用「DLC0 修正」，排除新增物品后，按整局检验并用共同账号复核，在两版各至少 20 局且校正后 `q ≥ 0.05` 时，合并旧物品样本来估计其相对频率，新增物品保留 DLC1 的观测占比。引用时需记下版本、来源、分母及开关状态。 [藏品池](https://www.lubiao.wiki/pools/rogue_6) · [频率显示逻辑](https://www.lubiao.wiki/_nuxt/Bu2Zp0Bq.js) · [2026-10-25 更新说明](https://www.lubiao.wiki/about#site-changelog)

以古地树实调用的 `pool_small_gift` 为例，黑流本体列 31 种成员且全部有观测，计 127 局、381 次发放。内容拓展一列 24 种，其中 20 种有观测，计 9 局、27 次发放。两版本统计均更新于 2026-10-25 18:17:18（UTC+8），来源为自动战斗累计，标记为 `observedFrequencyOnly`。站方按确认来源与完整流程计数，合并重复截图、排除未决记录，并保留同局相关性。萨卡兹档案列有同名池条目，成员为空且无观测分布。 [黑流原档](https://www.lubiao.wiki/data/archives/blackstream.json) · [萨卡兹原档](https://www.lubiao.wiki/data/archives/sarkaz.json)

## 黑流加权池拟合

拟合结果采用可抽成员表和少量分组权重，而不是把每件物品的观测次数当作权重。藏品按来源与内容包的稀有度分组；零件再区分加工品、概念物和自然物。组内每件物品等权；同组成员越多，组的合计权重越高。抽取前先应用现有解锁、已持有和来源限制，多选无放回。若该来源没有可比的观测，按候选等权，而不是借用别的来源的概率。

同一来源的本体观测按游戏 ID 对齐，难度变体合并到同一基础藏品。先按组累计命中次数，再按组内成员数折算单件权重。把总有效样本近似取为报告中的局数、样本数及匹配命中数的较小值（有哪个用哪个），避免一局多次发放被当成多场独立证据。另加相当于 30 次等权抽取的平滑，对小样本向等权收缩。最大单件权重归一到 100，其余四舍五入且至少为 1。具体参数见 [分组权重 JSON](../../crates/dtnext-rules-rlv2/src/rlv2/blackstream/reward_pools_v1.json)。

| 来源 | 本体观测 | 单件权重拟合示例 |
| --- | ---: | --- |
| 古地树实 | 127 个样本、381 次发放 | 26 件普通、5 件稀有，普通／稀有单件权重 84／100，初始两组总概率约 81%／19% |
| 恢复加工品来源（`pool_scrap_3`） | 3,501 次发放 | 普通／稀有／超稀有加工品单件权重 100／23／2 |
| `pool_scrap_6` | 1,048 次发放 | 加工品为 100／42／8；稀有自然物为 74 |
| `pool_scrap_7` | 1,603 次发放 | 三件均为超稀有概念物，同组等权 |
| `pool_scrap_9` | 861 个样本、2,583 次发放 | 普通／稀有概念物单件权重 100／80 |

这些是对观测边际分布的近似，不是官服权重，也不反推掉落触发率或档内限额。古地树实的内容拓展一仅 9 个样本、27 次发放，不与本体混算。零件战斗池仅拟合可对齐的本体普通、紧急和指定首领战；不确定来源和拓展战斗未拟合。商店的公开汇总分层，不拿汇总频次拟合单个楼层。 [在线藏品池](https://www.lubiao.wiki/pools/rogue_6) · [黑流原档](https://www.lubiao.wiki/data/archives/blackstream.json)

新建黑流对局默认使用这套权重，建局 WAL 与本局状态记录抽取版本。旧对局和没有版本字段的建局 WAL 继续使用原池；后续结算重放按本局版本抽取，不读取进程默认值。活动其他主题不变。

<a id="sarkaz-small-gift"></a>

## 萨卡兹古地树实的候选池

PC 2.7.91 的内容表为古地树实配置了三次 `pool_small_gift`。2025-01-20 的四局萨卡兹国服记录共 619 份响应，只观察到藏品图鉴记录。路标的萨卡兹档案也未列出该池的成员与权重。黑流树海本体样本覆盖 127 局、381 次发放和 31 种成员。其中 25 种能按名称和道具描述与萨卡兹唯一对应，服务端采用这 25 种作为等权候选，效果读取 RL04 内容表。这项跨主题近似仍缺同版本的直接发奖样本。[PRTS 古地树实](https://prts.wiki/w/古地树实) · [萨卡兹档案](https://www.lubiao.wiki/data/archives/sarkaz.json) · [黑流树海档案](https://www.lubiao.wiki/data/archives/blackstream.json)

## 使用授权与 DoctorateNext

「申请授权」页允许个人分析、引用网站数据，公开发布时需注明路标档案馆。团队项目、程序或盈利项目使用数据应向 `contact@mail.lubiao.wiki` 发邮件申请，列明使用主体、范围、项目说明、传播形式及是否盈利。本次未查到通用的数据再分发许可或站点源码许可证。 [站方授权说明](https://www.lubiao.wiki/request) · [开发者与联络方式](https://www.lubiao.wiki/about)

- 路标档案馆适合补查内容包未给出的问题，例如池成员候选、地图构造、节点分布及事件分支。在仓库中，黑流地图构造支撑了余径几何，2026-10-25 的发布汇总是黑流 `pools.json` 的成员基线，其中 `pool_small_gift` 的 31 种成员和 381 次观测来源于站方本体统计。需要核对 ID、效果或客户端契约时，回到对应版本的内容包、客户端 DTO、PRTS 与实包。 [集成战略调研](rlv2-meta-flow.md) · [仓库池数据](../../crates/dtnext-rules-rlv2/src/rlv2/blackstream/relics/pools.json) · [黑流地图构造](https://www.lubiao.wiki/mechanisms/map-constructions/rogue_6) · [黑流藏品池](https://www.lubiao.wiki/pools/rogue_6)
- 观测频次适用于对应的主题和版本。卫戍协议月报的「盟约」下半隐秘核心样本仍无法确认仓库所缺的 `V3_1` 边界。[卫戍协议调研](stronghold-spec.md) · [卫戍实测](https://www.bilibili.com/video/BV1eLXXBqEgF/)
