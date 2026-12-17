# 业务依据与审计导航

本目录保存不同日期、范围和证据层级的报告。报告中的“完成”只对其记录的范围成立；当前路由以[分领域端点清单](../../contracts/endpoints/)和源码为准。日常修改不要求重跑整域审计。

## 怎样使用

玩家反馈先按[完整任务复现与归类](player-feedback.md)，不要把同一次开玩拆成几张按页面定义的工单。

先找到目标域的报告，复用已有依据，读取本轮涉及的问题即可。用户要求审计或客户端联调时，再按[按需流程](workflow.md)选择最短操作路径。无人值守的玩家操作、缺陷定位与复验见[真实客户端全自动验收与 AI 修复方案](workflow.md#真实客户端全自动验收与-ai-修复方案)（设计阶段）。

[PC 2.7.91 路由索引](client-route-index.csv)是历史取证表：原生方法和 RVA 只对应当时的客户端，Rust 行号也不是现行源码定位。查现行实现时，用路由路径在 [端点清单](../../contracts/endpoints/) 找到处理器名，再在 [服务端分发目录](../../crates/dtnext-net/src/server/) 搜索该处理器。

当前机器可读索引用 `scripts/contract.ps1 -RouteIndex` 从通过校验的端点契约即时生成，输出按方法和路径定位处理器、请求与响应类型，不含验收状态，不提交第二份生成索引。新增原生证据只记在领域报告：版本与资源身份、实际入口、方法与路径、观察到的回包或界面，以及结论边界；不要把历史 RVA 或服务端 `implemented` 迁入新版验收栏。

跨域客户端实测按日期阅读：

- [2026-11-28 至 29：PC 客户端路由](pc-client-routes-2026-11-28.md)，记录逐域的原生操作、路由与客户端错误。
- [2026-11-16：六个模块的常用流程抽查](client-correctness-2026-11-16.md)，记录当日客户端、隔离存档和未确认的问题，不代表全业务验收。

协议形状优先看客户端声明与抓包，数值优先看内容包；[PRTS Wiki](https://prts.wiki/) 是游戏机制的重要信源，实现与审计时主动查阅对应页面。第三方服务端只作线索，不能替代 PRTS 的机制说明。引用注明页面与适用版本，冲突处保留分歧；结论区分读码、Wiki、抓包、实际操作与推断，缺证据处直接注明。

## 按域找报告

以下保留现有专题入口，不维护一份容易漂移的全局“全部通过”计数。

| 域 | 专题报告 |
| --- | --- |
| `/building` | [building-2026-11-17](building-2026-11-17.md) |
| 基建技能覆盖 | [building-skills-2026-11-22](building-skills-2026-11-22.md) |
| `/gallery` | [gallery-2026-11-17](gallery-2026-11-17.md) |
| `/user` | [user-2026-11-16](user-2026-11-16.md) |
| `/gacha` | [gacha-2026-11-17](gacha-2026-11-17.md) |
| `/shop` | [shop-2026-11-17](shop-2026-11-17.md) |
| `/mission` | [mission-medal-2026-11-17](mission-medal-2026-11-17.md) |
| `/medal` | [mission-medal-2026-11-17](mission-medal-2026-11-17.md) |
| `/background` | [background-2026-11-16](background-2026-11-16.md) |
| `/charRotation` | [charRotation-2026-11-16](charRotation-2026-11-16.md) |
| `/homeTheme` | [homeTheme-2026-11-16](homeTheme-2026-11-16.md) |
| `/general` | [general-2026-11-16](general-2026-11-16.md) |
| `/businessCard` | [businessCard-2026-11-16](businessCard-2026-11-16.md) |
| `/npcAudio` | [npcAudio-2026-11-16](npcAudio-2026-11-16.md) |
| `/mail` | [mail-2026-11-16](mail-2026-11-16.md) |
| `/mailCollection` | [mailCollection-2026-11-16](mailCollection-2026-11-16.md) |
| `/charBuild` | [charBuild-2026-11-16](charBuild-2026-11-16.md) |
| `/char` | [char-2026-11-16](char-2026-11-16.md) |
| `/campaignV2` | [campaignV2-2026-11-16](campaignV2-2026-11-16.md) |
| `/quest` | [quest-training-2026-11-17](quest-training-2026-11-17.md) |
| `/trainingGround` | [quest-training-2026-11-17](quest-training-2026-11-17.md) |
| `/setting` | [setting-survey-story-2026-11-16](setting-survey-story-2026-11-16.md) |
| `/survey` | [setting-survey-story-2026-11-16](setting-survey-story-2026-11-16.md) |
| `/storyreview` | [setting-survey-story-2026-11-16](setting-survey-story-2026-11-16.md) |
| `/story` | [setting-survey-story-2026-11-16](setting-survey-story-2026-11-16.md) |
| `/reslock` | [reslock-retro-2026-11-16](reslock-retro-2026-11-16.md) |
| `/retro` | [retro-gap-2026-11-17](retro-gap-2026-11-17.md) |
| `/social` | [social-gaps-2026-11-17](social-gaps-2026-11-17.md); [social-2026-11-16](social-2026-11-16.md) |
| `/depot` | [depot-2026-11-16](depot-2026-11-16.md) |
| `/rune` | [rune-restore-2026-11-17](rune-restore-2026-11-17.md) |
| `/crisis`、`/crisisV2` | [crisis-prts-2026-11-17](crisis-prts-2026-11-17.md); [crisis-2026-11-17](crisis-2026-11-17.md) |
| `/rlv2` | [规则概览](rlv2.md)；[端点与专题映射](../research/rlv2-endpoint-map.md) |
| `/autoChessPerm`、`/activity/autochessSeason` | [卫戍协议版本证据与实施](../research/stronghold-spec.md) |

按路径查当前实现状态可打开[端点清单](../../contracts/endpoints/)。契约中的 `implemented` 不代表该路由已经过审计。

## 记录结论

`BUG` 表示明确错误，`DEV` 表示行为偏差，`MISSING` 表示所需语义缺失，`WEAK` 表示已知简化，`OK` 表示在已查范围与依据一致。

新结论写入对应领域专题，引用原始证据的具体切片。只有任务要求报告时才新增或更新专题，写清问题、依据、改动和仍未确定的边界即可，不为凑覆盖重复列请求。用户只要求审查时保持只读；要求修复时完成对应代码修改。
