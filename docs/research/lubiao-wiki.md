# 路标档案馆调研

核对日期为 2026-11-27。以站点页面、公开前端和档案 JSON，以及发起者发布的实测为依据。

## 定位与功能

路标档案馆（路标 Wiki）是玩家发起的《明日方舟》机制统计与查阅项目。发起者里雪りあ于 2025-12-21 公开介绍该项目。站内「关于」列出里雪りあ、Shadowfax-YJ、fireflysentinel、无意相识、duanw 五位开发者，并提供联络方式、统计闲聊群、用户群和更新日志。本次所见最新站点更新为 2026-11-12 的卫戍协议出怪预览。 [项目介绍](https://www.bilibili.com/video/BV1Etq1BHE86/) · [关于与更新日志](https://www.lubiao.wiki/about#site-changelog)

| 入口 | 可查内容 |
| --- | --- |
| 档案 | 覆盖黑流树海、界园、萨卡兹、银凇、深蓝和猩红孤钻六个集成战略主题。物品详情可查效果、解锁条件、获取节点及其频次，部分条目还展示效果参数。 [主题入口](https://www.lubiao.wiki/) · [物品示例](https://www.lubiao.wiki/items/blackstream/%E8%97%8F%E5%93%81%3A%3Aprts-202) |
| 节点与机制速查 | 可查战斗收益及事件选项。黑流树海另有地图构造与频次、节点距起点的步数分布、实托邦、小八界、浪花、希望的沃土和节点标记等专题。 [节点](https://www.lubiao.wiki/nodes/rogue_6) · [机制](https://www.lubiao.wiki/mechanisms/rogue_6) |
| 藏品池 | 按主题、节点与来源查池成员及频次。黑流树海可切换本体和内容拓展一，另可按观测频次换算相对权重。 [藏品池](https://www.lubiao.wiki/pools/rogue_6) · [频率显示逻辑](https://www.lubiao.wiki/_nuxt/Bu2Zp0Bq.js) |
| 工具 | 黑流树海地图规划支持截图识别、地图编辑和节点预测。还提供界园树洞模拟、通宝计算器、先锋回费曲线及卫戍协议出怪预览。后者覆盖「规程 · 序列 I」及「盟约」上下半，按难度、回合、类型、模板查敌人及数量。 [工具目录](https://www.lubiao.wiki/tools) · [黑流路线规划](https://www.lubiao.wiki/tools/blackstream-route) · [卫戍出怪预览](https://www.lubiao.wiki/tools/garrison-spawn-preview) |

## 公开数据与统计口径

- 站方列出统计群定向采集和程序自动化收集两种主要来源。黑流树海地图投稿另经玩家核对，提交范围跟随当前楼层和视角，站方说明投稿只收地图 JSON。站点部署公布截至 2026-10-21 的全站汇总为 5,919 局、1,100,208 条已发布观测、58 个数据集。查单项时以该表自己的样本数及更新时间为准。本次访问时「数据陈列」和「统计委托」两页均显示准备中。 [统计方式](https://www.lubiao.wiki/submit) · [统计入口](https://www.lubiao.wiki/statistics) · [站点部署汇总](https://www.lubiao.wiki/) · [数据陈列](https://www.lubiao.wiki/insights) · [统计委托](https://www.lubiao.wiki/commission)
- 已核对两个可匿名读取的 `/data/archives/*.json`，均为 `schemaVersion: 2`，包含 `archive`（主题标识）、`classifier`（物品分类与效果）、`prts`（同步的 PRTS 字段与时间）和 `pools`（成员、来源、观测）。两档的 PRTS 同步时间均为 2026-08-24 17:07 UTC。黑流档案提供 `pools.pools`（本体）和 `pools.dataVersions.dlc1`（内容拓展一，站方按北京时间 2026-10-16 16:00 分界），默认版本为 `dlc1`。这些文件随站点前端发布，本次未查到版本化公开 API 或兼容承诺。 [黑流 JSON](https://www.lubiao.wiki/data/archives/blackstream.json) · [萨卡兹 JSON](https://www.lubiao.wiki/data/archives/sarkaz.json) · [版本入口](https://www.lubiao.wiki/pools/rogue_6)
- `observedDistribution` 区分样本数、抽取或发放次数、各成员的命中数与频率。成员可因额外证据补录，频次可以仍为空。界面的相对权重是按最小非零频次归一到 100 的换算值。内容拓展一对符合条件的池默认启用「DLC0 修正」，排除新增物品后，按整局检验并用共同账号复核，在两版各至少 20 局且校正后 `q ≥ 0.05` 时，合并旧物品样本来估计其相对频率，新增物品保留 DLC1 的观测占比。引用时需记下版本、来源、分母及开关状态。 [藏品池](https://www.lubiao.wiki/pools/rogue_6) · [频率显示逻辑](https://www.lubiao.wiki/_nuxt/Bu2Zp0Bq.js) · [2026-10-25 更新说明](https://www.lubiao.wiki/about#site-changelog)

以古地树实调用的 `pool_small_gift` 为例，黑流本体列 31 种成员且全部有观测，计 127 局、381 次发放。内容拓展一列 24 种，其中 20 种有观测，计 9 局、27 次发放。两版本统计均更新于 2026-10-25 18:17:18（UTC+8），来源为自动战斗累计，标记为 `observedFrequencyOnly`。站方按确认来源与完整流程计数，合并重复截图、排除未决记录，并保留同局相关性。萨卡兹档案列有同名池条目，成员为空且无观测分布。 [黑流原档](https://www.lubiao.wiki/data/archives/blackstream.json) · [萨卡兹原档](https://www.lubiao.wiki/data/archives/sarkaz.json)

## 使用授权与 DoctorateNext

「申请授权」页允许个人分析、引用网站数据，公开发布时需注明路标档案馆。团队项目、程序或盈利项目使用数据应向 `contact@mail.lubiao.wiki` 发邮件申请，列明使用主体、范围、项目说明、传播形式及是否盈利。本次未查到通用的数据再分发许可或站点源码许可证。 [站方授权说明](https://www.lubiao.wiki/request) · [开发者与联络方式](https://www.lubiao.wiki/about)

- 路标档案馆适合补查内容包未给出的问题，例如池成员候选、地图构造、节点分布及事件分支。在仓库中，黑流地图构造支撑了余径几何，2026-10-25 的发布汇总是黑流 `pools.json` 的基线，其中 `pool_small_gift` 的 31 种成员和 381 次观测与站方本体统计逐项一致。需要核对 ID、效果或客户端契约时，回到对应版本的内容包、客户端 DTO、PRTS 与实包。 [集成战略调研](rlv2-meta-flow.md) · [仓库池数据](../../crates/dtnext-rules/src/rlv2/blackstream_relics/pools.json) · [黑流地图构造](https://www.lubiao.wiki/mechanisms/map-constructions/rogue_6) · [黑流藏品池](https://www.lubiao.wiki/pools/rogue_6)
- 萨卡兹古地树实当前按名称和描述唯一对照，采用黑流本体 31 种观测成员中的 25 种作为等权候选，效果仍取 RL04 内容表。它是已记录的跨主题近似。缺失成员、未经观测的事件和小样本版本仍需同主题、同版本实测确认，显示频次只能用来估计该口径下的观测分布。卫戍协议也有同类范围限制，路标月报的「盟约」下半隐秘核心样本无法确认仓库所缺的 `V3_1` 边界。 [古地树实设计依据](../design.md) · [卫戍协议调研](stronghold-spec.md) · [卫戍实测](https://www.bilibili.com/video/BV1eLXXBqEgF/)
