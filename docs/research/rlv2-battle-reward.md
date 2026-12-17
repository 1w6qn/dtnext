# rlv2 战斗奖励组生成算法取证

> 任务：task-126（切片 179，只读调研）。唯一写入文件：本文件；取证脚本用完即删，未保留。
> 取证日期：2026-11-13。范围：DoctorateTs 参考实现、D:/develop/DoctorateTs/reference/tmp 官方真实客户端抓包、内容包 roguelike_topic_table、本仓现有 Rust。
> 证据分级：**读码**=参考实现/本仓源码；**抓包**=官方客户端请求响应原始文件；**内容包**=data/excel/roguelike_topic_table.json；**推断**=由前三者外推、未逐值验证。
> 前置阅读：docs/research/rlv2-combat-loop.md 的 §2.2-§2.4、§4.2、§5；本文只补「奖励组从哪来、怎么生成、哪些能验证、实现要持久化什么」，不重复四路由 wire 规格。

> **实施状态（第一百七十八切片，2026-11-13）**：§7 的「消费 + 发奖」已实现——`/rlv2/chooseBattleReward`（组/子项、`done` 幂等、`Items.Type` 分发表、`LOCKED_TREASURE` 钥匙路径、招募券 `t_N`+RECRUIT pending）与 `/rlv2/finishBattleReward`（清 pending → WAIT_MOVE），op=222/223，探针 `tmp/s181/probe.mjs` 36/0。**本文档的核心未决项仍未解**：奖励组生成（组数/金币公式/藏品与券概率/`show` 语义/`exDrop` 映射）只有参考实现单源，`battleFinish` 仍写空 `rewards`；本文 §1-§6 的样本统计即回填生成器时的唯一 oracle。

## §0 结论速览

1. 四路由中与奖励组生成直接相关的是 battleFinish（产出 BATTLE_REWARD 的 rewards）与 chooseBattleReward（消费某一组的一个 sub）；finishBattleReward 只清 pending，不生成奖励。奖励算法没有任何官方内容包表，参考实现是当前唯一成文算法（**读码 + 推断**）。
2. 官方抓包共 56 个 battleFinish 响应：51 个含 BATTLE_REWARD、5 个 GAME_SETTLE。51 个奖励响应覆盖主题仅 rogue_1（1）、rogue_2（22）、rogue_3（28）；**没有 rogue_4/5/6 的任何奖励样本**，这三个主题的专属组只能按参考实现标注 WEAK。
3. 51 个奖励响应共 183 组、224 项。组数 2/3/4/5/6 = 8/18/13/11/1；组大小 1/2/3 项 = 147/31/5；sub 0/1/2 = 183/36/5；item count 1/2/3/4/5/6/8 = 162/30/15/8/4/4/1；done 全为 0；exDrop 13 组全部值 1 且全部落在金币组（index 1）。
4. 官方样本的组结构稳定为 {index,items:[{sub,id,count}],done:0}，index 从 0 连续递增；多选一用「同一组多个 sub」表达，不是参考实现的「多个独立组」。多选项组共 36 个：招募券 2 项、treasure 3 项、boss/额外藏品 2-3 项、图腾 2-3 项。
5. index0 恒为主题金币组。参考公式给出 5-14（击杀加成后上限 30），但 51 个官方样本实测只有 1-8（1:1、2:22、3:15、4:5、5:4、6:3、8:1），与击杀数相关系数仅 0.383。**官方金币公式未还原**，实现只能按经验分布/参考公式二选一并标 WEAK。
6. 宝箱额外金币组（exDrop）可以由「被破坏的宝箱类型」精确解释：normbox/rarebox/smbox/smrbox 分别 2/4/2/4，rogue_1 金箱 1；多箱相加。判定依据不是 BATTLE 事件的 boxInfo/chestCnt，而是解密战报 stats.extraBattleInfo 里的 SIMPLE trap 事件（读码+抓包）。
7. 参考实现非 rogue_6 会「无条件掉 1 件碎片并生成碎片组」；51 个官方样本中 FRAGMENT 组为 0，说明参考的碎片逻辑与官服不一致（抓包）。
8. 参考实现把 battle_extra_reward 的 hp/dice/key/vision/treasure/capsule 直接走 rlv2:get:items，不放进奖励组；官方 23 个响应把这些道具放进奖励组（index 1 或其后）。**官方装配顺序/分组与参考不同**，是本调研最大的结构性差异（抓包）。
9. show 值官方 1-14 都有（1:12、2:9、3:5、4:2、5:7、6:6、7:4、10-14 各 1-2），同一场固定，与组数无对应；内容包无 show 字段，参考硬编码 "2"。语义未验证，可原样回填或固定值，建议固定 "2" 并标 WEAK。
10. 内容包可验证的只有：主题金币/HP/盾等 item id、items/relics/recruitTickets 的 id 合法性、stage 的 isBoss/isElite/boxProb/capsulePool 等字段。**没有战斗奖励表、没有掉落权重、没有 show、没有金币公式**；奖励组数量与 id 不能从内容包推导。
11. 本仓已有 battleFinish 骨架（crates/dtnext-rules-rlv2/src/rlv2.rs:883），但只产出空 rewards、show="1"，且不消费解密战报的 stats、BATTLE boxInfo、buff/relic/模块；需要一个「开战快照 + 解密统计 + 确定性 RNG」的持久化层才能实现本算法。
12. 建议实现拆成三段：A. 输入快照与解密统计落盘（可独立验证）；B. 奖励组生成 + 持久化到 BATTLE_REWARD（先只支持 rogue_1/2/3 抓包可验证路径）；C. rogue_4/5/6 专属组按参考实现补全并标 WEAK。每段都必须用真实战报回放做逐组对拍。

## §1 输入清单与来源

### 1.1 奖励生成读取的状态

| 输入 | 类型/来源 | 参考实现用法 | 证据 |
| --- | --- | --- | --- |
| theme | 当前对局 detail id，rogue_1..6 | 决定金币 id、箱子表、专属池、券池 | 读码/内容包 |
| mode / modeGrade | 当前 run 的 mode（CHALLENGE 等）/难度档 | rogue_6 藏品与招募券细节 | 读码 |
| stageId | BATTLE 快照 stage；缺失取 node.stage | 判断 isBoss（包含 _b_）、ro5_e_/ro5_n_、ro6_duel | 读码 |
| node.type | map 节点 type 位：1 普通、2 精英、4 boss、32 特殊、256 迷雾 | 计算 boss/精英、totemDropCount、rogue_6 pickBattleRelic | 读码/内容包 |
| zone | cursor.zone | rogue_5 通宝的精英/前两层判定 | 读码 |
| killed | 解密战报 stats.checkKilledCnt（参考变量名 battleStats.checkKilledCnt） | index0 金币公式的击杀项 | 读码/抓包（解密样本可见 checkKilledCnt） |
| validKillCnt | battleLog.metadata.validKilledEnemiesCnt / 战报统计 | 参考的奖励生成不直接用；run record 用 | 抓包/读码 |
| completeState | 解密战报顶层 completeState（1 败、2 胜、3 三星） | isPerfect=completeState==3；与奖励组无关 | 抓包/读码 |
| chestCnt | 参考从 BATTLE pending content.battle.chestCnt 取；官方语义未证实 | 参考仅用于构造 boxInfo 的候选 | 读码/抓包（证据弱） |
| goldTrapCnt | 参考从 BATTLE content.goldTrapCnt 取（goldChestTrapId?1:0） | rogue_1 金箱额外金币 | 读码/抓包（仅 1 个正样本） |
| boxInfo | BATTLE content.battle.boxInfo；官方样本含 actual box trap id | 宝箱类型→金币/道具 | 抓包/读码 |
| boxInfo 实际破坏 | 解密战报 stats.extraBattleInfo 的 SIMPLE,trapId,trapId:count | 官方 exDrop 的真实来源（推断） | 抓包（强相关） |
| buff / relic 列表 | 开战时 current.player.buff / 已拥有遗物 / 收藏品 | battle_extra_reward、battle_extra_relic、battle_extra_recruit、boss_extra_3_in_1、up_reward、change_reward | 读码 |
| module 状态 | current.module（copper/scrap/fragment/san/dice/sky/chaos 等） | rogue_5 通宝池、rogue_6 废品池、rogue_4 碎片 | 读码/内容包 |
| runProgress | current.record/brief 与本局累计 | 某些额外掉落（rogue_6 的 arrivedTypes、trace 长度） | 读码/推断 |
| activeDrama / capsule | current.buff 或 module | 金币乘数、宝箱加成、胶囊组 | 读码 |
| RNG | 参考用全局 random()；官方不可见 | 金币、藏品、券、图腾、废品 | 推断 |
| show | 客户端展示值；内容包无字段 | 参考固定 "2" | 读码/抓包 |

### 1.2 battleFinish 请求/响应里实际可拿到什么

- 请求顶层（抓包 req1068 等）：battleLog（base64+ZIP 的 Journal，metadata 10 键）、data（AES 加密战报，需 loginTime）、battleData（stats 为空、isCheat、completeTime）。请求明文里没有 reward 输入（抓包）。
- 响应顶层只有 playerDataDelta：rlv2.current.player.pending 内是 BATTLE_REWARD；mission 是本局任务进度。没有顶层 rewards/result（抓包 56/56）。
- data 解密后才出现 battleData.stats：checkKilledCnt、enemyStats、extraBattleInfo 等；官方奖励组已由服务端算好，客户端只能看到结果，无法从响应反推公式（读码+抓包）。
- BATTLE pending 的 content.battle 有 state/chestCnt/goldTrapCnt/diceRoll/boxInfo/tmpChar/sanity/unKeepBuff（现有 doc §3.2）；但官方样本里 chestCnt/goldTrapCnt 多为 0/1，不能作为实际破坏箱数（抓包，见 §3.4）。

### 1.3 参考实现认为的输入 vs 抓包证明的输入

- 参考实现 battle.ts:302-313 构造 BATTLE 时用 chestCnt=boxKindIds.length（3 种箱 id 全算）、goldTrapCnt=goldChestTrapId?1:0、boxInfo={}；这是参考自己的猜测口径（读码）。
- 官方抓包中 BATTLE boxInfo 常含实际出现的箱型（如 trap_066_rarebox），而破坏与否要看战报 SIMPLE 事件；boxInfo 只表示「本场出现过这个箱子」，不表示已破坏（抓包）。
- 因此官方口径应为：开战快照保存 BATTLE content（含 boxInfo/chestCnt/goldTrapCnt/unKeepBuff），battleFinish 解密 report 后，用 stats.extraBattleInfo 的 SIMPLE 事件修正实际破坏箱数，再生成奖励（推断，需实现验证）。

## §2 输出结构与组序

### 2.1 单组形状

官方 183 组的字段分布：

| 字段 | 类型 | 样本 | 说明 |
| --- | --- | --- | --- |
| index | number | 183/183 | 从 0 连续；0 恒金币组；后续按装配顺序 |
| items | array | 183/183 | 1-3 项；多选一即多个 sub |
| items[].sub | number | 224/224 | 组内序号 0..N-1 |
| items[].id | string | 224/224 | 奖励 item id，均可被内容包 items 解析 |
| items[].count | number | 224/224 | 实测 1-8；金币组可 >1，其余绝大多数 1 |
| done | number | 183/183 | 官方响应全 0；choose 后目标组置 1 |
| exDrop | number | 13/183 | 仅金币组，值恒 1；无 exDropSrc 样本 |

顶层：earn（exp/damage/hp/shield/populationMax/squadCapacity/maxHpUp）、rewards、show、state（26/29 后期样本有，恒 0）。isPerfect 在参考 emit 里但官方 51 个响应样本未见（抓包）；不要依赖。

### 2.2 统计分布（全量 51 响应）

| 指标 | 分布 |
| --- | --- |
| 奖励响应数 | 51 BATTLE_REWARD + 5 GAME_SETTLE = 56 |
| 主题 | rogue_1=1、rogue_2=22、rogue_3=28 |
| 组数/响应 | 2 组:8、3 组:18、4 组:13、5 组:11、6 组:1；共 183 组 |
| 组大小 | 1 项:147、2 项:31、3 项:5 |
| sub 分布 | 0:183、1:36、2:5 |
| item count | 1:162、2:30、3:15、4:8、5:4、6:4、8:1；共 224 项 |
| done | 全部 0 |
| exDrop | 13 组，全为金币组，值 1 |
| index | 0:51、1:51、2:43、3:25、4:12、5:1 |

晚期 _res_ 子集（29 个 BATTLE_REWARD / 33 个 battleFinish 响应）：110 组、134 项，组大小 87/22/1，sub 110/23/1，item count 97/20/9/6/1/1。该子集与 rlv2-combat-loop.md §2.3 的 110 组口径一致；但该文写的「33 个 BATTLE_REWARD 响应」不准确，应是 33 个 battleFinish 响应里 29 个 BATTLE_REWARD + 4 个 GAME_SETTLE（抓包复核）。本文后续以全量 51 响应为主，涉及旧文数字时标注。

### 2.3 官方组序经验

51 个样本显示不存在参考实现那种固定顺序。可重复的模式是：

1. index0 永远是 theme_gold。
2. index1 优先是宝箱额外金币（exDrop gold，13 例）；没有宝箱时，index1 常是 battle_extra_reward 类的单件道具（HP/DICE_POINT/KEY_POINT/VISION/LOCKED_TREASURE/CAPSULE）或第一件藏品/招募券。
3. 之后按主题与节点类型追加：非 boss 常见藏品（1 件）→招募券→图腾（rogue_3）；boss 常见招募券（多职业选项）→藏品（2 件）→图腾。
4. 没有固定「碎片组」；没有参考实现那样把每个额外招募券 buff 拆成独立组。
5. 组 index 连续，index 由服务端按 rewards.length 分配；选择时 index 即数组下标。

典型样本（抓包）：

- res296（ro2_n_1_3，kills28）：0 gold×2；1 gold×2 exDrop；2 treasure×3 选项；3 ticket_pioneer。
- res508（ro2_e_4_2，kills23）：0 gold×8；1 hp；2 relic_grace_64；3 ticket_sniper。
- res660（ro2_b_8，kills111）：0 gold×6；1 ticket_quad_melee；2 relic_fight_121/fight_126/grace_63（3 选 1）。
- res1081（ro3_e_1_3，kills20）：0 gold×3；1 relic_explore_4；2 ticket_warrior；3 totem_G_E2/G_E4。
- res2091（ro1_n_1_2，kills31）：0 gold×3；1 gold×1 exDrop；2 capsule_1；3 ticket_caster。

### 2.4 多选一组的语义

- 官方把「多选一」表达为同一组的多个 sub，而不是多个独立组。36 个多选组里：招募券 2 项（如 rogue_2_recruit_ticket_pioneer + warrior；rogue_2_recruit_ticket_double_4 + medic）、treasure 3 项（全部 rogue_2_treasure）、boss/额外藏品 2-3 项、rogue_3 图腾 2-3 项、rogue_3 招募券 2 项。
- chooseBattleReward 请求 {index,sub}：index 选组，sub 选组内项；官方 110 组对 110 次 choose 的完整链证明每组恰选一次、只发被选 sub 的 item（抓包+旧文）。
- 参考实现把 battle_extra_recruit 的追加券作为独立组，且对非 rogue_6 把每个 battle_extra_recruit buff 独立追加；官方样本不支持这一做法，应合并到同一组（抓包，参考错）。
- done 只标记被选组；重复 choose 已 done 组的行为官方样本没有覆盖，建议实现按 no-op 处理（推断）。

### 2.5 exDrop

- 13 个 exDrop 组全部是金币组（index1），值恒 1；没有 exDropSrc。其含义是「宝箱额外金币」，不是独立的 item 组。
- 官方样本没有选择 exDrop 的请求区别；exDrop 只是客户端展示/统计标记（推断）。

## §3 index0 金币与宝箱/陷阱映射

### 3.1 参考实现公式（读码）

battle.ts:761-874：

- killed = battleStats.checkKilledCnt || 0；
- goldMax = min(14 + floor(killed/10)*5, 30)；
- goldReward = floor(random()*(goldMax-4)) + 5；
- 再乘：isCaerula 的 rogue2VariationGoldMultiplier(zoneVariation)、dramaGoldMultiplier(activeDrama)、hiddenZoneGoldScale(...)；
- 再乘 upRewardGoldMultiplier(filterBuffs("up_reward"), theme)；
- push {index:0,items:[{sub:0,id:theme_gold,count:goldReward}],done:0}。

理论范围 5..30（未乘 buff 前 5..14）。这是当前唯一成文公式，但**与官方 51 个样本矛盾**。

### 3.2 抓包实测金币

| 统计 | 值 |
| --- | --- |
| count 分布 | 1:1、2:22、3:15、4:5、5:4、6:3、8:1 |
| raw 范围 | 1..8 |
| 均值 | rogue_2 3.55（n=22）、rogue_3 2.68（n=28）、rogue_1 3（n=1） |
| 与 killed 相关 | 0.383（弱正相关） |
| 典型 | k12→2、k20→3、k23→8、k23→5、k28→2、k31→3、k44→5、k111→6 |

结论（抓包）：官方存在明显的非击杀随机项，且范围远低于参考公式；不能确认任何「kill 缩放」公式。若参考公式成立，只能解释为乘数被大幅下调，但 51 例从未出现 9-14，分布也不符合该公式。实现建议：先按「经验分布/参考公式」二选一，把金币生成封装为独立函数并标 WEAK，等逐组对拍后再替换（推断）。

### 3.3 宝箱金币表（参考常量，读码）

battle-box-gold.ts:34-61 的 RLV2_BOX_GOLD：

| 主题 | 箱型 trap id | 金币 |
| --- | --- | --- |
| rogue_2 | trap_065_normbox / trap_066_rarebox / trap_068_badbox | 2 / 4 / 10 |
| rogue_3 | trap_108_smbox / trap_109_smrbox / trap_110_smbbox | 2 / 4 / 10 |
| rogue_4 | trap_757_skzbox / trap_759_skzwyx / trap_758_skzmbx | 2 / 5 / 10 |
| rogue_5 | trap_223_dynbox / trap_224_dyrbox / trap_225_dysbox | 2 / 5 / 10 |
| rogue_1 | trap_051_vultres（金箱，无三型） | 每个 +1（phantom-box.ts:38-50） |
| rogue_6 | trap_321/322/323 三型 | 参考未覆盖（读码缺口） |

boxGoldOf(theme, boxInfo, gameConst) 按 boxInfo 的箱型累加；再加 extraGoldFromChest（buff id/count × boxInfo）和 dramaChestGoldBonus；结果 >0 时 push 到 dropGroupIndex(theme,"无主的财富") 的 index（通常 1）；<0 不显示、直接扣 items。rogue_4 年代之刺→rogue_4_fragment_I_1、battle_event_drop_extra 也 push 同一 index。

### 3.4 官方 exDrop 的证据链

- 13 个 exDrop 组中，能按箱型逐值对上的 11 个样本严格等于箱型值：rogue_2 normbox→2、rarebox→4；rogue_3 smbox→2、smrbox→4、smbox+smrbox→6；rogue_1 goldTrapCnt=1→1。
- 反例：res116（ro2_n_1_3）BATTLE boxInfo 有 rarebox1，但无 exDrop；res142（ro2_e_1_3）BATTLE boxInfo normbox1，但战报只有 trap_067_dice 事件；res1067（ro3_n_1_2）BATTLE boxInfo normbox1，无 exDrop。
- 解密战报证据：seq207/297/539/585 的 battleData.stats.extraBattleInfo 里有 SIMPLE,trap_065_normbox,trap_065_normbox:1 或 SIMPLE,trap_066_rarebox,trap_066_rarebox:1 时才出现 exDrop；seq585 同时有 KILL_COUNT,trap_066_rarebox:2，但 observed exDrop=4，说明应按 SIMPLE 键的 value 计破坏箱数，KILL_COUNT 不能乘 4。
- 因此实现口径：解析解密战报 stats.extraBattleInfo，只认 SIMPLE,<trapId>,<trapId> 的 value 为破坏数，逐箱按 RLV2_BOX_GOLD 累加；BATTLE boxInfo 只作为兜底/展示，不直接产生 exDrop（推断+强相关证据）。
- 官方 BATTLE chestCnt/goldTrapCnt 不能作为破坏计数：多个 exDrop 行这两个值为 0；仅 rogue_1 goldTrapCnt=1 一个正样本（抓包）。

## §4 各主题专属组

### 4.1 汇总表

| 主题 | index0 金币 | 宝箱/额外金币 | 招募券 | 藏品/碎片 | 其他专属 | 证据 |
| --- | --- | --- | --- | --- | --- | --- |
| rogue_1 | rogue_1_gold，1-8（n=1） | 金箱 trap_051_vultres 每个 +1 | RECRUIT_TICKET 普通券 | 参考：1 碎片+0.4 藏品 | 胶囊（CAPSULE，capsulePool） | 抓包 1 例 + 读码 |
| rogue_2 | rogue_2_gold，均值 3.55 | normbox 2 / rarebox 4 / badbox 10 | 职业券，常多选 | 参考碎片+0.4 藏品；抓包无碎片组 | LOCKED_TREASURE（rogue_2_treasure，3 选 1）、DICE_POINT、HP | 抓包 22 例 + 读码 |
| rogue_3 | rogue_3_gold，均值 2.68 | smbox 2 / smrbox 4 / smbbox 10 | 职业券，常多选 | 参考碎片+0.4 藏品；抓包无碎片组 | TOTEM（rogue_3_totem_*）2-3 选 1、VISION、EXPLORE_TOOL | 抓包 28 例 + 读码 |
| rogue_4 | rogue_4_gold | skzbox 2 / skzwyx 5 / skzmbx 10 | 7 职业券（参考） | 参考碎片（fragment_I_1）+0.4 藏品；无样本 | 年代之刺→fragment_I_1；无抓包 | 读码 + 内容包 |
| rogue_5 | rogue_5_gold | dynbox 2 / dyrbox 5 / dysbox 10 | 参考 7 职业券 | 参考 0.4 藏品 | 通宝 COPPER（ro5_e_* 必掉、ro5_n_* 35%）、ITEM_PACK | 读码 + 内容包 |
| rogue_6 | rogue_6_gold | trap_321/322/323（参考未给金币值） | 8 职业券 + battle_extra 变体 | 参考 0.4 藏品（boss 2 件） | SCRAP 废品 0-2 件、CHARACTER、node_duel_scrap、drop_extra_pool | 读码 + 内容包 |

### 4.2 参考实现的概率/数量（读码，均为参考值，非官服证据）

| 组 | 概率/数量 | 备注 |
| --- | --- | --- |
| 非 rogue_6 碎片 | 100%，1 件 | 官方 51 例 0 碎片，参考与官服矛盾（抓包） |
| 非 rogue_6 藏品 | 普通节点 40%、boss 100%；普通 1 件、boss 2 件 | 抓包有 relic 组，数量多为 1；boss 多选组见 §2.4 |
| rogue_5 通宝 | ro5_e_* 100%；ro5_n_* 35% | 抓包无 rogue_5 样本，WEAK |
| rogue_6 废品 | boss 2 件；其它 random()<0.5 给 1 件 | 抓包无 rogue_6 样本，WEAK |
| rogue_6 藏品 | 普通 40%、boss/居民据点 100%；boss 2 件 | 同上 |
| rogue_6 额外 drop_extra | chance=min(0.2+步数*0.02, 0.6) | 步数来自 band_21 trace 或 layer_meet_node_types，WEAK |
| 招募券（非 rogue_6） | 基础组必出；`battle_extra_recruit_ticket` 扩充同组选项，`battle_extra_recruit` 按 up 概率追加独立掉券 | 组结构按抓包，池候选由内容包约束；概率/权重 WEAK |
| boss 三选一 | 每个 boss_extra_3_in_1 buff 抽最多 3 件 | 官方多选组 2-3 项，池来源待对拍 |

### 4.3 各主题细节

**rogue_1**：唯一官方奖励样本 ro1_n_1_2（kills31）：0 gold×3；1 gold×1 exDrop（goldTrapCnt=1）；2 capsule_1；3 ticket_caster。没有碎片/藏品/图腾。内容包 items 里 CAPSULE 型 rogue_1_capsule_* 合法；stages 的 capsulePool/capsuleProb 是参考 capsule.ts 用的，battle.ts 的奖励装配不读（读码）。

**rogue_2**：抓包 22 例，最常见 3-4 组：gold→(ex gold)→relic→ticket，或 gold→treasure×3→ticket。多选组：rogue_2_treasure 3 项全同 id（LOCKED_TREASURE）、rogue_2_recruit_ticket_double_4 + medic、rogue_2_recruit_ticket_pioneer + warrior。没有 FRAGMENT 组；参考的非 rogue_6 无条件碎片组不成立。

**rogue_3**：抓包 28 例，常见 4-5 组：gold→relic→ticket→totem（2-3 选 1）；精英多 relic。图腾 id 均 rogue_3_totem_*，items type=TOTEM；参考 totemDropCount(nodeTypeName) 决定件数，抓包为 1 组内 2-3 个 sub，不拆组。

**rogue_4/5/6**：没有任何官方奖励抓包。下列均为参考实现/内容包：
- rogue_4：battle.ts:1065-1140 的碎片/藏品分支 + battle-box-gold.ts 的 skz 箱表；内容包有 FRAGMENT 54 条、trap_757/759/758。
- rogue_5：battle.ts:953-978 的通宝分支；gameConst.itemDropTagDict 有 "4":"通宝馈赠"、"5":"伥怪遗宝"；内容包 COPPER 2334 条、三型箱 trap_223/224/225。
- rogue_6：battle.ts:980-997 废品 + :1141-1213 藏品分支；gameConst.itemDropTagDict 有 "6":"隐藏的宝藏" 等 7 个额外标签；内容包 SCRAP 30 条、三型箱 trap_321/322/323、toolBoxTrapId trap_320_shtlbx。注意参考的 RLV2_BOX_GOLD 未给 rogue_6 箱型金币值，参考实现存在缺口。

### 4.4 参考实现专属组顺序（读码）

1. 先 index0 金币。
2. 宝箱金币组（dropGroupIndex("无主的财富")，通常 index1）。
3. rogue_5 通宝（dropGroupIndex("通宝馈赠")，通常 index4）。
4. rogue_6 废品（每组一个 index，sub 为废品序号）。
5. 招募券：Rogue1–5 基础组从主题可用存票券池抽取，`battle_extra_recruit_ticket` 在同组选项中不放回追加 `count` 张，`battle_extra_recruit` 按每个 buff 的 `up` 概率追加独立掉券；Rogue6 沿用专属规则（`battle_extra_recruit_ticket` 为职业多选）。池成员由内容包限制，具体概率和权重 WEAK。
6. boss 的 boss_extra_3_in_1：每个 buff 一组，最多 3 件不重复（**抓包支持多选组，但组内 sub 数量/来源需对拍**）。
7. 非 rogue_6：碎片 1 件（无条件）+ 藏品（boss 100%/2 件、非 boss 40%/1 件）+ rogue_3 图腾若干独立组。
8. rogue_6：藏品（boss/居民据点 100%、其它 40%；boss 2 件）+ 额外 drop_extra_pool + ro6_duel 零件。
9. Sami 调查 battle_reward_off：清空 rewards，只保留 exp/战报。

官方与参考的结构性差异：官方没有碎片组；官方把多个额外券/图腾合并为多选组；官方没有按 dropGroupIndex 的固定位置约束（index 仍连续）；官方 index1 常是 battle_extra_reward 道具而不是宝箱组。实现应以官方抓包分组为外层框架，主题池/概率参考 TS，并逐项标 WEAK。

## §5 show 值与复刻策略

### 5.1 统计

| show | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 样本 | 12 | 9 | 5 | 2 | 7 | 6 | 4 | 0 | 0 | 2 | 1 | 1 | 1 | 1 |

- 同一场固定；不同场与组数/主题/kills 无对应（5 组 show=1/2/3；6 组 show=10；2 组 show=1；3 组 show=10）。
- 参考硬编码 "2"；内容包无该字段；客户端 dump 的字符串枚举未还原生成规则（读码/抓包）。
- 未验证客户端是否按 show 播放不同动画/是否校验范围。

### 5.2 建议

优先固定 show="2"（与参考一致、客户端口径已知安全）；若希望更接近官服统计，可在 BATTLE_REWARD 生成时用持久化 RNG 取 1..14 并写入 pending，保证 WAL 重放一致。不建议从内容包/组数推算（无证据）。无论哪种都要在实现注释和本文标 WEAK。

## §6 内容包可验证项与不可验证项

### 6.1 可验证

- 所有 224 个官方 item id 都能被 details[theme].items 找到（抓包+内容包）；类型覆盖 GOLD、RECRUIT_TICKET、RELIC、HP、DICE_POINT、LOCKED_TREASURE、KEY_POINT、TOTEM、VISION、CAPSULE。
- gameConst.goldItemId 与 index0 id 完全一致（各主题 theme_gold）；hpItemId/shieldItemId/keyItemId 与 battle_extra_reward 的 id 对应（读码+内容包）。
- gameConst.itemDropTagDict 提供 index→名称映射：rogue_1 {"1":"无主的财富"}；rogue_2 {"1":"无主的财富"}；rogue_3 {"1":"无主的财富","2":"密文遗赠","3":"调查嘉奖"}；rogue_4 {"1":"无主的财富"}；rogue_5 {"1":"无主的财富","4":"通宝馈赠","5":"伥怪遗宝"}；rogue_6 {"1":"无主的财富","6":"隐藏的宝藏","7":"备用零件","8":"行动力转化","9":"城中遗产","10":"希望硕果","11":"出土文物？"}。
- details[theme].stages 提供 stageId、isBoss/isElite、boxProb[2]、capsulePool/capsuleProb、vutresProb；可验证关卡及箱型概率存在，但奖励生成算法不读 boxProb（读码）。
- relics/recruitTickets 可校验藏品/券 id 合法性；recruitTickets 字段 profession/rarity/professionList/rarityList/extraEliteNum/extraFreeRarity/extraCharIds。

### 6.2 不可验证/无数据

| 项 | 结论 | 证据 |
| --- | --- | --- |
| 战斗奖励表 | 不存在；stages 无 reward 列表 | 内容包 |
| 金币公式 | 无表；参考公式与抓包不符 | 内容包+抓包 |
| 奖励组数量/顺序/概率 | 无表，只能参考 TS + 抓包经验 | 读码/抓包 |
| show | 无字段、无枚举语义 | 内容包/抓包 |
| 宝箱金币常数 | 只在参考实现常量表 | 读码 |
| 碎片/图腾/通宝/废品池 | 只能从 items/relics/copper/scrap 表全量枚举；参考用 detail.items 前缀/池 id | 读码+内容包 |
| rogue_4/5/6 实测 | 无抓包样本 | 抓包缺口 |

### 6.3 数据规模（内容包）

rogue_1 stages90/items366/relics265/recruitTickets36；rogue_2 97/366/294/38；rogue_3 99/486/380/38（另 TOTEM43、EXPLORE_TOOL6）；rogue_4 127/…/431/43（FRAGMENT54）；rogue_5 178/…/576/103（COPPER2334）；rogue_6 184/…/395/94（SCRAP30、CHARACTER140）。rogue_6 标准 8 职业券存在：rogue_6_recruit_ticket_{pioneer,warrior,tank,sniper,caster,support,medic,special}，另有 _sp/_vip/_candle。

## §7 本仓实现缺口与需持久化字段

### 7.1 现有代码

- crates/dtnext-rules-rlv2/src/rlv2.rs:665 BattleOutcome {complete_state, kill_cnt, interrupt, give_up}；:684 BattleFinishOutcome {victory, final_battle}；:705 move_and_battle_start；:850 battle_finish_with_data（tower::decrypt_battle_data）；:883 battle_finish。
- :937 final_battle = zone_end || node_type & 4 != 0；:940-957 胜利且非终战构造 BATTLE_REWARD：earn 由 apply_battle_exp 生成，rewards: []、show: "1"、state: 0（骨架）。:975 清 ext ["rlv2","battle"]；:988 apply_battle_exp。
- move 写入 ext ["rlv2","battle"] = {battleId,stage,zone,position,node,ts}（:834-845）；BATTLE content 骨架 :818-831 {state:1,chestCnt:0,goldTrapCnt:0,diceRoll:[1],boxInfo:{},tmpChar:[],sanity,unKeepBuff:[]}。当前完全未消费解密战报的 battleData.stats/extraBattleInfo、buff、遗物、模块和 RNG。

### 7.2 BATTLE_REWARD 生成前必须持久化

1. 开战快照：battleId、stageId、node index/type、zone、zone_end、position、ts，以及 BATTLE content（boxInfo/chestCnt/goldTrapCnt/diceRoll/unKeepBuff）。现有 ext 只有前半部分，boxInfo 等需要补。
2. 战斗输入：开战时 buff 全量（battle_extra_reward/relic/recruit、up_reward、change_reward、boss_extra_3_in_1）、已拥有 relic/收藏品集合、module 状态（copper/scrap/fragment/san/dice/sky/chaos）、collectible/胶囊、activeDrama。
3. 解密统计：completeState、killCnt/checkKilledCnt、validKilledCnt、stats.extraBattleInfo（SIMPLE trap 事件）、enemyStats 摘要（若要 record）。
4. 概率源：一个在 battleFinish 前取定的 RNG seed 与 counter（或直接记录已生成奖励），并写入 WAL 记录；WAL 重放必须复用，不能在重放时重新取 now/随机。
5. 展示与分组：show 选定值、index→组类型的分配（官方 index 是生成顺序，重建时必须保持数组顺序）。
6. 本局累计：mode/modeGrade/难度、trace 长度、zone/节点计数、wonStages、kills、arrivedTypes、hunts、bossWins 等（参考的 extraRelicDrop/rogue_6 用；没有则可先置 0 并标 WEAK）。

### 7.3 WAL 与 choose/finish

- battleFinish 的 WAL 记录必须包含 data 摘要（或完整加密串）+ 输入快照 + 生成的 rewards，确保重放得到同一 pending；若只记录 data 和状态，重放会重新抽随机，导致 rewards 与已发给客户端的响应不一致。
- chooseBattleReward 的 WAL 记录应含 index/sub + 发放的 items；重放时只置 done/发同一 items，不重新算组。
- finishBattleReward 的 WAL 记录应含清 pending 与 map 展开结果；重放不重算奖励。
- 现有 ext ["rlv2","battle"] 在 battle_finish :975 被删除，choose 阶段要从 pending 自身读 rewards；不要依赖 ext 快照。建议把开战快照另存到 dnExt 或 pending content，choose/finish 都不再需要 ext。

### 7.4 建议算法伪代码（实现参考，非产品代码）

~~~text
inputs = pending BATTLE content + ext snapshot + decrypted report + current player/relic/module
rng = seeded_rng(stored_seed, stored_counter)
rewards = []
push_gold(rewards, theme, killed, buffs, activeDrama)
push_box_gold(rewards, theme, report.extraBattleInfo, gameConst, boxInfo)
if theme == rogue_5: push_copper(...)
if theme == rogue_6: push_scrap(...)
push_tickets(...)
if is_boss: push_boss_extra_3_in_1(...)
if theme != rogue_6: push_fragment_relic_totem(...)
else: push_rogue6_relic_drop_extra(...)
if sami_battle_reward_off: rewards.clear()
store rewards in BATTLE_REWARD pending; persist seed/counter
~~~

其中 is_boss 建议优先 node_type & 4，stageId 含 _b_ 作为兜底；is_elite 用 node_type & 2。push_gold 先按经验分布/参考公式实现并单测对拍；push_box_gold 只认 SIMPLE trap 事件，不认 chestCnt。

## §8 风险与未验证项

| 编号 | 风险 | 影响 | 证据等级 |
| --- | --- | --- | --- |
| R1 | 奖励算法无内容包表，参考实现是单源（TS 复原） | 全算法均可能偏差 | 读码/内容包 |
| R2 | 官方 index0 金币 1-8 与参考公式 5-14 不符 | 金币数值错、经济偏差 | 抓包 |
| R3 | 参考无条件碎片组，官方 51 例 0 碎片组 | 多给/少给奖励 | 抓包 |
| R4 | 官方组序与参考固定顺序不同 | 客户端展示/选择顺序不同 | 抓包 |
| R5 | BATTLE chestCnt/goldTrapCnt 语义不确定 | 宝箱金币/额外掉落错 | 抓包 |
| R6 | 实际破坏箱数需从解密战报 SIMPLE 事件取，只有 4 个解密正样本 | 宝箱 exDrop 可能漏/多 | 抓包+推断 |
| R7 | show 1-14 语义未知，参考固定 "2" | 客户端展示不确定 | 抓包/读码 |
| R8 | rogue_4/5/6 无官方奖励抓包 | 三主题专属组只能按参考实现 | 抓包缺口 |
| R9 | 多选组/额外券组合并规则只有样例，无概率表 | 组内选项数量可能错 | 抓包/推断 |
| R10 | 随机源/顺序未知，WAL 必须自行保证确定性 | 重放奖励不一致 | 推断/实现约束 |
| R11 | 186 次 choose 对 183 组，多 3 次（index4 +2、index5 +1） | 重复选择/重试语义未解释 | 抓包 |
| R12 | 脚本统计口径差异（旧文 33 BATTLE_REWARD vs 实际 29+4 GAME_SETTLE） | 文档/对拍基线偏差 | 抓包复核 |
| R13 | 内容包版本 2.7.71，rogue_6 箱型金币在参考表缺失 | 后续主题不完整 | 读码/内容包 |
| R14 | item count 只有 1-8 的样本；非金币多件物品（如材料包）没有样本 | count 语义可能错 | 抓包缺口 |

未验证项（优先级从高到低）：
1. index0 金币的真实公式（需更多带 kills 的官方样本，最好拿到服务端实现或逐局对拍）。
2. 官方组生成顺序的完整规则（是否按节点类型分支、是否存在主题内固定优先级）。
3. 碎片组缺失是版本差异还是参考实现错误（需 rogue_4/5/6 样本或更晚版本）。
4. show 的客户端消费逻辑。
5. chestCnt/goldTrapCnt 的官方写入规则与 boxInfo 的实际语义。
6. rogue_6 三型箱金币值、drop_extra_pool/ro6_duel 的具体池。
7. 多选组的概率/数量生成（battle_extra_recruit_ticket 的 count 与职业过滤）。
8. 失败/终战是否仍生成奖励组（官方 5 个 GAME_SETTLE 无 rewards）。

## §9 证据文件与复现

- 官方抓包：D:/develop/DoctorateTs/reference/tmp 下有三套命名：早期 rlv2_battleFinishrequest<n>.json / rlv2_battleFinishresponse<n>.json，晚期 rlv2_battleFinish_req_<n>.json / rlv2_battleFinish_res_<n>.json，另有单文件 rlv2_battleFinish.json；请求与响应按序号配对（responseN 对应 requestN+1）。rlv2_chooseBattleReward_* 共 186 份；rlv2_moveAndBattleStart_* 提供 BATTLE content。
- 参考实现：D:/develop/DoctorateTs/app/game/modules/roguelike/battle.ts:664-1230；battle-drop-extras.ts:20-390；battle-box-gold.ts:34-119；reward.ts:11-43。
- 内容包：D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json（details rogue_1..6 的 gameConst/items/relics/recruitTickets/stages/copper/scrap）。
- 本仓：crates/dtnext-rules-rlv2/src/rlv2.rs:665/684/705/850/883/937/988；crates/dtnext-rules/src/game_modes/tower.rs:1317/1322（login_time_of/decrypt_battle_data）。
- 统计口径：56 份 battleFinish 响应、51 份 BATTLE_REWARD、183 组/224 项、choose 186 份等数字，均由临时 Node 脚本遍历上述抓包 JSON 后汇总（脚本在取证后删除，未留产品代码）。
- 说明：本文只读调研，未改产品代码/契约/其它 docs，未 git commit；除本文件外无新增文件。
