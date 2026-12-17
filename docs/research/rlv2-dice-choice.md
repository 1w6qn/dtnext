# rlv2 diceChoice 取证：wire、pending 形状、choice 语义与内容包映射

> 范围：明日方舟 2.7.71 客户端 + 官方抓包（`D:/develop/DoctorateTs/reference/tmp`）+ 内容包 `roguelike_topic_table`（导出 JSON 与项目内 `.fbo` 同源）。
> 本文件只调研 `/rlv2/diceChoice`，不新增/修改产品代码。

> **实施状态（第一百八十六切片，提交 36a44e3）**：S 阶段已落地——新增 `POST /rlv2/diceChoice`（LEAVE/REROLL），LEAVE 应用 mutation/reward 并按事件 index 移除头部 DICE，REROLL 扣 `module.dice.count`、按 `DicePointMax` 档位重投、`rerollCount-1`，面数读 `Dice.DiceFaceCount`，种子 `seed(now,theme,"dice-reroll|index|history_len|group")`；WAL op=229，契约 326 endpoints/322 covered，探针 `tmp/s187/probe.mjs` 109/0。未落地（M 阶段）：`dice_event_content` 生成器仍占位（全事件随机/固定 6 面/不选组）、REROLL 不重生成 mutation/reward/virtue、组特异效果（group9 金币/group5 商店/VIRTUE）。
证据等级：**A**=客户端反编译类或内容包字段直读；**B**=官方抓包直接观测或与内容包规则 100% 对拍；**C**=参考实现/推断/未验证。

## 0. 结论速览

| 问题 | 结论 | 等级 |
|---|---|---|
| 请求 wire | `RoguelikeDiceChoiceRequest { Choice choice }`，`Choice` 为字符串枚举 **REROLL / LEAVE**；请求体就是 `{"choice":"LEAVE"}` | A |
| 响应 wire | `RoguelikeDiceChoiceResponse : PlayerDeltaResponse`，无额外字段；客户端只认 `playerDataDelta` + 继承的 `pushMessage` | A |
| LEAVE | 结算 `result` 的附带效果（mutation / reward / virtue），从 `player.pending` 移除当前 DICE；剩余 pending 非空则 `state=PENDING`，否则 `WAIT_MOVE` | A/B |
| REROLL | 仅当 `rerollCount>0` 且 `module.dice.count>0`；消耗 1 个投掷次数；旧 `result` 进 `_history`；**pending index 不变**；`rerollCount-1`；不结算旧结果、不关 pending | A/B |
| 重投代价 | `module.dice.count` 从 3 → 2（同一 DICE，抓包 476→494）；即 1 点投掷次数 | B |
| 事件档位 | 组内按 `dicePointMax` **升序**，取第一个 `diceRoll <= dicePointMax` 的事件；19/19 份 DICE pending 全部命中 | B |
| 投点面数 | `module.dice.id → Dice.DiceFaceCount`（6/8/12）；抓包全部为 6 面，8/12 面未验证 | A/C |
| 事件→结果映射 | 事件只给 `ShowType/DiceResultClass/DicePointMax/ResultDesc/DiceEndingDesc`；**没有** `diceEventId→mutation id/reward item` 的字段 | A |
| mutation 结算 | LEAVE 时写 `troop.chars[instId].charBuff`；两条抓包分别 1 人/2 人；内容包 `DiceEndingDesc` 明说“两名干员”的是 VERYBAD(class 0) | A/B |
| 当前仓库 | `/rlv2/diceChoice` 未实现；`dice_event_content` 是占位随机生成，组/事件/面数/reroll 都不对 | A |

## 1. 证据来源

### 1.1 客户端反编译（A）

根目录 `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/`：

- `Torappu/RoguelikeDiceChoiceRequest.cs:8-29`：`Choice { REROLL, LEAVE }`，字段 `public Choice choice`，无 `JsonProperty`；枚举用 `StringEnumConverter`，所以 wire 是字符串。
- `Torappu/RoguelikeDiceChoiceResponse.cs:6-12`：`class RoguelikeDiceChoiceResponse : PlayerDeltaResponse`，无额外字段。
- `Torappu/PlayerRoguelikePendingEvent.cs:1123-1131`：pending 顶层 `index:string` / `type:PlayerRoguelikePlayerEventType` / `content:Content`。
- `Torappu/PlayerRoguelikePendingEvent.cs:460-520`：`Dice { Result result; int rerollCount; }`；`Result { string diceEventId; int diceRoll; MutationResult mutation; string[] virtue; }`；`MutationResult { string id; string[] chars; }`。
- `Torappu/RoguelikeDiceModuleData.cs:6-27`：`dice` / `diceEvents` / `diceChoices` / `diceRuleGroups` / `dicePredefines` 五个字典/列表。
- `Torappu/RoguelikeDiceRuleData.cs:6-46`：`dicePointMax:int`、`diceResultClass:DiceResultClass`、`diceGroupId`、`diceEventId`、`resultDesc`、`showType:DiceResultShowType`、`canReroll:bool`、`diceEndingScene`、`diceEndingDesc`、`sound`。
- `Torappu/RoguelikeDiceRuleGroupData.cs:6-14`：`ruleGroupId`、`minGoodNum:int`。
- `Torappu/DiceResultClass.cs:9-22`：VERYBAD=0, BAD=1, NORMAL=2, GOOD=3, GREAT=4, BEST=GREAT（别名）。
- `Torappu/DiceResultShowType.cs:9-16`：RAW_TEXT=0, MUTATION=1, VIRTUE=2。
- `Torappu.UI.Roguelike/RoguelikeDiceViewModel.cs:351-431`：`LoadResult()` 读取 pending[0] 的 DICE、`dicePoints = result.diceRoll`；`canRerollCnt` 只在 `pending.content.dice.rerollCount > 0 && module.dice.count > 0` 时非 0。
- `Torappu.UI.Roguelike/RoguelikeDicePage.cs:250-308`：`_EventOnComplete()` 在 pending[0] 是 DICE 时发 `Choice.LEAVE`；`_EventOnReroll()` 仅当 `canRerollCnt > 0` 才发 `Choice.REROLL`；`_ReqChoice` 反编译失败。
- `Torappu.UI.Roguelike.RL02/RL02ChoiceDiceDecoView.cs:49-120`：用 `choiceData` + `module.dice.id` 取 `diceFaceNum` 与 `minGoodNum` 做选项预览。

### 1.2 内容包（A）

内容包：`D:/develop/DoctorateNext/data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`（项目运行时 `.fbo`）。本文数值取自同源导出 `D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`，字段名以项目 `schema.json` 的 PascalCase 为准（如 `SanRanges` / `DiceGroupId` / `DiceFaceCount`）。

关键路径：`modules.rogue_2.dice`（**只有 rogue_2 有 dice 模块**，其余主题为 null）：

- `dice`：10 条，`DiceId / DiceFaceCount / IsUpgradeDice / UpgradeDiceId / BattleDiceId`。
- `diceEvents`：42 条（Eve1-11、Eve18-48）。
- `diceChoices`：23 条，`choiceId → diceGroupId`。
- `diceRuleGroups`：19 条，`ruleGroupId / minGoodNum`（groups 6/7/10 不存在）。
- `dicePredefines`：40 条，`ModeId / ModeGrade / PredefinedId / InitialDiceCount`；抓包里三档模式的初始计数都是 1，但实际 createGame 给 3，说明还有科技树/难度加成，另属 createGame 切片。
- `modules.rogue_2.sanCheck.sanRanges`：4 条，字段 `SanMax / DiceGroupId / Description / SanDungeonEffect / SanEffectRank / SanEndingDesc`。

### 1.3 官方抓包（B）

目录 `D:/develop/DoctorateTs/reference/tmp`，与 diceChoice 相关共 39 个文件：

- 19 个 `rlv2_diceChoicerequest{N}.json`（请求体）+ 19 个 `rlv2_diceChoice_response{N-1}.json`（响应），另有 `rlv2_diceChoice.json` 基础快照。请求/响应编号相差 1（response494 ↔ request495，response496 ↔ request497）。
- 19 个请求中 18 个 `{"choice":"LEAVE"}`，只有 request495 是 `{"choice":"REROLL"}`。
- 19 个 DICE pending 分布在 `rlv2_leaveShop_response180/364`、`rlv2_refreshShop_response166/358`、`rlv2_selectChoice_response238/242/254/338/420/424/500/574/578/610/616`、`rlv2_chooseBattleReward_response302/324`、`rlv2_finishBattleReward_response492`。
- 两局：response92 的 createGame 请求是 `NORMAL / modeGrade=15`（san=70）；response268 是 `CHALLENGE / rogue_2_challenge_07`（san=100）。这影响 sanCheck 选组，见 `4.1。

### 1.4 参考实现（仅线索，C）

- TS：`D:/develop/DoctorateTs/app/game/modules/roguelike/dice-flow.ts:65-153`（beginDiceChoice/diceChoice）、`:192-230`（rollDice）、`:308-358`（applyDiceResult）；`node-scenes.ts:793-936`（Rogue2DiceEvent、奖励表）、`:944-956`（rollRogue2MutationIds）；`buff.ts:45-74`（gainMutation：每名干员最多一种、从未排异干员里抽）；`modules/dice.ts:284-288`。
- Python：`D:/develop/ref/openbachelors-roguelike/src/openbachelors/bp/bp_rlv2.py:2890-2951`（push_dice_pending）、`:2970-3027`（reroll_dice_pending，注释明确“消耗 1 骰子点、旧 result 进 history、rerollCount-1”）、`:2953-2968`（apply_dice_mutation）。
- Java：`D:/develop/ref/LocalArknights/src/main/java/com/hypergryph/arknights/game/rlv2.java:3036-3153`（pushDiceIfNeeded）、`:4357-4399`（diceChoice）。

参考实现之间互相冲突（尤其 REROLL 是否重投、rerollCount 增减方向），**一律以官方抓包为准**；下文只把参考实现用于“内容包未写明时如何补默认值”的线索。

## 2. Wire 契约

### 2.1 请求

`POST /rlv2/diceChoice`，标准 JSON。

```json
{"choice":"LEAVE"}
```

- `choice` 必填，字符串，枚举：`"REROLL"` / `"LEAVE"`（客户端 `StringEnumConverter`，A）。
- 无其它字段；客户端页面在发 LEAVE 前本地确认 pending[0] 是 DICE（A）。
- REROLL 的本地前置：`canRerollCnt > 0`，而后者由 `rerollCount > 0 && module.dice.count > 0` 决定（A，反编译代码可读性有限，结论来自 ViewModel 的字段组合与抓包一致）。

### 2.2 响应

客户端类只有：

```text
RoguelikeDiceChoiceResponse : PlayerDeltaResponse
  playerDataDelta : PlayerDataDelta      (JsonProperty "playerDataDelta")
  pushMessage     : List<PlayerPushMessage> (JsonProperty "pushMessage", 默认空表)
```

- **不要**按 `ResponseStatus` 或业务 `result` 建响应体：类里没有这些字段。
- 抓包响应顶层确实出现 `"result":1`（如 response494/496），但客户端类不声明、Json.NET 会忽略；本仓库对同类 delta 端点的响应体约定是仅 `playerDataDelta`（例如 `generated.rs:9329-9333` 的 `rlv2_move_to_body`），本项目可按仓库惯例不加 `result`（C：抓包顶层 result 的来源未确认，可能是采集器/SDK 包装）。
- 若本切片需要勋章推送，加 `pushMessage`（A：基类字段）；否则可省略，客户端按空表处理。

### 2.3 当前契约状态

- `crates/dtnext-contract/src/generated.rs:1306`：`ServiceCode { code: "ROGUELIKE_DICE_CHOICE", path: "/rlv2/diceChoice", kind: Exact, refs: 0, implemented: false }`。
- `generated.rs:1692`：`TypeMapping { path: "/rlv2/diceChoice", request: None, response: None, response_base: None, envelope: Plain, confidence: "", request_fields: &[], response_fields: &[] }`。
- `contracts/endpoints.json` 当前**没有** `rlv2/diceChoice` 条目（grep 0 命中），所以既没有 handler，也没有生成体。

### 2.4 失败语义

- 官方没有抓到错误样本；客户端 `_ReqChoice` 反编译失败，未看到错误码消费。
- 本仓库同类 rlv2 端点统一用 HTTP 400 + `{"status":1,"msg":"...","code":"BAD_REQUEST"}`（如 `generated.rs:1825` 的错误体），建议沿用；官方业务 result 码未验证（C）。

## 3. Pending DICE 的完整形状

### 3.1 字段表

`player.pending[]` 中 DICE 元素：

| 路径 | 类型 | 说明 | 等级 |
|---|---|---|---|
| `index` | string | `e_<seq>`；REROLL 后不变；LEAVE 后该元素移除，后续 pending 前移 | B |
| `type` | string | `"DICE"` | A |
| `content.dice.result.diceRoll` | int | 本次点数，1..面数 | A/B |
| `content.dice.result.diceEventId` | string | 事件 id，如 `rogue_2_diceEve_40` | A |
| `content.dice.result.diceRuleGroupId` | string | 规则组 id，如 `rogue_2_dicegroup_19` | A |
| `content.dice.result.mutation` | object? | `{id:string, chars:string[]}`；没有则不出现 | A/B |
| `content.dice.result.reward` | array? | 每项 `{id,type,count}`；没有则不出现 | A/B |
| `content.dice.result.virtue` | string[]? | 客户端类声明；抓包未观测到 | A/C |
| `content.dice.rerollCount` | int | 剩余可重投次数；客户端用 `>0` 判断能否 REROLL | A/B |
| `content.dice._isSancheck` | bool | 服务器内部标记；客户端类不声明（Json.NET 忽略） | A/B/C |
| `content.dice._done` | bool | 抓包 19/19 都是 `false`；客户端类不声明 | B/C |
| `content.dice._history` | array | REROLL 前的旧 `result` 对象；普通 pending 为 `[]`；客户端类不声明 | B/C |

> 重要：`_isSancheck` / `_done` / `_history` **不在客户端 `Dice` 类里**，客户端不消费；它们是服务端写入 wire 的内部状态。客户端只读 `result` 与 `rerollCount`。实现时不要因为它们出现就以为客户端有对应字段。

### 3.2 官方样本

抓包 response492（finishBattleReward 创建）：

```json
{
  "index": "e_57",
  "type": "DICE",
  "content": {
    "dice": {
      "result": {
        "diceRoll": 1,
        "diceEventId": "rogue_2_diceEve_40",
        "diceRuleGroupId": "rogue_2_dicegroup_19"
      },
      "rerollCount": 1,
      "_isSancheck": true,
      "_done": false,
      "_history": []
    }
  }
}
```

REROLL 后的 response494（同一 index `e_57`）：

```json
{
  "index": "e_57",
  "type": "DICE",
  "content": {
    "dice": {
      "result": {
        "diceRoll": 3,
        "diceEventId": "rogue_2_diceEve_40",
        "diceRuleGroupId": "rogue_2_dicegroup_19"
      },
      "rerollCount": 0,
      "_isSancheck": true,
      "_done": false,
      "_history": [
        {"diceRoll":1,"diceEventId":"rogue_2_diceEve_40","diceRuleGroupId":"rogue_2_dicegroup_19"}
      ]
    }
  }
}
```

随后 response496（request497 LEAVE）：`player.state="WAIT_MOVE"`、`player.pending=[]`，无 inventory/troop 变化。

## 4. 内容包映射与选择算法

### 4.1 规则组的选择（三个来源）

内容包中 `diceGroupId` 只出现在三处（全表递归检索 46 处）：`diceEvents` 自身、`sanCheck.sanRanges`、`diceChoices`。没有第四种“按节点/事件 id 查组”的表。

**(a) sanCheck（深入海洋）** — A

`modules.rogue_2.sanCheck.sanRanges` 四条：

| `SanMax` | `DiceGroupId` | 描述（导出 JSON） |
|---|---|---|
| 100 | `rogue_2_dicegroup_1` | `<通明>阴影退避，光芒闪耀。` |
| 99 | `rogue_2_dicegroup_2` | `<摇曳>烛火摇荡，光影同舞。` |
| 49 | `rogue_2_dicegroup_3` | `<暗淡>光点微渺，阴影随行。` |
| 0 | `rogue_2_dicegroup_4` | `<寂灭>再无火焰，再无光明。` |

- 取组规则（推断，B/C）：找“**SanMax <= 当前 san 的最大一条**”。例：san=100→group1；san=70→group2；san=49→group3；san=0→group4。抓包验证：san=65 的 DICE 是 group2；san=0 的 DICE 是 group4（response180/242）。
- 内容包 tip 明说灯火四档：100<通明>、50-99<摇曳>、1-49<暗淡>、0<寂灭>，与“SanMax 下界”读法一致。
- 抓包另见 group19 在 san=100 时出现（response424/492 等），而不走 group1。原因见 `4.1(b)。

**(b) CHALLENGE 模式的 19-22** — B/C

- 第一局（NORMAL，modeGrade=15，san70/0）的 sanCheck DICE 是 group2/group4；第二局（CHALLENGE，`rogue_2_challenge_07`，san100）的 sanCheck DICE 是 group19。
- 内容包结构上 group19-22 是 group1-4 的“深海变体”：皆有 `diceEndingScene=深入海洋`，且：
  - group19 ≈ group1（BEST VIRTUE / GOOD 无效果，均无 BAD）
  - group20 ≈ group2/3（BEST VIRTUE / GOOD / BAD mutation）
  - group21 ≈ group3（BEST VIRTUE / BAD mutation）
  - group22 ≈ group4（BEST VIRTUE / BAD mutation / class0 two-mutation）
- 推断：san 四档 → group1-4；CHALLENGE/深海模式同样四档 → group19-22（offset +18）。证据只有两局各一条样本，**不能区分**是 CHALLENGE 模式还是 `rogue_2_challenge_07` 预设特有；需更多 run 抓包验证（C）。
- 现有仓库已保存 `rlv2.current.game.mode` / `modeGrade` / `predefined`（`crates/dtnext-rules-rlv2/src/rlv2.rs:220-245`），有足够信息在实现时选择 1-4 或 19-22。

**(c) 选项/节点组（diceChoices）** — A/B

`diceChoices` 23 条，`choiceId → groupId`：

- `choice_ro2_wish_1..7` → group8
- `choice_ro2_recruit1_3` → group12
- `choice_ro2_9_1` → group13；`9_3/4/5/6/7/8` → group14；`9_9/10/11` → group15；`9_12` → group16
- `choice_ro2_king_1/king_3` → group17
- `choice_ro2_liar1_1` → group18
- `choice_ro2_bossa1_2` → group11

抓包验证：request421 `choice_ro2_wish_2` 对应 DICE group8（response420）；request575 `choice_ro2_wish_1` 对应 group8（response574）。其余 choice 抓包未覆盖。

**(d) 无映射时的 group19 回退** — C

抓包中由 leaveShop / selectChoice / finishBattleReward 创建的 DICE 多次是 group19（response180 是 group2 例外，因为那次 san 只有 65；response424/492/578/610/364 都是 group19），这些来源在内容包里**没有** choice→group 记录。最省事的解释是 group19 是“深入海洋/通用投掷”的默认组；但内容包没有显式默认值，**未证实**。实现建议：有 `diceChoices` 映射就用映射，有 sanCheck 状态就用 sanRanges，否则回退 group19，并标 WEAK。

### 4.2 点数与事件档位

1. **投点面数**：`module.dice.id` 查 `dice` 表的 `DiceFaceCount`；抓包两局 dice id 分别是 `rogue_2_dice_5` 与 `rogue_2_dice_2`，都是 6 面；内容包另有 8/12 面（`rogue_2_dice_4/11/21/31/41/51`）。抓包没有 8/12 面样本，**面数读取逻辑为 A，8/12 面行为为 C**。
2. **事件档位（强）**：把该 `diceGroupId` 下的事件按 `DicePointMax` **升序**排序，取第一个满足 `diceRoll <= DicePointMax` 的事件。19/19 份 DICE pending 全部符合，包括：
   - group2：roll3 → Eve4(max3 BAD)；group4：roll3 → Eve8(max5 VERYBAD)
   - group5：roll6 → Eve10(max6 GOOD)、roll2 → Eve11(max4 NORMAL)
   - group8：roll2/3/4 → Eve19(max5 GOOD)
   - group9：roll1/2 → Eve22(max4 BAD)
   - group11：roll2 → Eve23(max12 GOOD)
   - group18：roll2 → Eve38(max5 NORMAL)
   - group19：roll1/3/4/5 → Eve40(max5 GOOD)
3. **minGoodNum 不参与选事件**：它只是“合格线”（`roll >= minGoodNum` 视为 GOOD/通过），用于客户端选项预览与事件自身的 `DiceResultClass` 语义；事件档位由 `DicePointMax` 决定。抓包 group2 roll3 仍选 max3 的 BAD 事件，而 group2 的 minGoodNum=4，说明两者是独立维度。
4. **同组事件顺序唯一**：内容包每组内 `DicePointMax` 不重复；升序算法可稳定复现。

### 4.3 结果效果（ShowType）

| ShowType | 值 | 结算 | 证据 |
|---|---|---|---|
| RAW_TEXT | 0 | 一般无额外效果；部分组按组语义给 `result.reward` 或改下一 pending | A/B |
| MUTATION | 1 | `result.mutation={id,chars}`；LEAVE 时写 `troop.chars[instId].charBuff` | A/B |
| VIRTUE | 2 | `result.virtue`（客户端类声明）；应为获得启示；抓包未观测到 | A/C |

- **mutation 人数**：`DiceEndingDesc` 已写明人数。8 条 MUTATION 事件中，class=0（VERYBAD）的 Eve8/Eve48 文案是“**两名**干员产生了排异反应”；其余是“你的干员产生了排异反应”。抓包：Eve4(BAD) → `chars=["3"]`；Eve8(class0) → `chars=["1","4"]`。→ 人数 = class 0 ? 2 : 1（A/B）。
- **mutation id**：内容包无 `event→mutation` 映射。18 条 `charBuffData`（`rogue_2_mutation_1..18`，buffType=MUTATION），另有 `rogue_2_mutation_19`（EVOLUTION）。抓包两次都是 `rogue_2_mutation_2`，无法判断是随机还是事件决定；参考实现是随机抽 1..18（C）。
- **mutation 目标**：`chars` 是 troop 的 **instId 字符串**（不是 charId），如 `"1"`、`"3"`、`"4"`。参考实现按“尚未有 mutation 的干员”抽（TS `buff.ts:54-74`），抓包 242 的两个目标原本未携带 mutation；未观测到已 mutation 干员被再次赋 mutation（C）。
- **应用时点**：只在 LEAVE。抓包 180 创建 DICE 时 mutation 已在 pending 里，但 troop 未变；182 LEAVE 后 `troop.chars["3"].charBuff=["rogue_2_mutation_2"]`。242→244 同理（两个目标）。REROLL 的旧结果进 history，**不 applying**（唯一 REROLL 样本的旧结果没有 mutation，所以“不 applying”属推断，B/C）。
- **reward**：`result.reward` 是数组，元素形如 `{id:"rogue_2_relic_grace_19",type:"ITEM",count:1}`；LEAVE 时发放。抓包 response238 的 DICE 带该 reward，response240（LEAVE）inventory 新增 `r_17/rogue_2_relic_grace_19`。注意 reward 只在事件结果需要“直接给物品”时出现，并有组特异性。
- **virtue**：客户端 `Result.virtue:string[]` 声明存在，但 19 份 DICE pending 没有 virtue 样本，无法确认字段名/数量/落库位置（C）。

### 4.4 组特异性效果（不在 diceChoice 通用结算内）

- **group9（尝试开启漂流秘匣）BAD**：不写 `result.reward`，而是给**下一个 BATTLE_REWARD pending** 追加一条额外奖励。抓包 302（chooseBattleReward 创建 DICE group9 Eve22）→ 304（LEAVE 后）下一 BATTLE_REWARD `rewards` 多出：
  ```json
  {"index":4,"items":[{"sub":0,"id":"rogue_2_gold","count":2}],"done":0,"additional":1}
  ```
  对应文案“秘匣在命运中逆流而去，只散落下几枚硬币”。若没有下一个 BATTLE_REWARD，行为未验证（C）。
- **group5（诡意行商）**：DICE 由 refreshShop 创建，结果影响商店货品；抓包 LEAVE 后没有 inventory/result.reward 变化（168/170 等未显示直接发物品），具体货品刷新在 refreshShop 已发生，diceChoice 不应重复发。属商店切片（C）。
- **group8（得偿所愿）**：GOOD 直接 `result.reward` 发收藏品（response238）；BAD 无 reward，效果未明。
- **group11/12/13-18**：内容包 `resultDesc`/endingDesc 暗示发收藏品/资源，但抓包没有对应的 `result.reward` 样本；不要按参考实现的表硬编码，留给对应活动/节点切片（C）。

## 5. 当前仓库差距

### 5.1 端点与契约

- `/rlv2/diceChoice` 的 ServiceCode `implemented:false`（`generated.rs:1306`），TypeMapping 为空（`:1692`），`contracts/endpoints.json` 无条目。
- 同族实现模板：`crates/dtnext-shard/src/lib.rs:12461-12482`（`rlv2_select_choice`）、`generated.rs:9335-9341`（`rlv2_select_choice_body`）。diceChoice 只需 `playerDataDelta`，不需要 `items`。
- WAL：新增 handler 必须记一个 OP；参考同族 `OP_RLV2_SELECT_CHOICE` 的 live 写日志 + replay 分支。漏掉会导致 kill -9 后 pending 回滚。

### 5.2 现有 DICE 生成是占位（`crates/dtnext-rules-rlv2/src/rlv2.rs:3875-3934`）

具体问题：

1. `:3909-3912`：从**全部 42 个事件**里随机挑一个事件，再取其组；没有按 `DiceChoices` / `SanCheck` / 来源选组。
2. `:3917`：`roll = 1 + rng_below(6)` 固定 6 面，不读 `DiceFaceCount`。
3. `:3921`：组 id 来自随机事件的 `DiceGroupId`，不是请求来源的组。
4. 调用点 `:4260`：层推进后创建 DICE 时无条件 `sancheck=true, reroll_count=1`，不按当前 san 选组，也不按模式选 19-22。
5. 调用点 `:4291`：WISH 选项创建 DICE 时无条件 `sancheck=false, reroll_count=0`，没有查 `diceChoices[choice]`。
6. `:2974-2981`：`module.dice.id` 初值为空、`san` 固定 100；实际抓包有一局 san=70、另一局 challenge san=100，且 dice id 由 `chooseInitialRelic`/分队效果后续设置（`rlv2.rs:353-374` 的 `set_dice`）。实现面数读取时对空 id 回退 6 面。
7. 没有 `diceChoice` 的规则函数/处理器/contract；当前 DICE pending 虽然能被客户端显示，但 LEAVE 无法提交。

### 5.3 与抓包的对齐优先级

- 必做（否则客户端可点但无响应）：端点 + LEAVE/REROLL。
- 高价值：事件档位算法（19/19 可对拍）+ 面数 + group 选择。
- 后置：mutation id 分布、VIRTUE、group9 追加奖励、group5 商店联动、CHALLENGE 组 19-22 的精确触发。

## 6. 成本与切片边界建议

### 6.1 S（约 1 个切片，净增 180-280 行）

- `contracts/endpoints.json` 增加 `rlv2/diceChoice`：request `RoguelikeDiceChoiceRequest`，response `RoguelikeDiceChoiceResponse`，envelope `delta`，body 一个 `choice:string,required`，response_layout 仅 `playerDataDelta`（+可选 `pushMessage`）；跑 `cargo xtask contract` 重新生成。
- `crates/dtnext-rules-rlv2/src/rlv2.rs`：新增 `dice_choice()`：
  - 找 pending[0] 的 DICE；`LEAVE` 与 `REROLL` 分支；
  - REROLL：校验 `rerollCount>0`、`module.dice.count>0`；`count-1`；旧 result push 到 `_history`；同组重投；同 index；`rerollCount-1`；状态保持 `PENDING`；
  - LEAVE：应用 `result.mutation`（charBuff）与 `result.reward`（复用 `grant_reward_item`）；移除 pending；按剩余 pending 设 `PENDING/WAIT_MOVE`。
- `dtnext-shard`：新增 ShardRequest 分支 + OP + WAL replay 分支；`dtnext-net` 路由解析 `choice` 并转 shard。
- 探针：待处理 DICE 上 LEAVE（无效果/有 mutation/有 reward）、REROLL（count/history/index/rerollCount）、非法 choice/无 DICE 400、kill -9 重放一致。
- 这一版**不改 DICE 生成**：现有占位 DICE 也能被正确处理，但客户端看到的组/事件仍是随机的；适合先打通端点。

### 6.2 M（约 2 个切片，净增 350-500 行）

- 把 `dice_event_content` 改成数据驱动：
  - 入参增加 `group_id` / `face_count` / `is_sancheck` / `reroll_count`；
  - 读 `Dice` 面数、按组过滤 `DiceEvents`、升序 `DicePointMax` 选择；
  - 层推进时按 `module.san.sanity` + `sanCheck.sanRanges` 选 group1-4（或 CHALLENGE 的 19-22），WISH 按 `diceChoices[choice]` 选 group；
  - `_isSancheck` 初始值、`rerollCount` 初始值（建议先按“canReroll && zone<=4 ? 1 : 0”，标 WEAK）。
- group9 BAD 追加下一 BATTLE_REWARD 的 gold 奖励（抓包 302/304 形状）。
- 探针对拍：简单存档起 DICE → 校验 `diceRuleGroupId` / `diceEventId` 与内容包算法一致；19 份抓包事件档位回放（脱机脚本即可）。

### 6.3 L（约 3+ 个切片，净增 700-1100 行）

- mutation id 分布、每干员唯一、组合 13-18、进化 19 的完整规则；char 候选与已排异过滤；
- VIRTUE 结果落库（squadBuff/virtues）与客户端展示；
- group5/8/11/12-18 的组特异奖励；
- CHALLENGE group19-22 的精确触发条件（需要更多 run 抓包）；
- 官方错误码/边界行为（重复 REROLL、非 DICE pending、DICE 不在头部、断线重连）。

### 6.4 建议

先做 **S**（端点可用、语义正确、有 WAL/探针），紧接着做 **M**（修正 DICE 生成，才能让客户端看到正确组与事件）。**不要**在 S 里顺手改生成算法，否则探针很难区分“handler 错”还是“生成错”；也**不要**先做 L 的 mutation 组合规则，抓包样本不足（只有 2 条 mutation 样本，且都是 mutation_2）。

## 7. 证据等级与未验证项

### 已证实（A/B）

- 请求/响应类、字段、字符串枚举；LEAVE/REROLL 客户端调用路径。
- pending 字段形状；REROLL 同 index、旧 result 进 history、`rerollCount-1`、`module.dice.count-1`；LEAVE 移除 pending 并按剩余 pending 设状态。
- 事件档位算法（19/19 抓包对拍）。
- mutation 在 LEAVE 时写 `charBuff`；人数与 `DiceEndingDesc` 的“两名干员”/class0 对应（2 条抓包）。
- reward 在 LEAVE 时发放（1 条抓包：response238→240）。
- group9 BAD → 下一 BATTLE_REWARD 追加 gold×2（response302→304）。

### 推断/待验证（C）

1. `_isSancheck` 的精确语义：19/19 样本里它恰好等于 `event.canReroll`，但所有 canReroll 样本都落在“深入海洋”组；无法区分“canReroll 镜像”与“深海检查标记”。建议实现为 `is_sancheck = event.canReroll`（或“来源是 sanCheck”），并在 NOTES 标 WEAK。
2. `rerollCount` 初始值：抓包 5 次为 1（zone2/2/3/3/4），3 次为 0（zone5/7），像“zone<=4 且 canReroll 才给 1 次”；但样本少，不能排除难度/预设/relic 影响。建议先按 zone<=4 实现并写风险。
3. CHALLENGE 模式 group19-22 的触发：只有一局 challenge 样本；不能区分 mode==CHALLENGE 还是 challenge_07 特有。
4. mutation id 选择：18 个池是否均匀、是否排除已用、组合 13-18/进化 19 的进入条件未知；抓包只有 mutation_2。
5. VIRTUE：`result.virtue` 的生产者/消费者/落库位置均未抓到；客户端类仅有字段声明。
6. 8/12 面骰：面数读取是 A，但抓包没有 8/12 面投点样本。
7. 官方错误码：无错误抓包；客户端 `_ReqChoice` 反编译失败；按仓库 400 惯例实现。
8. 抓包顶层 `result:1`：客户端类没有该字段；按仓库同类端点只返回 `playerDataDelta`。
