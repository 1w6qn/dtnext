> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../../audit/README.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# 已实现路由语义对齐审计（333 条，已全部审计）

## 目的

把仓库里**已经实现**的全部路由（333 条，见 [roster.md](../../../audit/roster.md)；已全部审计：335 行判定，含跨模块重复判定）逐族核对语义，找出
「与官服行为不一致 / 参考实现简化后照抄 / 数值或条件和游戏数据不符」的地方，产出可执行的修复清单。

## 逐域实机复核（2026-11-16）

| 路由域 | 完成状态 | 路由覆盖 | 记录 |
| --- | --- | --- | --- |
| `/building` | 进行中：校验、领取、分享与恢复已提交；气泡生成及技能升级日志兼容待补 | 63 / 63 HTTP 与原生网络；70 / 70 成功响应 DTO；29 项 HTTP＋8 项模型检查 | [基建集成、官服差分与恢复](../../../audit/building-2026-11-17.md) |
| `/gallery` | 服务端与隔离 HTTP／图片／WAL 验证完成；原生 UI 待验 | 6 / 6 | [版面、收藏奖励、图片与恢复](../../../audit/gallery-2026-11-17.md) |
| `/user` | 服务端完成；原生资源更新阻塞，待业务实机复核 | 23 / 23（含 9 条外部能力明确拒绝） | [原子使用、资料校验、签到、SDK 边界与新旧 WAL](../../../audit/user-2026-11-16.md) |
| `/gacha` | 已完成机制补修、原生网络／模型及 WAL 验收 | 12 / 12 | [共享保底、真实券实例、公招与恢复验证](../../../audit/gacha-2026-11-17.md) |
| `/shop` | 已完成购买／实例／结果 WAL 闭环；外部能力与数据缺口明示，原连接重登身份同步阻塞 | 34 / 34 | [计价、兑换、原生模型与新旧 WAL](../../../audit/shop-2026-11-17.md) |
| `/mission` | 已完成既有路由、实例发奖、原生模型及新旧 WAL 复核 | 6 / 6 | [任务／勋章领奖与恢复闭环](../../../audit/mission-medal-2026-11-17.md) |
| `/medal` | 已完成领奖、布局、原生模型及新旧 WAL 复核 | 2 / 2 | [任务／勋章领奖与恢复闭环](../../../audit/mission-medal-2026-11-17.md) |
| `/background` | 已完成 | 1 / 1 | [检查、修复与实机验证](../../../audit/background-2026-11-16.md) |
| `/charRotation` | 已完成 | 4 / 4 | [检查、修复与实机验证](../../../audit/charRotation-2026-11-16.md) |
| `/homeTheme` | 已完成 | 1 / 1 | [检查、修复与实机验证](../../../audit/homeTheme-2026-11-16.md) |
| `/general` | 已完成 | 1 / 1 | [时间接口与原生客户端验证](../../../audit/general-2026-11-16.md) |
| `/businessCard` | 已完成 | 2 / 2 | [检查、修复与实机验证](../../../audit/businessCard-2026-11-16.md) |
| `/npcAudio` | 已完成 | 1 / 1 | [检查、修复与实机验证](../../../audit/npcAudio-2026-11-16.md) |
| `/mail` | 已完成 | 5 / 5 | [原子领奖、协议修复与实机验证](../../../audit/mail-2026-11-16.md) |
| `/mailCollection` | 已完成 | 1 / 1 | [玩家收藏归属与恢复验证](../../../audit/mailCollection-2026-11-16.md) |
| `/charBuild` | 已完成 | 24 / 24 | [培养、职业、模组与 WAL 恢复验证](../../../audit/charBuild-2026-11-16.md) |
| `/char` | 已完成 | 1 / 1 | [星标值域、原生请求与恢复验证](../../../audit/char-2026-11-16.md) |
| `/campaignV2` | 已完成 | 5 / 5 | [周上限、阶梯收益、凭证与新旧 WAL 验证](../../../audit/campaignV2-2026-11-16.md) |
| `/quest` | 服务端补修与恢复核验完成；原生大厅链及专属隐藏任务仍有缺口 | 13 / 13 HTTP；响应 DTO 通过 | [编队、战斗、奖励、契约与恢复](../../../audit/quest-training-2026-11-17.md) |
| `/trainingGround` | 服务端补修、胜负／首通／恢复核验完成；原生战斗待验 | 2 / 2 HTTP；响应 DTO 通过 | [训练场解锁、加密战报与新旧 WAL](../../../audit/quest-training-2026-11-17.md) |
| `/setting` | 已完成 | 1 / 1 | [原生省电开关与恢复验证](../../../audit/setting-survey-story-2026-11-16.md) |
| `/survey` | 已复核；外部服务未配置，入口明确拒绝 | 1 / 1 | [URL 契约、拒绝与未实现边界](../../../audit/setting-survey-story-2026-11-16.md) |
| `/storyreview` | 已完成 | 5 / 5 | [时间、阈值、领奖幂等与旧 WAL](../../../audit/setting-survey-story-2026-11-16.md) |
| `/story` | 已完成 | 1 / 1 | [教学完成奖、引导进度与原生验证](../../../audit/setting-survey-story-2026-11-16.md) |
| `/reslock` | 已完成 | 4 / 4 | [存取守恒、有效期、原生与新旧 WAL](../../../audit/reslock-retro-2026-11-16.md) |
| `/retro` | 播种／周补充已完成；历史补领奖励源仍缺 | 3 / 3 | [初始化、周补充、权限校验与恢复](../../../audit/retro-gap-2026-11-17.md) |
| `/social` | 主要缺口已补；新增分支原生复验及部分活动／模式待补 | 13 / 13 | [昨日信用、真实投递、关系资料与恢复](../../../audit/social-gaps-2026-11-17.md)；[前轮原生与契约](../../../audit/social-2026-11-16.md) |
| `/depot` | 实现与隔离验证完成；原生待验，随机池需显式配置 | 8 / 8 HTTP | [凭证分类、原子发货与新旧 WAL](../../../audit/depot-2026-11-16.md) |
| `/rune` | 服务端归档选约／计分／持久化已恢复；原生内容与经济待补 | 2 / 2 | [PRTS 目录、归档恢复与 WAL 验收](../../../audit/rune-restore-2026-11-17.md) |
| `/crisis`、`/crisisV2` | 凭证、计分、领奖及 PRTS 归档商店已补修；V1 奖励键／新解锁、快照与原生验证仍缺 | 18 / 18 HTTP；商店读写及迁移／恢复复验 | [PRTS 商店落地](../../../audit/crisis-prts-2026-11-17.md)；[前轮规则与恢复](../../../audit/crisis-2026-11-17.md) |

## 判据优先级（重要）

1. **内容包数据**（第一权威）：\`data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793/\` 里的表与数值。
   机制类行为先看数据字段（如 \`stage_table.Stages[].ApCost\`、\`building_data\`、\`gacha_table\`、\`mission_table\`）。
2. **PRTS Wiki**（https://prts.wiki）：玩家可验证的机制说明（阈值、重置时间、概率、上限、材料/价格表）。
3. **参考实现**（\`D:/develop/ref/\`、\`D:/develop/DoctorateTs/\`）：**只作线索**。参考实现明确是简化版，
   很多地方（掉落、解锁链、事件、概率、周期切换）被砍掉或写死，不能当作权威；与 1/2 冲突时以 1/2 为准，
   并在结论里写清「参考实现如何简化」。

## 判定档

| 档 | 含义 | 处理 |
| --- | --- | --- |
| OK | 与数据/机制一致 | 无需行动 |
| WEAK | 简化但影响小（如省略统计、缺非关键字段） | 记录，低优先级 |
| DEV | 行为偏差（数值/条件/响应字段不对） | 需修，给修法 |
| BUG | 明确错误（会破坏存档/经济/进度/崩溃） | 高优先级 |
| MISSING | 该路由应有但完全缺一块语义 | 需评估是否本轮修 |

## 每族输出格式

\`\`\`markdown
# <族名> 审计

## 摘要
- 结论：OK n / WEAK n / DEV n / BUG n / MISSING n
- TOP 5 需要修的问题（一行一条，含 path）

## 逐路由表

| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /building/getAsset | ... | crates/...:123 | DEV | ... |

## 细节（只写 DEV/BUG/MISSING 的复现与修法）
\`\`\`

## 审计结果

| 面 | 文件 | 覆盖 | OK/WEAK/DEV/BUG/MISSING |
| --- | --- | --- | --- |
| battle | [battle.md](../../../audit/battle.md) | 76 | 42/26/0/0/8 |
| economy | [economy.md](../../../audit/economy.md) | 66 | 37/28/0/0/1 |
| building | [building.md](../../../audit/building.md) | 67 | 54/11/0/0/2 |
| session | [session.md](../../../audit/session.md) | 58 | 32/23/1/0/2 |
| mission | [mission.md](../../../audit/mission.md) | 8 | 8/0/0/0/0 |
| storyreview | [storyreview.md](../../../audit/storyreview.md) | 5 | 2/3/0/0/0 |
| charBuild | [charbuild.md](../../../audit/charbuild.md) | 24 | 19/5/0/0/0 |
| misc | [misc.md](../../../audit/misc.md) | 4 | 2/2/0/0/0 |
| rlv2 | [rlv2.md](../../../audit/rlv2.md) | 23 | 3/20/0/0/0 |
| rlv2 shop | [rlv2-shop-action-2026-11-16.md](../../../audit/rlv2-shop-action-2026-11-16.md) | 4 | 0/4/0/0/0 |
| rlv2 bank/trader | [rlv2-bank-trader-2026-11-16.md](../../../audit/rlv2-bank-trader-2026-11-16.md) | 3 | 0/3/0/0/0 |
| rlv2 shop battle | [rlv2-shop-battle-start-2026-11-16.md](../../../audit/rlv2-shop-battle-start-2026-11-16.md) | 1 | 0/1/0/0/0 |
| rlv2 ending change | [rlv2-read-ending-change-2026-11-16.md](../../../audit/rlv2-read-ending-change-2026-11-16.md) | 1 | 0/1/0/0/0 |
| rlv2 pinned topic | [rlv2-set-pinned-2026-11-16.md](../../../audit/rlv2-set-pinned-2026-11-16.md) | 1 | 0/1/0/0/0 |
| rlv2 explore tool | [rlv2-choose-initial-explore-tool-2026-11-16.md](../../../audit/rlv2-choose-initial-explore-tool-2026-11-16.md) | 1 | 0/1/0/0/0 |
| rlv2 zone reward | [rlv2-confirm-zone-reward-2026-11-16.md](../../../audit/rlv2-confirm-zone-reward-2026-11-16.md) | 1 | 0/1/0/0/0 |
| rlv2 reroll node | [rlv2-reroll-node-2026-11-16.md](../../../audit/rlv2-reroll-node-2026-11-16.md) | 1 | 0/1/0/0/0 |
| retro | [gapaudit.md](../../../audit/gapaudit.md) | 3 | 1/2/0/0/0 |
| char | [gapaudit.md](../../../audit/gapaudit.md) | 1 | 1/0/0/0/0 |
| **合计** | — | **335** | **201/120/1/0/13** |

按路径去重覆盖 implemented 333 条：`/rlv2` 17 条（开局链 4 条 + `finishEvent` + `confirmPredict` + `moveAndBattleStart` + `battleFinish` + `chooseBattleReward` + `finishBattleReward` + `moveTo` + `selectChoice` + `activeRecruitTicket`/`recruitChar`/`closeRecruitTicket` + `diceChoice` + `gameSettle`）+ 2026-11-16 新增的 `shopBattleStart`/`readEndingChange`/`setPinned`/`chooseInitialExploreTool`/`confirmZoneReward`/`rerollNode` 与 `/char/changeMarkStar` + `/retro/` 3 条由第一百七十四/一百七十五/一百七十六/一百七十七/一百七十八切片补审，无未覆盖路由。

跨族根因、修复优先级与未覆盖率见 [summary.md](../../../audit/summary.md)。

## 纪律

- 审计阶段**只读**：不改 \`crates/\`、\`contracts/\`、\`README.md\`、\`docs/design.md\` 等任何文件；只写本族自己的 \`docs/audit/<族>.md\`。
- 需要跑内容包探针时，用 \`crates/dtnext-data/examples/tmp_<族>_probe.rs\` 形式，跑完**删除**（临时文件不入库）。
- 构建/运行命令：\`. D:/develop/DoctorateNext/scripts/env.ps1\` 之后 \`cargo ...\`；长命令放后台作业。
- 结论必须带证据：数据字段路径+实际值，或 wiki URL，或 \`文件:行号\`。没有证据的判断标「待证」。
