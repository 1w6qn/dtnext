# rlv2 战斗奖励生成（BATTLE_REWARD.rewards）取证报告

- 项目：DoctorateNext（Rust 明日方舟私服）
- 日期：2026-11-13
- 抓包：2025-01-20 官方服会话（客户端 2.7.71），rlv2 battleFinish / chooseBattleReward / finishBattleReward
- 内容包：data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793（roguelike_topic_table）
- 只读调研；未改产品代码、契约、其它 docs，未 git commit

> **实施状态（第一百八十九切片，2026-11-13，已落地）**：§1 骨架层与 §8 数值/概率拟合已实现为 `crates/dtnext-rules/src/rlv2_reward.rs`（`build_rewards`/`battle_base_exp`/`VICTORY_EXP_BONUS=3`），`rlv2.rs` `battle_finish` 用 `battleData.leftHp` 计算 `earn.damage/hp/shield`、`isPerfect=damage==0`（§8.3 纠错已生效）、升级按 `PlayerLevelTable`；WAL payload 增 `leftHp`；探针 `tmp/s190/probe.mjs` 109/0。残余 WEAK：组数/概率为拟合、未观测关卡线性 fallback、`earn.shield` 近似、旧 WAL 无 leftHp。

## 0. 结论摘要

当前切片 177 在胜利时写入 rewards: [] 空骨架（crates/dtnext-rules/src/rlv2.rs:1764-1773），这是玩家可见的空奖励。官方 BATTLE_REWARD 的生成规则可以拆成两层：

1. 骨架层（A 级，可落地）：每场胜利都有 1 个基础金币组（index 0）+ 1 个招募券组 + 若干可选类别组；r4 另有 1..4 个碎片组和 0..1 个藏品组；此外 0..3 个 exDrop 额外组。组内 1..3 个同类别候选物品，玩家 choose 时选 sub。
2. 数值/概率层（B/C 级，只能拟合）：组数、各类别出现概率、金币数量、碎片/藏品具体物品、exDrop 触发在 roguelike_topic_table 内都没有权威表，只能从 74 个初始快照反推分布。show 1..14 的精确语义未证实，客户端 C# 不消费，建议固定 "2"。

关键纠错（本报告新增）：earn.isPerfect 不是 completeState==3。23 份 raw 对拍显示 isPerfect = (本场未损失目标生命)，即 earn.damage==0；completeState==3 只表示本次没有漏怪（duel 例外）。当前 apply_battle_exp 用“下一级所需经验+3”计算 exp，对 level>=3 已与抓包不符（08-37 level3 实测 exp=15，当前公式会给 27）。切片 178 若只补 rewards 而不修 earn，玩家仍会看到错误经验。

## 1. 证据分级与样本口径

等级定义：

- A：抓包原始字段、反编译 C# 类、内容包字段直接可见，且多份样本逐字段一致。
- B：多份样本一致，但样本量有限、无官方服务端逻辑佐证，或存在少量反例。
- C：参考实现/单点推断，未在官服真机证实。
- WEAK：只能近似，实现时必须标注。

样本口径（去重后）：

| 来源 | 数量 | 说明 |
|---|---:|---|
| 原始 battleFinish 响应 | 27 | D:/develop/DoctorateTs/reference/tmp/rlv2/battleFinish |
| 原始 battleFinish 请求 | 27 | D:/develop/DoctorateTs/reference/tmp/request_rlv2/battleFinish |
| 扁平 battleFinish 文件 | 113 | 56 请求 + 57 响应/base（含 3 个多值拼接文件） |
| 唯一初始 BATTLE_REWARD | 74 | r1 1、r2 22、r3 28、r4 23 |
| 唯一 chooseBattleReward 快照 | 343 | 初始 74 + 选择后的状态 |
| 唯一 finishBattleReward 快照 | 23 | 结束后 pending 清空 |
| 全部唯一奖励快照 | 417 | 418 条，去重 1 条 |

“初始”指 battleFinish 响应里刚生成的 BATTLE_REWARD，rewards[].done 全为 0。choose 后 done 变 1，finish 后整个 BATTLE_REWARD pending 被移除。生成规则只对“初始”快照有意义，不能用 choose/finish 后的快照统计组数。

raw 请求里的 data 是 AES-128-CBC 加密战报，密钥来自登录时间：D:/develop/DoctorateTs/app/core/utils/crypt.ts:27-57，key=md5("pM6Umv*^hVQuB6t&" + loginTime)；本会话 loginTime=1737361194（D:/develop/DoctorateTs/reference/tmp/account/syncData/2025-01-20T08-19-53-587Z.json 的 ts）。23 条 raw 全部解密成功，得到 completeState、killCnt、validKillCnt、battleData.stats（含 extraBattleInfo）等字段。扁平快照只能拿到响应，没有 extraBattleInfo；本报告的 exDrop/extraBattleInfo 关系主要基于 23 条 raw。

内容包读取路径：D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json 的 details[theme]。stages 字段有 boxProb、capsuleProb、vutresProb、isBoss、isElite、difficulty 等，没有 rewards/奖励组/权重字段；gameConst 有 goldItemId、normBoxTrapId、rareBoxTrapId、badBoxTrapId、goldChestTrapId、itemDropTagDict 等，也没有奖励组表。

## 2. wire 形状与生命周期

官方初始 BATTLE_REWARD 的字段（首个 raw 样本，2025-01-20T08-25-50）：

    {
      "index": "e_8",
      "type": "BATTLE_REWARD",
      "content": { "battleReward": {
        "earn": {
          "damage": 0, "hp": 0, "shield": -1,
          "exp": 13, "populationMax": 4,
          "squadCapacity": 0, "maxHpUp": 0
        },
        "rewards": [
          { "index": 0, "items": [{ "sub": 0, "id": "rogue_4_gold", "count": 1 }], "done": 0 },
          { "index": 1, "items": [{ "sub": 0, "id": "rogue_4_fragment_F_25", "count": 1 }], "done": 0 },
          { "index": 2, "items": [{ "sub": 0, "id": "rogue_4_fragment_F_09", "count": 1 }], "done": 0 },
          { "index": 3, "items": [{ "sub": 0, "id": "rogue_4_recruit_ticket_support", "count": 1 }], "done": 0 },
          { "index": 4, "items": [{ "sub": 0, "id": "rogue_4_fragment_I_1", "count": 1 }], "done": 0, "exDrop": 1 }
        ],
        "show": "4",
        "state": 0,
        "isPerfect": 1
      } }
    }

字段语义（A）：

- index：事件 id，形如 e_N；rewards[].index 是该组序号（0 起连续）。
- items：1..3 个候选，sub 是组内序号；chooseBattleReward 请求 {"index":N,"sub":M} 精确命中。组内不是“多件同时给”，而是“多选一”。
- done：初始 0，choose 后 1；客户端用于显示已领取。
- exDrop：只在额外来源组上出现，捕获值 1；普通组没有该字段。
- exDropSrc：74 个初始快照中 0 命中（grep D:/develop/DoctorateTs/reference/tmp 全树 0）。客户端 RoguelikeReward.cs:7-27 有 string exDropSrc 字段，官方抓包不带它仍能显示，说明缺失可接受；实现时省略或填 "None" 均可，建议与官方一致省略。
- show：字符串，1..14，同一场固定；不参与奖励内容（见 §7）。
- state：初始 0；本报告 74 个初始快照全部 0（无其它值样本）。
- isPerfect：0/1；r4 23 份可对拍，r2/r3 扁平快照无该字段。
- earn：exp/等级增量 + 本场生命/护盾变化；见 §8。

客户端类（A）：

- D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/Torappu/RoguelikeReward.cs:7-27：class RoguelikeReward { string index; List<RoguelikeItemBundle> items; bool done; bool exDrop; string exDropSrc; }。
- D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/Torappu/PlayerRoguelikePendingEvent.cs:12-39：BattleRewardContent { List<RoguelikeReward> rewards; RoguelikeStageEarn earn; string show; int state; int isPerfect; }；:42-70 BattleContent 有 chestCnt/goldTrapCnt 等字段。
- D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/Torappu/RoguelikeStageEarn.cs:6-30：exp、populationMax、squadCapacity、hp、shield、maxHpUp。

注意：抓包 rewards[].index 是 JSON number，客户端字段是 string；官方 JSON 能被客户端接受，说明 Json.NET 做了 number→string 转换。当前实现用 number 即可，不要为了“string”改成字符串，否则现有 choose 处理（as_i64）要跟着改。

生命周期与当前代码：

- 生成：crates/dtnext-rules/src/rlv2.rs:1683 battle_finish，:1756-1773 胜利非终战分支写 rewards: []、show "1"、state 0，缺 isPerfect。
- 领取：crates/dtnext-rules/src/rlv2.rs:4498 choose_battle_reward，已实现 index/sub 精确匹配、done 置 1、grant_reward_item、refresh_cursor_fog。
- 结束：crates/dtnext-rules/src/rlv2.rs:4597 finish_battle_reward，清 BATTLE_REWARD pending 并转 WAIT_MOVE。
- 因此切片 178 的主要工作只在 battle_finish 的生成部分；choose/finish 无需重做，只需保证生成的 index/sub/items 自洽。
- WAL 重放：battle_finish 在 shard 的 OP 重放路径也会执行（当前 outcome 只含 complete_state/kill_cnt/interrupt/give_up）。若生成依赖 extraBattleInfo、hp/shield、miss 等未进 outcome 的字段，必须扩 BattleOutcome/WAL payload，否则 live 与重放结果不一致。这是 M 级工作的前置项。

## 3. 组数由什么决定

### 3.1 总组数与主题

74 个初始快照的总组数分布：

| 总组数 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 场数 | 8 | 18 | 13 | 14 | 10 | 4 | 4 | 3 |

分主题：

| 主题 | 场数 | 总组数分布 | 平均总组数 | 平均基础组 | 平均 exDrop 组 |
|---|---:|---|---:|---:|---:|
| rogue_1 | 1 | 4:1 | 4.00 | 3.00 | 1.00 |
| rogue_2 | 22 | 2:5、3:8、4:6、5:3 | 3.32 | 3.14 | 0.18 |
| rogue_3 | 28 | 2:3、3:10、4:6、5:8、6:1 | 3.79 | 3.50 | 0.29 |
| rogue_4 | 23 | 5:3、6:9、7:4、8:4、9:3 | 6.78 | 5.30 | 1.48 |

r4 的基础组数 4..7（4:6、5:5、6:11、7:1）；r2 基础组数 2..5（2:6、3:10、4:3、5:3）；r3 基础组数 2..5（2:5、3:9、4:9、5:5）。总组数 = 基础组数 + exDrop 组数。

### 3.2 节点类型

按 stageId 的第二个 token（n/e/b/t/duel/ev）分类：

| 主题:类型 | 场数 | 总组数均值 | 范围 | 基础组均值 | exDrop 均值 |
|---|---:|---:|---:|---:|---:|
| rogue_4:n | 13 | 6.54 | 5..9 | 5.15 | 1.38 |
| rogue_4:e | 5 | 7.80 | 6..9 | 5.80 | 2.00 |
| rogue_4:b | 2 | 6.50 | 6..7 | 4.00 | 2.50 |
| rogue_4:t | 1 | 7.00 | 7 | 6.00 | 1.00 |
| rogue_4:duel | 2 | 6.00 | 6 | 6.00 | 0.00 |
| rogue_2:n | 12 | 3.00 | 2..4 | 2.67 | 0.33 |
| rogue_2:e | 7 | 4.14 | 3..5 | 4.14 | 0.00 |
| rogue_2:t | 1 | 2.00 | 2 | 2.00 | 0.00 |
| rogue_2:b | 2 | 3.00 | 3 | 3.00 | 0.00 |
| rogue_3:n | 20 | 3.45 | 2..5 | 3.10 | 0.35 |
| rogue_3:e | 6 | 4.67 | 4..6 | 4.50 | 0.17 |
| rogue_3:b | 1 | 4.00 | 4 | 4.00 | 0.00 |
| rogue_3:ev | 1 | 5.00 | 5 | 5.00 | 0.00 |

结论（B）：

- 基础组数主要由“主题 + 节点类型/层数”决定：精英普遍比普通多 0.7..1.5 组；r4 的普通 4..7 组、精英 5..6 组；r2 普通 2..4 组、精英 3..5 组；r3 普通 2..5 组、精英 4..5 组。
- exDrop 组数在 r4 明显更高（精英/宝箱/特殊陷阱更多），r2/r3 的 exDrop 基本只是额外金币（0..1 组）。
- 74 个样本不足以拟合出精确公式。全样本 n~kill 相关系数 0.139、n~剩余生命 -0.453；按主题分层后 r4 n~kill 0.386、n~剩余生命 -0.481，r2 n~zone 0.478、r3 n~zone 0.428。剩余生命/击杀与组数有弱相关，但被 zone/节点类型混杂，不能作为公式依据。
- 推荐做法：不要拟合连续公式；直接按“主题 + 节点类型”的经验分布采样基础组数，再叠加 exDrop 组数。这是可落地的 B 级实现。

### 3.3 组数、show 与主题的关系

同一主题同一 stage 的不同场次，总组数和 show 都会变，例如 r4 ro4_n_1_1 两场：n=5/show=4 与 n=5/show=2；ro4_n_2_7：n=7/show=2 与 n=6/show=4。说明组数与 show 都含随机性，且二者没有一一对应（show2 可对 n5/6/7/8/9，show4 可对 n5/6/8/9）。因此不能用 show 推组数，也不能用组数推 show。

## 4. 组内 items 构成与概率

### 4.1 基础模板（A）

每个主题每场固定包含：

- 1 个金币组，index 0，恰好 1 组；
- 1 个招募券组，恰好 1 组；
- 其余为可选类别组。

分主题基础类别统计（只统计非 exDrop 组）：

| 主题 | 场数 | GOLD | TICKET | 其它类别（出现场次/总组数） |
|---|---:|---:|---:|---|
| rogue_4 | 23 | 23 组 | 23 组 | FRAGMENT 23/65；RELIC 11/11 |
| rogue_2 | 22 | 22 组 | 22 组 | RELIC 10/13；DICE 4/4；HP 4/4；TREASURE 3/3；KEY 1/1 |
| rogue_3 | 28 | 28 组 | 28 组 | TOTEM 17/17；RELIC 12/15；VISION 6/6；HP 4/4 |
| rogue_1 | 1 | 1 组 | 1 组 | CAPSULE 1/1 |

每场基础组数 = GOLD 1 + TICKET 1 + 可选类别组数。

具体分布：

- r4 FRAGMENT 每场 1..4 组：1 组 2 场、2 组 5 场、3 组 11 场、4 组 5 场；平均 2.83 组/场。RELIC 0/1 组：11 场有、12 场无。
- r2 RELIC 0/1/2 组：12 场 0、7 场 1、3 场 2；DICE/HP 各 4 场（均 1 组）；TREASURE 3 场；KEY 1 场。
- r3 TOTEM 0/1 组：11 场 0、17 场 1；RELIC 0/1/2 组：16/9/3 场；VISION 6 场；HP 4 场。

类别内候选物品（A，抓包直接可见）：

- GOLD：rogue_N_gold，count 见 §5。
- TICKET：招募券，可能是单职业券（caster/medic/pioneer/sniper/special/support/tank/warrior）、quad 券（近战/远程四选一）、double 券（rogue_2/3 的 double_3/double_4）或 quad 折扣券；组内 1..3 个候选。
- FRAGMENT（r4）：fragment_D_xx / F_xx / I_1，组内通常 1 个；I_1 是 exDrop 的常见物品。
- RELIC：relic_fight / relic_grace / relic_legacy / relic_explore / relic_res / relic_book / relic_boss 前缀，具体 id 来自内容包 relics。
- TOTEM（r3）：totem_A/B/G/R 前缀，具体 id 来自内容包（r3 的 totemBuff 模块/items）。
- DICE/HP/KEY/TREASURE/VISION/CAPSULE：固定单 id（rogue_N_dice、rogue_N_hp、rogue_N_key、rogue_N_treasure、rogue_N_vision、rogue_1_capsule_1）。

### 4.2 组内候选数量

| 主题 | 1 个候选 | 2 个候选 | 3 个候选 |
|---|---:|---:|---:|
| rogue_4 | 150 组 | 6 组 | 0 |
| rogue_2 | 60 组 | 9 组 | 4 组 |
| rogue_3 | 83 组 | 22 组 | 1 组 |

结论（A）：组内候选数量是 1..3，且同一组的候选属于同一类别（如两张不同招募券、两个不同藏品、两个不同图腾）。玩家 choose 时只选一个，故实现时应从该类别的 item pool 里不放回抽 1..3 个，而不是给多个物品。

### 4.3 概率能从抓包反推吗

能反推“类别出现率”，不能反推“官方权重”。74 个初始样本的观测频率（B 级，样本误差约 ±10%）：

- r4：GOLD/TICKET/FRAGMENT 100%，RELIC 48%；FRAGMENT 组数均值 2.83。
- r2：GOLD/TICKET 100%，RELIC 45%（组数均值 0.59），DICE 18%，HP 18%，TREASURE 14%，KEY 5%。
- r3：GOLD/TICKET 100%，TOTEM 61%，RELIC 43%（组数均值 0.54），VISION 21%，HP 14%。
- 组内具体 item 的选择频率样本更少（r4 156 组中大量单候选），不足以反推每个 fragment/relic 的权重。

roguelike_topic_table 内没有奖励组/权重表：stages 只有 boxProb、capsuleProb、vutresProb；gameConst 只有金币/宝箱/陷阱/物品 id；itemDropTagDict 只是“无主的财富/密文遗赠/调查嘉奖”等 UI 标签，不能当权重。因此：

- 结构/类别池：A，可从内容包 items/relics/recruitTickets/totems 取池。
- 类别出现率：B，用抓包频率。
- 具体 item 权重/稀有度过滤：C，未证实。

## 5. 金币数量

基础金币组 count 分布（每场只统计基础金币组）：

| 主题 | 1 | 2 | 3 | 4 | 5 | 6 | 8 | 均值 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| rogue_2 | 1 | 7 | 6 | 1 | 3 | 3 | 1 | 3.55 |
| rogue_3 | 0 | 15 | 8 | 4 | 1 | 0 | 0 | 2.68 |
| rogue_4 | 6 | 11 | 4 | 0 | 1 | 0 | 1 | 2.30 |

按节点类型（基础金币，均值/范围）：

- r4：普通 1.54（1..2）、精英 2.40（2..3）、boss 6.50（5..8）、宝箱 2、duel 3。
- r2：普通 2.92（2..6）、精英 4.43（3..8）、boss 5.50（5..6）、宝箱 1。
- r3：普通 2.25（2..3）、精英 3.50（3..4）、boss 5、事件 4。

exDrop 额外金币（出现时）：r4 2/4/5/7/15（10 组，均值 6.10）；r2 2/4；r3 2/4/6。

结论（B/C）：

- 金币数量与节点类型强相关，尤其 boss/duel 的固定较高；普通/精英内部仍有 1..6 的波动，不能只按 zone 线性化。
- 全样本金币~击杀相关性弱（r4 0.306、r2 0.266、r3 0.516），金币~组数也弱；没有可靠公式。
- 可落地做法：按“主题 + 节点类型”给一个基础范围（如 r4 普通 1..2、精英 2..3、boss 5..8），在范围内均匀/按观测频率采样；exDrop 金币单独按 2..5 采样。标为拟合。

## 6. show 的 1..14 语义

74 个初始快照的 show 分布：

| show | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 场数 | 15 | 17 | 9 | 9 | 7 | 7 | 4 | 0 | 0 | 2 | 1 | 1 | 1 | 1 |

事实（A/B）：

- 同一场固定；不同场可不同。
- 与总组数无映射（show2 对应 n5/6/7/8/9；show4 对应 n5/6/8/9）。
- 与主题/zone 有相关：r4 zone1000 的 show 为 {2:4,3:2,4:2}，zone1001 为 {2:2,3:1,4:4,6:1}，zone1002 {1:1,2:1}，zone1003 {3:1}，zone1004 {1:1,2:1}，zone1005 {1:1,4:1}；r2/r3 各 zone 也不同。
- 客户端 C# 在 Torappu.UI.Roguelike 全树 grep .show 无命中；RoguelikeRewardViewModel.cs:8-50 无 show 字段；BattleRewardContent.show 只有定义。说明它不是 C# 逻辑字段，很可能是 Lua UI 的展示 token（例如动画/背景编号）。
- 抓包看不出它影响奖励内容；同一场 show 与实际 items/组数无稳定关系。

结论（C）：语义未证实。实现建议固定 "2"（参考实现也固定 "2"），或按 zone 从观测分布随机；不要把它用于任何业务判断。若后续要考虑 UI 观感，可先用 "2" 保证非空字符串。

## 7. exDrop 与 extraBattleInfo 的关系

### 7.1 抓包事实

- 每场 exDrop 组数 0..3：r4 平均 1.48，r2 0.18，r3 0.29。
- r2/r3 的 exDrop 组全部是金币组，且位置固定在 index 1（基础金币之后、其它基础组之前）。
- r4 的 exDrop 组类别：FRAGMENT 23 组（其中 fragment_I_1 22 组、fragment_D_20 1 组）、GOLD 10 组、RELIC 1 组。位置：额外金币在 index 1；额外碎片/藏品大多在数组尾部（index 4..8），但会与基础组交错。
- exDrop 组也带 index，和基础组一起参与 choose；index 连续、无重复。

### 7.2 与 extraBattleInfo 的相关性（B/WEAK）

raw 解密战报的 battleData.stats.extraBattleInfo 是“事件计数”字典，样例：

    {
      "KILL_COUNT,char_1021_kroos2": 18,
      "KILL_COUNT,trap_758_skzmbx": 1,
      "SIMPLE,enemy_2069_skzbox,rogue_thief_reach_exit": 1,
      "SIMPLE,trap_760_skztzs,killed": 1
    }

r4 23 场中，trap_760_skztzs 的 "SIMPLE,trap_760_skztzs,killed" 次数常与 exDrop 数相等或接近：08-25 1/1、08-28 1/1、08-52 2/3、08-55 2/2、09-35 1/3、09-40 3/3、10-05 2/2。normBox（trap_757_skzbox）、rareBox（trap_759_skzwyx）、badBox（trap_758_skzmbx）也各贡献额外组，但不完全等式：09-14 rareBox 1 次得 ex2；09-48 无 box 记录得 ex2；e_4_4 无 trap760 记录得 ex2。说明 exDrop 由宝箱/特殊陷阱/部分关卡额外掉落共同决定，单靠某一个计数不能完全解释。

可落地的近似（WEAK）：

- 从 extraBattleInfo 取 r4 的四个计数：SIMPLE,trap_760_skztzs,killed；KILL_COUNT,trap_757_skzbox；KILL_COUNT,trap_759_skzwyx；KILL_COUNT,trap_758_skzmbx。按“每个计数产生 1 个 exDrop 组、总数 cap 3”生成。
- 额外组类别权重用观测：r4 FRAGMENT 23/34、GOLD 10/34、RELIC 1/34；FRAGMENT 再以 I_1 为主（22/23）。
- r2/r3 只要计数>0 就给 exDrop 金币组（观测全部是金币），位置 index 1。
- 没有 extraBattleInfo 的扁平快照不支持精确触发，切片探针要用 raw 战报或构造 payload。

### 7.3 exDropSrc

74 个初始响应里 exDropSrc 字段 0 命中；客户端字段是 string，枚举 RogueLikeRewardItemExDropSrc 定义在 D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/Torappu.UI.Roguelike/RoguelikeRewardItemExDropSrc.cs:6-27（None/TOTEM_EXTRA/LEVEL_UP_EXTRA/COPPER_EXTRA/EVIL_TEMPLE_EXTRA/TREASURE_MAP_EXTRA/LOOP_CHIP_EXTRA/STEP_EXTRA/GREED_EXTRA/GOLDEN_AGE_EXTRA）。官方不带该字段仍正常显示，说明实现可省略。不要为了填 exDropSrc 去猜枚举，填错反而可能触发客户端 Enum.Parse 异常（反编译体 RoguelikeRewardStateBean.cs:402-408 的解析分支被混淆，不能确定空值保护）。

### 7.4 与当前 BattleOutcome 的缺口

当前 BattleOutcome（crates/dtnext-rules/src/rlv2.rs:694-711）只有 complete_state、kill_cnt、interrupt、give_up；battle_finish_with_data（:1650-1675）虽然解密出了完整 report，但没有把 extraBattleInfo、missedEnemiesCnt、hp/shield 变化带进去。battle_finish 在 WAL 重放时只拿到 outcome，因此：

- 如果 S 级实现只用 complete_state/kill，可以不改 outcome；
- 如果要按 extraBattleInfo 生成 exDrop、按 hp 变化算 isPerfect/earn.hp/shield，必须扩 BattleOutcome（或在 WAL payload 里存生成结果），否则 live 与重放不一致。这是切片 178 必须先决定的设计点。

## 8. earn 口径

### 8.1 抓包对拍（23 条 raw）

关键样本：

| 时间 | 关卡 | completeState | kill/miss | earn.damage | earn.hp | earn.shield | isPerfect | earn.exp |
|---|---|---:|---|---:|---:|---:|---:|---:|
| 08-25 | ro4_n_1_1 | 2 | 20/3 | 0 | 0 | -1 | 1 | 13 |
| 08-28 | ro4_n_1_3 | 3 | 18/0 | 0 | 0 | 0 | 1 | 13 |
| 08-37 | ro4_n_2_7 | 3 | 15/0 | 0 | 0 | 0 | 1 | 15 |
| 08-47 | ro4_e_1_5 | 2 | 27/4 | 2 | -2 | -2 | 0 | 15 |
| 09-07 | ro4_n_1_4 | 2 | 17/1 | 0 | 0 | -1 | 1 | 13 |
| 10-05 | ro4_b_5 | 2 | 65/3 | 0 | 0 | -3 | 1 | 95 |

r2/r3 同形：r2 e_1_3 earn.damage=3、hp=-3、shield=0；r3 n_5_2 earn.damage=1、hp=-1、shield=-5；其余 _2 级样本 damage=0。

### 8.2 damage / hp / shield（A）

23 份 raw 逐条对拍：

- earn.damage = 本场损失的目标生命点数（正数）；earn.hp = -damage（有生命损失时为负，否则 0）。
- earn.shield = 本场护盾变化（0 或负数，如 -1/-2/-3/-5）；护盾损失不一定伴随生命损失（08-25 damage0、shield-1）。
- 二者与 battleData.stats 的 totalDamage/totalHeal/leftHp 不是同一口径；不能从 stats 公式推导，必须从战前/战后 property 的 hp/shield 差值或战报 finalHp 读取。
- 成功/失败：失败时是否还有 earn 未采样；当前实现只对胜利生成 BATTLE_REWARD。

### 8.3 isPerfect（A/B）

23 份 r4 raw 全部满足：isPerfect = (earn.damage == 0)，即本场没有损失目标生命。反例：

- 08-25 completeState=2、miss=3、damage=0 → isPerfect=1；说明 isPerfect 不是“无漏怪”，也不是 completeState==3。
- 08-47 completeState=2、miss=4、damage=2 → isPerfect=0。
- duel 两场 completeState=3、miss=12、damage=0 → isPerfect=1；duel 的 miss 计数不代表生命损失。
- 因此当前 BattleOutcome::perfect() 用 complete_state==3 来判断 isPerfect 是错的；completeState==3 只表示没有漏怪（普通/精英/boss；duel 特殊），不能用来算 isPerfect。isPerfect 应改为 damage==0（或 hp 未下降）。

### 8.4 exp（B/C）

观测值（earn.exp，单位）：

| 主题 | 普通 | 精英 | boss | 其它 |
|---|---|---|---|---|
| rogue_1 | z1 12 | - | - | - |
| rogue_2 | z1 14、z2 17、z3 20、z4 23、z5 29 | z1 17、z2 26、z3 35、z4 43、z5 52 | z3 46、z7 73 | t z2 4（异常样本，miss1，疑似非正常战斗） |
| rogue_3 | z1 13、z2 16、z3 19、z4 22、z5 27 | z1 16、z3 33、z4 41、z9 33 | z3 44 | ev z2 22 |
| rogue_4 | z1 13、z2 15 | z1 15、z2 23、z3 33、z4 47 | b2 51、b5 95 | t5 39、duel2 25、duel3 42 |

规律（B）：

- 同一关卡不同场次 exp 固定（例如 ro4_n_1_2 两场都是 13；ro4_n_2_7 两场都是 15；ro4_e_1_3 15；ro4_e_4_4 47），与击杀数、剩余生命、isPerfect 无明显关系。
- exp 更像“关卡基础经验 + 胜利固定 3”：r4 z1 普通 10+3=13、z2 普通 12+3=15、z1 精英 12+3=15、z2 精英 20+3=23、z3 精英 30+3=33、z4 精英 44+3=47、b2 48+3=51、b5 92+3=95、t5 36+3=39、duel 22+3/39+3=25/42。r2/r3 同样可用“基础+3”解释（r2 z1 普通 11+3=14、精英 14+3=17；r3 z1 普通 10+3=13、精英 13+3=16）。
- “+3 是完美作战加成”这一说法未被证实：同一关卡的 perfect/non-perfect 对照不足；r4 e_1_5 的 isPerfect=0 仍是 exp15，说明至少不是“isPerfect 才加 3”。更可能是“胜利 +3”。建议实现按“关卡基础经验 + 3（胜利）”处理，不要用 isPerfect 门控。
- 关卡基础经验没有在内容包 stages/gameConst 中找到字段；当前实现 apply_battle_exp（crates/dtnext-rules/src/rlv2.rs:1816-1884）用“下一级所需经验 + 3”，只在 level2（下一级需求 10）碰巧对上。08-37 已到 level3，下一级需求 24，当前公式会给 27，实测是 15；所以现有 exp 实现已经错了，切片 178/后续必须改成按关卡基础经验表或按主题/zone/类型的拟合表。
- 内容包能提供的是 detailConst.playerLevelTable（升级所需经验、populationUp/squadCapacityUp/maxHpUp），不能提供每关基础 exp。建议在 dtnext-rules 里加一张关卡基础经验表（r2/r3/r4 普通/精英/boss/特殊），来源标注为抓包拟合（B）。

### 8.5 升级增量（A/B）

earn.populationMax/squadCapacity/maxHpUp 是本次升级实际带来的上限增量，来自 detailConst.playerLevelTable 对应等级行：

- 08-37：level2→3，earn.populationMax=4、maxHpUp=1，对应 level3 行 populationUp=4、maxHpUp=1。
- 08-28：level2，exp3→16，尚未升级，populationMax=0；earn.exp=13 包含跨过 level2 阈值 10 的部分，但未到 level3 的 24。
- 升级循环：exp 累加后按 playerLevelTable 逐级扣减，earn 只报“本次实际增加的上限”，不是达到等级的全量。
- 当前 apply_battle_exp 的升级循环逻辑本身可用，问题只在“本场获得 exp”的基数。

## 9. S/M/L 实现建议

### S（推荐先做，约 1 个切片，150..250 行）

目标：让玩家看到非空、结构合法的奖励，不再出现 rewards: []；接受概率/数值为拟合，不追求逐场复刻。

改动点：

1. crates/dtnext-rules/src/rlv2.rs:1756-1773 的胜利非终战分支：
   - 先算 earn：exp 基数改为“关卡基础经验表 + 3”；hp/shield/damage 从战前/战后 property 差值计算（若 S 不改 BattleOutcome，至少 damage/hp/shield 可先填 0，但 exp 必须修，否则更明显的错误）。
   - 生成 rewards：
     a. index0 基础金币：count 按主题+节点类型范围采样（r4 普通 1..2、精英 2..3、boss 5..8；r2 普通 2..4、精英 3..5、boss 5..6；r3 普通 2..3、精英 3..4、boss 5）。
     b. 基础组数：按主题+节点类型从经验分布采样（r4 普通 4..7、精英 5..6；r2 普通 2..4、精英 3..5；r3 普通 2..5、精英 4..5），再按类别概率填充。
     c. 类别：r4 必含 FRAGMENT 1..4 组、RELIC 约 50%；r2 可选 RELIC 约 45%、DICE/HP 各约 18%、TREASURE 14%、KEY 5%；r3 TOTEM 61%、RELIC 43%、VISION 21%、HP 14%。
     d. TICKET 组：从内容包 recruitTickets 池随机 1 个（或 1..3 个候选），按类别概率。
     e. exDrop：S 级可先用随机 0..2 组（r4）或按 BattleOutcome 中新增的 extra 计数；额外金币放 index1，其余放尾部。
     f. show 固定 "2"；state 0；isPerfect 按 damage==0 填 0/1；index 从 0 连续。
   - 用现有 SeededRng（crates/dtnext-rules/src/rlv2.rs 已有 rng_below/rng_chance）保证单场可复现；若没有 run seed，至少用固定 seed + event_index 保证重放一致。
2. 选择物品池：复用现有 item_pool（crates/dtnext-rules/src/rlv2.rs:1618 附近有 take_shop_item 的池函数）或新增按主题的 item pool；不要写死大量 id。内容包 items/relics/recruitTickets/totems 均可读。
3. choose/finish 不改；只要生成的 index/sub/items 合法，现有 choose 即可发奖。
4. 探针：tmp 下新增脚本，覆盖 victory normal/elite/boss/duel、失败、终战、choose 每个组、finish、重复 choose、WAL 重放。断言：rewards 非空；每组 index 连续、items 非空、sub 从 0 连续；choose 后 done=1 且物品入账；finish 后 pending 清除；无 panic；delta 形状不变。
5. 代码注释必须标 WEAK：组数分布/金币范围/类别概率来自 74 份抓包拟合，非官方配置。

S 的边界：不保证 exDrop 与 extraBattleInfo 精确对应；不保证 show 语义；不保证 exp 的关卡基础经验表覆盖全部关卡；上述都标 WEAK，并在 NOTES 列出。

### M（2..3 个切片，约 400..600 行）

目标：把 S 的拟合参数抽成可维护的数据表，并把 live/重放一致性做对。

1. 扩 BattleOutcome：新增 missed、hp_delta、shield_delta、extra_battle_info（或直接存 Rlv2BattleReport 的所需字段），由 battle_finish_with_data 从解密 report 填充；WAL OP 的 payload 同步扩展，保证重放拿到相同输入。若不想扩 outcome，则在 battle_finish 生成后把 rewards 摘要写入 WAL payload，重放直接用，不再随机生成。
2. 新增 reward profile 数据文件（放 crates/dtnext-rules 或 data/，不要改内容包）：按 theme + stageType 记录基础组数分布、类别出现率、金币范围、exDrop 权重、item 池筛选规则；从 tmp/rbrg/rewards.json 生成/校对。
3. exDrop 精确化：按 §7.2 的四个计数生成，cap 3；r2/r3 金币、r4 碎片/金币/藏品权重；用 raw 战报做 23 条回放对拍。
4. isPerfect/earn 修复：damage/hp/shield 从 property 差值算，isPerfect=damage==0；exp 用关卡基础经验表；populationMax 等继续走 playerLevelTable。
5. 分布验证：用固定 seed 生成 500..1000 场，比较组数/类别/金币/候选数分布与 74 份抓包的直方图；允许 ±5..10% 偏差，写进探针输出。
6. 探针增加 WAL kill -9 重启、多次 sync/replay 一致性、无 extraBattleInfo 的兜底路径。

M 的风险：r2/r3 的 isPerfect/earn 字段在扁平快照缺失，只能用 raw 23 条（且全是 r4）做对拍；r2/r3 的 exp/damage 口径只能靠少量样本，标 B/WEAK。

### L（不建议现在做）

精确复刻需要官方服务端奖励配置/权重，本切片检索范围内没有；74 个样本不足以拟合精确公式。要提高到“逐场同分布”需要：
- 同一关卡多场、不同 seed 的抓包（至少数百场），才能反推组数/类别/金币权重；
- 官方 Lua UI 源或运行期 hook，才能确定 show/exDropSrc 的真实语义；
- 官方服务端逻辑不可得。

因此 L 级（逐场完全一致）当前不可达；S/M 级已能消除“空奖励”玩家可见 bug，且结构接近官方。

## 10. 验证清单（给后续切片）

1. 真实档 r4 普通胜利：battleFinish 响应 rewards 非空；index 0 是 rogue_4_gold；至少 1 个 TICKET；show 非空；isPerfect 与 damage 一致。
2. r4 精英/ boss / duel：组数/金币范围落在 §3/§5 的观测区间；boss 金币 5..8。
3. r2/r3 普通/精英：类别出现包含 GOLD/TICKET，可选类别符合主题；exDrop 金币在 index1。
4. 失败/终战：不生成 BATTLE_REWARD（现有 GAME_SETTLE 分支不变）。
5. choose：逐组逐 sub 选，done 置 1、物品入账、重复 choose no-op；组内多候选时 sub 精确匹配。
6. finish：pending 清空、state=WAIT_MOVE、迷雾刷新不变。
7. extraBattleInfo 路径：构造 trap_760/box 计数，exDrop 组数与 cap 符合预期；无 extra 字段时兜底 0。
8. WAL：kill -9 后重放，rewards 与 live 一致（同 seed/同 payload）；不得重复发奖。
9. 契约：无新端点，contract -Check 仍 310/348/309/348。
10. 质量门：cargo build --workspace --all-targets 0 warning；无 #[cfg(test)]/tests；stderr 空。

## 11. 未证实/风险

- 74 个初始样本来自 2025-01-20 单日抓包，不能保证覆盖当前版本；r2/r3 只有扁平快照，没有解密战报，earn/exDrop 的精确对拍主要依赖 r4 23 条。
- 组数/类别/金币的“概率”是观测频率，不是官方权重；样本误差约 ±10%，且同一 stage 多场仍波动。
- show 1..14 的语义未证实；C# 不消费，不等于 Lua UI 不消费；固定 "2" 是观感折中。
- exDrop 与 trap/box 的映射是相关性，不是因果；09-14、09-48、e_4_4 有反例。
- exDropSrc 官方抓包缺失；不要凭枚举猜值，避免客户端解析异常。
- completeState 的精确枚举（2/3）与 isPerfect 已能区分，但 duel/失败/特殊节点样本少；失败时 BATTLE_REWARD 不生成，暂无失败样本。
- roguelike_topic_table 内没有奖励权重表；若后续发现官方配置在其它 excel（本切片未逐一排除全部 126 表），需重新评估。
- 当前 apply_battle_exp 的 exp 公式错误会影响所有已生成的 earn；切片 178 若只补 rewards，玩家仍会看到经验不对。建议同一切片修 exp 或明确拆到下一片。

## 12. 附录：数据与代码索引

抓包：

- 原始响应：D:/develop/DoctorateTs/reference/tmp/rlv2/battleFinish（27）
- 原始请求：D:/develop/DoctorateTs/reference/tmp/request_rlv2/battleFinish（27）
- 扁平 battleFinish：D:/develop/DoctorateTs/reference/tmp/rlv2_battleFinish*.json（113）
- choose：D:/develop/DoctorateTs/reference/tmp/rlv2/chooseBattleReward（156 响应）、扁平 373
- finish：D:/develop/DoctorateTs/reference/tmp/rlv2/finishBattleReward（23 响应）、扁平 103
- 登录时间/同步：D:/develop/DoctorateTs/reference/tmp/account/syncData/2025-01-20T08-19-53-587Z.json
- 解密算法：D:/develop/DoctorateTs/app/core/utils/crypt.ts:27-57

内容包：

- D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json
- details[theme].stages（boxProb/capsuleProb/vutresProb/isBoss/isElite）
- details[theme].gameConst（goldItemId/normBoxTrapId/rareBoxTrapId/badBoxTrapId/goldChestTrapId/itemDropTagDict）
- details[theme].detailConst.playerLevelTable（升级经验/上限增量）
- details[theme].items/relics/recruitTickets/totems（候选池）

客户端：

- Torappu/RoguelikeReward.cs:7-27
- Torappu/PlayerRoguelikePendingEvent.cs:12-39
- Torappu/RoguelikeStageEarn.cs:6-30
- Torappu.UI.Roguelike/RoguelikeRewardItemExDropSrc.cs:6-27
- Torappu.UI.Roguelike/RoguelikeRewardStateBean.cs:390-435

本仓代码：

- crates/dtnext-rules/src/rlv2.rs:1650-1675 battle_finish_with_data
- crates/dtnext-rules/src/rlv2.rs:1683-1808 battle_finish（空 rewards 在 :1764-1773）
- crates/dtnext-rules/src/rlv2.rs:694-711 BattleOutcome
- crates/dtnext-rules/src/rlv2.rs:1816-1884 apply_battle_exp
- crates/dtnext-rules/src/rlv2.rs:4491-4590 choose_battle_reward
- crates/dtnext-rules/src/rlv2.rs:4597-4630 finish_battle_reward

本报告使用的辅助数据（只读/临时）：

- tmp/rbrg/rewards.json：418 快照、417 唯一、74 初始
- tmp/rbrg/pairs.json：74 初始与请求 metadata 的配对
- tmp/rbrg/rawjoin.json：23 条 raw 解密战报与奖励、extraBattleInfo
- tmp/rbrg/sample_battlelog.json：首个 battleLog 解压后的战报
