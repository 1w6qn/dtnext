# 已实现路由语义对齐审计（331 条，已全部审计）

## 目的

把仓库里**已经实现**的全部路由（331 条，见 [roster.md](roster.md)；已全部审计：333 行判定，含跨模块重复判定）逐族核对语义，找出
「与官服行为不一致 / 参考实现简化后照抄 / 数值或条件和游戏数据不符」的地方，产出可执行的修复清单。

## 逐域实机复核（2026-11-16）

| 路由域 | 完成状态 | 路由覆盖 | 记录 |
| --- | --- | --- | --- |
| `/building` | 进行中：校验、领取、分享与恢复已提交；气泡生成及技能升级日志兼容待补 | 63 / 63 HTTP 与原生网络；70 / 70 成功响应 DTO；29 项 HTTP＋8 项模型检查 | [基建集成、官服差分与恢复](building-2026-11-17.md) |
| `/gallery` | 服务端与隔离 HTTP／图片／WAL 验证完成；原生 UI 待验 | 6 / 6 | [版面、收藏奖励、图片与恢复](gallery-2026-11-17.md) |
| `/shop` | 已完成购买／实例／结果 WAL 闭环；外部能力与数据缺口明示，原连接重登身份同步阻塞 | 34 / 34 | [计价、兑换、原生模型与新旧 WAL](shop-2026-11-17.md) |
| `/quest` | 服务端补修与恢复核验完成；原生大厅链及专属隐藏任务仍有缺口 | 13 / 13 HTTP；响应 DTO 通过 | [编队、战斗、奖励、契约与恢复](quest-training-2026-11-17.md) |
| `/trainingGround` | 服务端补修、胜负／首通／恢复核验完成；原生战斗待验 | 2 / 2 HTTP；响应 DTO 通过 | [训练场解锁、加密战报与新旧 WAL](quest-training-2026-11-17.md) |
| `/rune` | 服务端归档选约／计分／持久化已恢复；原生内容与经济待补 | 2 / 2 | [PRTS 目录、归档恢复与 WAL 验收](rune-restore-2026-11-17.md) |
| `/crisis`、`/crisisV2` | 凭证、计分、领奖及 PRTS 归档商店已补修；V1 奖励键／新解锁、快照与原生验证仍缺 | 18 / 18 HTTP；商店读写及迁移／恢复复验 | [PRTS 商店落地](crisis-prts-2026-11-17.md)；[前轮规则与恢复](crisis-2026-11-17.md) |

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
| battle | [battle.md](battle.md) | 76 | 42/26/0/0/8 |
| economy | [economy.md](economy.md) | 66 | 37/28/0/0/1 |
| building | [building.md](building.md) | 67 | 54/11/0/0/2 |
| session | [session.md](session.md) | 58 | 32/23/1/0/2 |
| mission | [mission.md](mission.md) | 8 | 8/0/0/0/0 |
| storyreview | [storyreview.md](storyreview.md) | 5 | 2/3/0/0/0 |
| charBuild | [charbuild.md](charbuild.md) | 24 | 19/5/0/0/0 |
| misc | [misc.md](misc.md) | 4 | 2/2/0/0/0 |
| rlv2 | [rlv2.md](rlv2.md) | 19 | 3/16/0/0/0 |
| retro | [gapaudit.md](gapaudit.md) | 3 | 1/2/0/0/0 |
| char | [gapaudit.md](gapaudit.md) | 1 | 1/0/0/0/0 |
| **合计** | — | **331** | **201/116/1/0/13** |

按路径去重覆盖 implemented 329 条：`/rlv2` 19 条（开局链 4 条 + `finishEvent` + `confirmPredict` + `moveAndBattleStart` + `battleFinish` + `chooseBattleReward` + `finishBattleReward` + `moveTo` + `selectChoice` + `activeRecruitTicket`/`recruitChar`/`closeRecruitTicket` + `diceChoice` + `gameSettle` + `buyGoods` + `leaveShop`）与 `/char/changeMarkStar` + `/retro/` 3 条由第一百七十四/一百七十五/一百七十六/一百七十七/一百七十八切片补审，无未覆盖路由。

跨族根因、修复优先级与未覆盖率见 [summary.md](summary.md)。

## 纪律

- 审计阶段**只读**：不改 \`crates/\`、\`contracts/\`、\`README.md\`、\`docs/design.md\` 等任何文件；只写本族自己的 \`docs/audit/<族>.md\`。
- 需要跑内容包探针时，用 \`crates/dtnext-data/examples/tmp_<族>_probe.rs\` 形式，跑完**删除**（临时文件不入库）。
- 构建/运行命令：\`. D:/develop/DoctorateNext/scripts/env.ps1\` 之后 \`cargo ...\`；长命令放后台作业。
- 结论必须带证据：数据字段路径+实际值，或 wiki URL，或 \`文件:行号\`。没有证据的判断标「待证」。
