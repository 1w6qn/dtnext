# rlv2 骰子生成侧数据口径（M 阶段调研）

> 范围：明日方舟 2.7.71 客户端 + 官方抓包 `D:/develop/DoctorateTs/reference/tmp` + 内容包 `roguelike_topic_table`（导出 JSON 与项目内 `.fbo` 同源）。
> 本文只回答「DICE pending 怎么生成」：面数、投点、事件档位、规则组选择、rerollCount、_isSancheck、mutation/virtue 落地与 M 阶段实现清单；`/rlv2/diceChoice` 的 wire 与 LEAVE/REROLL 结算已由 `docs/research/rlv2-dice-choice.md` 覆盖，不重复。
> **实施状态（task-146 / M 阶段调研，尚无产品代码改动）**：`dice_event_content` 仍是占位（全事件随机、固定 6 面、不选组、不产生 mutation/virtue）；本文给出可实现的生成口径、改法与风险。
> **实施状态（第一百九十切片，2026-11-13，已落地）**：§6 P0/P1/P5 已全部落地——面数读 `DiceFaceCount`（空回退 6）、档位组按 `DicePointMax` 升序、组来源按灯火 `SanRanges`/CHALLENGE +18/秘匣 g9/WISH `DiceChoices`/REROLL 沿用、`rerollCount` 三条件 + run 级 `dnExt.rlv2.run`、mutation 池 18 条、`createGame` 初始重投 = 1 + `display_dice_point`；探针 `tmp/s191/probe.mjs` 433/0。残余 WEAK：P2 层终点 DICE、P3 商店 g5、P4 outbuff_45、其它 `DiceChoices`、VIRTUE 叠层。
> 证据等级：**A**=客户端反编译类或内容包字段直读；**B**=官方抓包直接观测或与内容包规则 100% 对拍；**C**=参考实现/推断/未验证。

## 0. 结论速览

| 口径 | 结论 | 等级 |
|---|---|---|
| 面数来源 | `module.dice.id → modules.<theme>.dice.dice.<diceId>.DiceFaceCount`（6/8/12）。抓包两局只有 6 面（dice_5/dice_2）；8/12 面无投点样本，但字段必须读，不能硬编码 6 | A/C |
| 投点 | `1..=DiceFaceCount` 均匀；`diceRoll` 由服务端生成 | A/B |
| 事件档位 | 组内按 `DicePointMax` **升序**取第一个 `roll <= DicePointMax` 的事件；19/19 份 DICE pending 全命中 | B |
| 组选择-灯火 | `SanRanges` 里**最小 `SanMax >= san`** 的档位：san=100→g1、50..99→g2、1..49→g3、0→g4 | A/B |
| 组选择-深海 | CHALLENGE 模式灯火档 **+18**（g1→g19、g2→g20、g3→g21、g4→g22）；仅 1 局样本 | C |
| 组选择-商店 | `/rlv2/refreshShop` 掷骰固定 `dicegroup_5` | B |
| 组选择-秘匣 | `/rlv2/chooseBattleReward` 的 `sub=1`（漂流秘匣）掷骰固定 `dicegroup_9` | B |
| 组选择-场景 | `selectChoice` 的 choice id 查 `Dice.DiceChoices[choiceId] → diceGroupId`（得偿所愿/招募/物资堆等 23 条） | A/B |
| 组选择-重掷 | REROLL 不改组：沿用旧 result 的 `diceRuleGroupId` 重投 | B |
| rerollCount 初值 | `isSancheck && 科技树 outbuff_36（自我审视）已解锁 && 本局未用过` → 1，否则 0。文案明确「每场探索限一次」，用后本局后续 DICE 全为 0 | A/B |
| _isSancheck | 服务端内部标记：该 DICE 来自「进入新区域/层末」的灯火检定（不是商店/秘匣/得偿所愿等场景掷骰）。19/19 与来源分类一致 | B |
| 掷骰次数消耗 | 商店刷新、秘匣 `sub=1`、得偿所愿 `choice_ro2_bossa1_2`、REROLL 各消耗 1；灯火检定、得偿所愿普通选项、其它 choice 掷骰 0 | B |
| 初始次数 | `DicePredefines(ModeId,ModeGrade,PredefinedId).InitialDiceCount` + 已解锁 outbuff 的 `display_dice_point` 之和（该账号 1+2=3） | A/B |
| 初始骰子 id | createGame 置空串，`chooseInitialRelic` 授 `rogue_2_band_*`，其 `set_dice` buff 写 `module.dice.id`（band→dice 映射见 §2.2） | A/B |
| mutation 池 | `details.rogue_2.charBuffData.rogue_2_mutation_1..18`；19 号为 EVOLUTION 不参与抽取 | A |
| mutation 人数 | `DiceResultClass = VERYBAD(0)` → 2 名干员；`BAD(1)` → 1 名；同一事件内所有干员共用同一个 mutation id | B/C |
| mutation id 选择 | 每事件随机 1 个（同局两次均为 mutation_2，样本不足以区分「每事件随机」与「本局固定」） | C |
| virtue 池 | `details.rogue_2.squadBuffData.rogue_2_virtue_1..14`（1..7 普通、8..14 强化）；id 选取规则无样本 | A/C |
| 8/12 面 | 数据存在（dice_4=8、dice_41=12、及升级链 _11/_21/_31/_51=8），无投点样本 | C |

## 1. 证据来源与复跑方式

### 1.1 素材

- 客户端反编译：`D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp/`（`Torappu/DiceResultClass.cs`、`Torappu/DiceResultShowType.cs`、`Torappu/RoguelikeDice*.cs`、`Torappu/PlayerRoguelikeV2.cs`）。
- 内容包：运行时 `.fbo` 在 `data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`；本文数值取自同源导出 `D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`（字段名以项目 `schema.json` 的 PascalCase 为准）。
- 官方抓包：`D:/develop/DoctorateTs/reference/tmp`，S1 共 308 份 `rlv2_<route>_response{N}.json`（N 90..706），请求为 `rlv2_<route>request{N+1}.json`；其中含 DICE pending 的响应 19 份（两局：run1 NORMAL/modeGrade 15；run2 CHALLENGE/`rogue_2_challenge_07`）。
- 同账号快照：`account_syncData_response80.json`（ts=1689170587）、`account_syncData.json`（ts=1689162138）。

### 1.2 复算脚本（可复跑）

- 脚本：`tmp/dgen/verify.mjs`（只读，无产品代码改动）。
- 命令：`& "C:/Users/1/.dsh/dsh-runtimes/dsh-primary-runtime/dependencies/node/bin/node.exe" tmp/dgen/verify.mjs`（cwd=`D:/develop/DoctorateNext`）。
- 输出：**110 PASS / 0 FAIL** + 6 条残余不确定项；`DGEN_TABLE=1` 时额外逐行打印 19 份样本（本文 §4 数据来源）。
- 断言构成：样本数 1；事件档位 20；组选择 20；rerollCount 20；掷骰次数消耗 20；投点范围 20；createGame 初始次数/初始骰子 id 4；区域推进负样本 3；同账号快照交叉 2。

## 2. 内容包数据全表

### 2.1 主题分布（A）

- `modules` 下只有 `rogue_2` 带 `Dice`/`SanCheck` 模块（`rogue_3` 是 PREDICT 等其它模块）。因此骰子生成只对 `theme == "rogue_2"` 生效。
- 运行期读取：`pkg.record(RLV2_TABLE, RLV2_MODULES, theme)` → `.table("Dice")` / `.table("SanCheck")`。

### 2.2 骰子定义 `Dice.Dice`（10 条）

| diceId | 面数 | 升级为 | 战斗骰 id | 说明 |
|---|---|---|---|---|
| rogue_2_dice_1 | 6 | rogue_2_dice_11 | battle1 | 六面骰 |
| rogue_2_dice_2 | 6 | rogue_2_dice_21 | battle1 | 六面骰（抓包 run2） |
| rogue_2_dice_3 | 6 | rogue_2_dice_31 | battle1 | 六面骰 |
| rogue_2_dice_4 | 8 | rogue_2_dice_41 | battle2 | 八面骰 |
| rogue_2_dice_5 | 6 | rogue_2_dice_51 | battle1 | 六面骰（抓包 run1） |
| rogue_2_dice_11 | 8 | - | battle2 | 升级八面 |
| rogue_2_dice_21 | 8 | - | battle2 | 升级八面 |
| rogue_2_dice_31 | 8 | - | battle2 | 升级八面 |
| rogue_2_dice_41 | 12 | - | battle3 | 十二面 |
| rogue_2_dice_51 | 8 | - | battle2 | 升级八面 |

- `set_dice` 来源：`details.rogue_2.relics.<rogue_2_band_N>.buffs[]` 中 `{key:"set_dice", blackboard:[{key:"id", valueStr:"rogue_2_dice_X"}]}`；band→dice 映射：band_1..10→dice_1、band_11..14→dice_2、band_15→dice_3、band_16..18→dice_4、band_19..22→dice_5（relic 行主键字段是 `id`，不是 `relicId`）。
- 抓包校验：run1 选 `select=2` 授 band_22 → dice_5；run2 选 `select=0` 授 band_14 → dice_2。
- 代码现状：`rlv2.rs:4199-4231 dice_face_count` 已能读 `DiceFaceCount`，REROLL 已使用；生成器占位仍硬编码 6。

### 2.3 规则组 `Dice.DiceRuleGroups`（19 条）

组号→`MinGoodNum`：g1=1、g2=4、g3=6、g4=13、g5=5、g8=2、g9=5、g11=2、g12=6、g13=6、g14=2、g15=4、g16=6、g17=6、g18=6、g19=1、g20=4、g21=6、g22=8；组 6/7/10 在数据中不存在。

- `MinGoodNum` 只用于客户端展示「合格线」与奖励判定辅助，**不参与事件档位选择**（见 §5.1 与参考实现差异）。

### 2.4 灯火档 `SanCheck.SanRanges`（4 条，A）

| SanMax | DiceGroupId | 描述 | sanEffectRank |
|---|---|---|---|
| 100 | rogue_2_dicegroup_1 | <通明>阴影退避，光芒闪耀 | SAN_EFFECT_3 |
| 99 | rogue_2_dicegroup_2 | <摇曳>烛火摇荡，光影同舞 | SAN_EFFECT_2 |
| 49 | rogue_2_dicegroup_3 | <暗淡>光点微渺，阴影随行 | SAN_EFFECT_1 |
| 0 | rogue_2_dicegroup_4 | <寂灭>再无火焰，再无光明 | 0 |

- 选档规则：取满足 `SanMax >= san` 的**最小 SanMax** 档位（脚本验证 san=65→g2、san=100→g1、san=0→g4）。注意旧文档曾写成「SanMax<=san 的最大」，方向相反。
- CHALLENGE：在选出的灯火组号上 **+18**（g1→g19 … g4→g22），只对灯火检定生效；商店 g5、秘匣 g9、场景 choice 组不受影响（run2 是 CHALLENGE，shop=g5、treasure=g9、wish=g8 均与 NORMAL 相同）。

### 2.5 骰子事件 `Dice.DiceEvents`（42 条，A）

列：组 | 事件 | 点数上界 | 结果档 | 效果 ShowType | 可重掷 | 结果文案（截断）。同组内已按点数上界升序排列：

| 组 | 事件 | max | class | showType | canReroll | resultDesc |
|---|---|---|---|---|---|---|
| g1 | Eve_2 | 5 | GOOD | RAW_TEXT | true | 海潮平静，没有发生什么意外 |
| g1 | Eve_1 | 12 | BEST | VIRTUE | false | 获得了启示 |
| g2 | Eve_4 | 3 | BAD | MUTATION | true | 干员产生排异反应 |
| g2 | Eve_3 | 12 | GOOD | RAW_TEXT | false | 海潮平静，没有发生什么意外 |
| g3 | Eve_6 | 5 | BAD | MUTATION | true | 干员产生排异反应 |
| g3 | Eve_5 | 12 | GOOD | RAW_TEXT | false | 海潮平静，没有发生什么意外 |
| g4 | Eve_8 | 5 | VERYBAD | MUTATION | true | 干员产生排异反应（两名） |
| g4 | Eve_7 | 12 | BAD | MUTATION | false | 干员产生排异反应 |
| g5 | Eve_11 | 4 | NORMAL | RAW_TEXT | false | 坎诺特拿出了两件新的货物 |
| g5 | Eve_10 | 6 | GOOD | RAW_TEXT | false | 坎诺特愿意展示一批新到的货物 |
| g5 | Eve_9 | 12 | BEST | RAW_TEXT | false | 坎诺特愿意提供一点高级货 |
| g8 | Eve_20 | 1 | BAD | RAW_TEXT | true | 那件收藏品不在你的命运之中 |
| g8 | Eve_19 | 5 | GOOD | RAW_TEXT | false | 虔诚的人总能获得最想要的 |
| g8 | Eve_18 | 12 | BEST | RAW_TEXT | false | 虔诚让命运愿意多给一份馈赠 |
| g9 | Eve_22 | 4 | BAD | RAW_TEXT | false | 秘匣逆流而去，只散落下几枚硬币 |
| g9 | Eve_21 | 12 | GOOD | RAW_TEXT | false | 漂流秘匣被打开了 |
| g11 | Eve_24 | 1 | NORMAL | RAW_TEXT | false | 骑士不再理会你的呼号 |
| g11 | Eve_23 | 12 | GOOD | RAW_TEXT | false | 骑士此刻与你并肩作战 |
| g12 | Eve_26 | 5 | NORMAL | RAW_TEXT | false | 信仰没有获得教士认可 |
| g12 | Eve_25 | 12 | GOOD | RAW_TEXT | false | 信仰打动了教士 |
| g13 | Eve_28 | 5 | NORMAL | RAW_TEXT | false | 物资里没有能用的东西 |
| g13 | Eve_27 | 12 | GOOD | RAW_TEXT | false | 找到了保存完好的物件 |
| g14 | Eve_30 | 1 | BAD | RAW_TEXT | false | 这里没有能用的东西 |
| g14 | Eve_29 | 12 | GOOD | RAW_TEXT | false | 找到了保存完好的物件 |
| g15 | Eve_32 | 3 | BAD | RAW_TEXT | false | 这里没有能用的东西 |
| g15 | Eve_31 | 12 | GOOD | RAW_TEXT | false | 找到了保存完好的物件 |
| g16 | Eve_34 | 5 | BAD | RAW_TEXT | false | 这里没有能用的东西 |
| g16 | Eve_33 | 12 | GOOD | RAW_TEXT | false | 找到了保存完好的物件 |
| g17 | Eve_36 | 5 | BAD | RAW_TEXT | false | 没有找到诸王的珍宝 |
| g17 | Eve_35 | 12 | GOOD | RAW_TEXT | false | 诸王的宝藏现在是你的了 |
| g18 | Eve_38 | 5 | NORMAL | RAW_TEXT | false | 行医取出些物品交给你 |
| g18 | Eve_37 | 12 | GOOD | RAW_TEXT | false | 行医取出圣徒的遗物 |
| g19 | Eve_40 | 5 | GOOD | RAW_TEXT | true | 海潮平静，没有发生什么意外 |
| g19 | Eve_39 | 12 | BEST | VIRTUE | false | 获得了启示 |
| g20 | Eve_43 | 3 | BAD | MUTATION | true | 干员产生排异反应 |
| g20 | Eve_42 | 5 | GOOD | RAW_TEXT | true | 海潮平静，没有发生什么意外 |
| g20 | Eve_41 | 12 | BEST | VIRTUE | false | 获得了启示 |
| g21 | Eve_45 | 5 | BAD | MUTATION | true | 干员产生排异反应 |
| g21 | Eve_44 | 12 | BEST | VIRTUE | false | 获得了启示 |
| g22 | Eve_48 | 5 | VERYBAD | MUTATION | true | 干员产生排异反应（两名） |
| g22 | Eve_47 | 7 | BAD | MUTATION | true | 干员产生排异反应 |
| g22 | Eve_46 | 12 | BEST | VIRTUE | false | 获得了启示 |

- 结果档枚举（`DiceResultClass.cs`）：**VERYBAD=0、BAD=1、NORMAL=2、GOOD=3、GREAT=4、BEST=GREAT**；项目 `.fbo` 的 enum 字段按 `Kind::Int(4)` 存（`dtnext-data/src/schema.rs:162-184`），`Record::i64` 可直读。
- 效果类型枚举（`DiceResultShowType.cs`）：**RAW_TEXT=0、MUTATION=1、VIRTUE=2**。
- 事件没有「reward / mutation id / virtue id」字段；reward 来自调用方（WISH 的 choice 奖励）或组特异规则。

### 2.6 选择映射 `Dice.DiceChoices`（23 条，A）

- 得偿所愿：`choice_ro2_wish_1..7` → g8（7 条）。
- 招募：`choice_ro2_recruit1_3` → g12。
- 物资堆等：`choice_ro2_9_1` → g13；`9_3..9_8` → g14（6 条）；`9_9..9_11` → g15（3 条）；`9_12` → g16。
- 诸王的宝藏：`king_1`、`king_3` → g17（2 条）。
- 行医：`liar1_1` → g18。
- 狂徒妄念：`bossa1_2` → g11。

### 2.7 初始次数 `Dice.DicePredefines`（40 条，A）

- 40 行 `InitialDiceCount` 全部为 1；匹配键 `(ModeId, ModeGrade, PredefinedId)`，`PredefinedId` 为空匹配普通模式。
- 实际 createGame 下发数还要加已解锁 outbuff 的 `display_dice_point`（见 §2.9）；官方两局都是 1+2=3。

### 2.8 mutation / virtue 池（A）

- `details.rogue_2.charBuffData`：19 行，`rogue_2_mutation_1..18` 的 `buffType=MUTATION`，`rogue_2_mutation_19` 的 `buffType=EVOLUTION`（不进随机池）。行字段：`id/buffType/iconId/relatedItemId/outerName/innerName/functionDesc/desc/buffs`。
- `details.rogue_2.squadBuffData`：14 行，`rogue_2_virtue_1..14`（参考实现注释：1..7 普通、8..14 为强化版）。

### 2.9 科技树 outbuff（`customizeData.rl02.developments`，A）

| outbuff | 名称 | rawDesc | 显示 |
|---|---|---|---|
| rogue_2_outbuff_36 | 自我审视 | 进入新区域掷骰产生较差效果时，可消耗次数重掷，取重掷结果（每场探索限一次） | - |
| rogue_2_outbuff_38 | 命运认同 | 初始掷骰次数+1 | display_dice_point 1 |
| rogue_2_outbuff_41 | 理性与判断 | 物尽其用分队初始携带八面骰子进入探索 | - |
| rogue_2_outbuff_43 | 命运认同 | 初始掷骰次数+1 | display_dice_point 1 |
| rogue_2_outbuff_45 | 鉴别能力 | 在得偿所愿节点掷骰为 1 时，可消耗次数重掷，取重掷结果（每个节点限一次） | - |
| rogue_2_outbuff_46 | 实践 | 物尽其用分队每进入新的一层时额外获得 1 掷骰次数 | - |

- outbuff 解锁状态在 `rlv2.outer.<theme>.buff.unlocked`（该账号 58 个全 1），`createGame` 内 `ensure_outer_theme`（`rlv2.rs:122`）先于 `module_state`（`:269`），生成期可直接读。

## 3. 生成算法（口径整理）

### 3.1 输入状态

- `player.module.dice.{id,count}`、`player.module.san.sanity`、`player.troop.chars`、`player.game.{mode,modeGrade,predefined}`、`player.cursor.zone`、`rlv2.outer.rogue_2.buff.unlocked`。
- 生成点是否消耗次数、`isSancheck`、组来源由**调用方**决定（下表）；生成器只负责面数/投点/事件/效果。

### 3.2 组选择（按调用来源）

| 来源 | 判定 | 组 | isSancheck | rerollCount | 消耗次数 |
|---|---|---|---|---|---|
| 进入下一层/层末（灯火检定） | 区域推进（zone0→1 除外） | 灯火档（CHALLENGE +18） | true | 见 §3.6 | 0 |
| `/rlv2/refreshShop` | 该端点（本仓未实现） | g5 | false | 0 | 1 |
| `/rlv2/chooseBattleReward` | 请求 `sub == 1`（漂流秘匣） | g9 | false | 0 | 1 |
| `selectChoice` 得偿所愿 | choice 在 `DiceChoices` 且 choice ty 为 WISH(9)/WISH_ALL(12) | `DiceChoices[choice]` | false | 0 | 0 |
| `selectChoice` 狂徒妄念等 | `bossa1_2` | g11 | false | 0 | 1 |
| REROLL | `diceChoice` 请求 `REROLL` | 旧 result 的组 | 继承旧 DICE | 重投后 0 | 1 |

### 3.3 面数与投点

1. `diceId = module.dice.id`；空串或缺省回退 6 面（初始仅 createGame 后、拿到 set_dice 前）。
2. `face = Dice[diceId].DiceFaceCount`。
3. `roll = 1 + rand_below(face)`，随机源必须由持久化输入派生（`now + theme + 种子串`），保证 WAL 重放可复现。

### 3.4 事件档位

- 取该组所有事件按 `DicePointMax` 升序，**第一个 `roll <= DicePointMax`** 的事件（19/19 命中）。
- 该组无候选时回退：取组内最大 `DicePointMax` 的事件（REROLL 现有实现同样回退，保持）。
- 参考实现 TS 的候选集做法（按 MinGoodNum 判定合格、在 BEST/GOOD 与 BAD 之间二选一）与抓包不符（g5 roll=2 会无候选、roll=6 会在 Eve_10/Eve_9 间随机），**不要采用**。

### 3.5 效果落地（生成进 result，LEAVE 时应用）

- `showType == MUTATION(1)`：
  - `count = (DiceResultClass == VERYBAD ? 2 : 1)`；
  - 候选干员 = `troop.chars` 中 `charBuff` 为空的 instId（排异永久、每干员只能一种）；`chars` 取 `count` 个随机 distinct instId；
  - mutation id = `rogue_2_mutation_1..18` 随机 1 个，**同一事件所有 chars 共用一个 id**（抓包 Eve_8: id=mutation_2, chars=[1,4]；Eve_4: id=mutation_2, chars=[3]）；
  - `result.mutation = {id, chars}`，LEAVE 时由 `apply_dice_mutation`（`rlv2.rs:4149`）写 `troop.chars[instId].charBuff`。
- `showType == VIRTUE(2)`：`result.virtue = ["rogue_2_virtue_<n>"]`（n 随机 1..14；客户端 `Dice.Result.virtue` 为 string[]，A 级字段）。LEAVE 需把 virtue 记入本局启示并下发（当前仓库无 virtue 结算，属 M 子项）。
- `showType == RAW_TEXT(0)`：无额外效果；组特异奖励（g9 未达标 2 源石锭、g5/g8/g11.. 的收藏品）需另配规则，见 §5.7。
- `reward`：调用方传入的奖励数组原样放进 `result.reward`（WISH 现有行为）。

### 3.6 rerollCount 与「一次性重掷」

- 规则：`rerollCount = 1` 当且仅当「本 DICE 是灯火检定（isSancheck）」且「outbuff_36 已解锁」且「本局尚未用过该能力」；否则 0。
- 依据：outbuff_36 文案「进入新区域掷骰产生较差效果时，可消耗次数重掷，取重掷结果（每场探索限一次）」；抓包 run2 在 N=494 用过 REROLL 后，后续所有 DICE（N=578/610）rerollCount 全为 0，之前全为 1。
- 「zone<=4」在该样本上恰好也能拟合 19/19（伪相关：REROLL 恰好发生在 zone4），不要据此实现。
- REROLL 时仍消耗 `module.dice.count`（抓包 3→2），所以「每场限一次」是**能力次数**，不是免费重掷。
- 使用后需要把 run 级标记写进玩家状态（见 §6.5）。

### 3.7 _isSancheck / _done / _history

- `_isSancheck`：服务端内部字段（客户端 pending 类不声明），表示「这次 DICE 是符号认知检定」；仅用于本局重掷能力、UI 提示与 LEVE 后的灯火结算。19 份样本中 7 份灯火检定 true、12 份场景掷骰 false。
- `_done=false`、`_history=[]`；REROLL 时旧 result 压 `_history`、`rerollCount` 归 0、index 不变（`docs/research/rlv2-dice-choice.md` 已实测）。

## 4. 19 份 DICE pending 样本（脚本输出节选）

列：N=响应序号（请求在 N+1）| 路由/请求 | 局 | san | zone | 骰子/次数 | 投点→事件（组） | rerollCount | 效果。

| N | 路由/请求 | 局 | san | zone | dice/count | roll→event(group) | rr | 效果 |
|---|---|---|---|---|---|---|---|---|
| 166 | refreshShop {} | run1 | 65 | 1→1 | dice_5 / 3→2 | 6→Eve_10(g5) | 0 | - |
| 180 | leaveShop {} | run1 | 65 | 1→2 | dice_5 / 2→2 | 3→Eve_4(g2) | 1 | mutation_2 x1 (chars[3]) |
| 238 | selectChoice wish_2 | run1 | 0 | 2→2 | dice_5 / 2→2 | 4→Eve_19(g8) | 0 | reward grace_19 |
| 242 | selectChoice leave | run1 | 0 | 2→3 | dice_5 / 2→2 | 3→Eve_8(g4) | 1 | mutation_2 x2 (chars[1,4]) |
| 254 | selectChoice bossa1_2 | run1 | 0 | 3→3 | dice_5 / 2→1 | 2→Eve_23(g11) | 0 | - |
| 302 | chooseBattleReward sub=1 | run2 | 100 | 1→1 | dice_2 / 3→2 | 2→Eve_22(g9) | 0 | - |
| 324 | chooseBattleReward sub=1 | run2 | 100 | 1→1 | dice_2 / 2→1 | 1→Eve_22(g9) | 0 | - |
| 338 | selectChoice wish_2 | run2 | 100 | 1→1 | dice_2 / 1→1 | 4→Eve_19(g8) | 0 | reward fight_84 |
| 358 | refreshShop {} | run2 | 100 | 1→1 | dice_2 / 1→0 | 2→Eve_11(g5) | 0 | - |
| 364 | leaveShop {} | run2 | 100 | 1→2 | dice_2 / 0→0 | 5→Eve_40(g19) | 1 | - |
| 420 | selectChoice wish_2 | run2 | 100 | 2→2 | dice_2 / 0→0 | 2→Eve_19(g8) | 0 | reward grace_57 |
| 424 | selectChoice leave | run2 | 100 | 2→3 | dice_2 / 1→1 | 4→Eve_40(g19) | 1 | - |
| 492 | finishBattleReward {} | run2 | 100 | 3→4 | dice_2 / 3→3 | 1→Eve_40(g19) | 1 | - |
| 494 | diceChoice REROLL | run2 | 100 | 4→4 | dice_2 / 3→2 | 3→Eve_40(g19) | 0 | 旧 result 入 history |
| 500 | selectChoice liar1_1 | run2 | 100 | 4→4 | dice_2 / 2→2 | 2→Eve_38(g18) | 0 | - |
| 574 | selectChoice wish_1 | run2 | 100 | 4→4 | dice_2 / 6→6 | 3→Eve_19(g8) | 0 | reward fight_98 |
| 578 | selectChoice leave | run2 | 100 | 4→5 | dice_2 / 6→6 | 3→Eve_40(g19) | 0 | - |
| 610 | selectChoice teleport_3 | run2 | 100 | 5→7 | dice_2 / 6→6 | 3→Eve_40(g19) | 0 | - |
| 616 | selectChoice wish_2 | run2 | 100 | 7→7 | dice_2 / 6→6 | 3→Eve_19(g8) | 0 | reward fight_71 |

- 观察：
  - 19/19 的 roll 都落在 `Dice[diceId].DiceFaceCount` 内（全部 6 面）。
  - 12 份非灯火掷骰全部 `_isSancheck=false`，7 份灯火检定全部 true；灯火检定从不消耗 `module.dice.count`。
  - 区域推进 9 例中 zone0→1 的 2 例（N=112/292 finishEvent）不产生 DICE；zone>=1 的 7 例全部产生灯火检定 DICE。
  - 商店/秘匣/得偿所愿/得偿所愿之外 choice 的组不随 CHALLENGE 变化（run2 仍是 g5/g9/g8/g18）。

## 5. 证据分级与残余不确定

### 5.1 事件档位（B，强）

19/19 命中；且档位规则能自然解释 g5 roll=6→Eve_10、roll=2→Eve_11（TS 候选集法无法解释）。残余：同一点数下若同组存在并列 `DicePointMax`，数据中不存在此情况，按升序稳定排序即可。

### 5.2 组选择（灯火 A/B、CHALLENGE C）

- 灯火四档与 `SanRanges` 100% 数据吻合（san=65→g2、san=0→g4 由脚本构造验证）。
- CHALLENGE +18 只有 run2 一局（`rogue_2_challenge_07`，san=100 → g19）；不能区分「mode==CHALLENGE」与「该 predefined/难度特有」。M 阶段按 mode 实现，风险记 C。

### 5.3 rerollCount（A/B，强）

- outbuff_36 文案（A）+ 用前 1、用后 0 的 19 份样本（B）。H_A（zone<=4）是伪相关，已排除；但「重掷能力是否只对较差效果展示」无法从 pending 数据判断（客户端 `canRerollCnt` 只看 rerollCount>0 && dice.count>0）。
- WISH 的 outbuff_45（得偿所愿 roll=1 可重掷，每节点限一次）在抓包中未触发；M 阶段可不实现（不写 rerollCount），记 C。

### 5.4 _isSancheck（B）

19/19 与来源分类一致；客户端 `PlayerRoguelikePendingEvent.cs` 的 DICE 类只声明 `Result.result/rerollCount`（内部字段不下发声明），故服务器必须自己写。

### 5.5 mutation（B/C）

- 池（A）：18 条 MUTATION + 1 条 EVOLUTION。
- 人数（B）：VERYBAD→2、BAD→1，与 moegirl「寂灭 0 时必定 1-2 名，roll>=6 得 1 名、roll<6 得 2 名」吻合（run1 san=65 落在 g2 BAD 1 人；N=242 san=0 落 g4，roll3→Eve_8 VERYBAD 2 人）。
- id 选取（C）：两事件都是 mutation_2，可能是每局固定也可能是巧合（1/18）。建议每事件随机 1 个并同一事件内共用；`docs/research/rlv2-dice-choice.md` 记录了客户端只按 `mutation.id/chars` 展示。

### 5.6 virtue（A/C）

池 14 条 A；`result.virtue` 的 wire 形状为 string[]（客户端字段 A）；「选哪个 virtue」无样本（两局都没有 VIRTUE 结果），建议在 1..14 均匀随机，记 C。另外 8..14 为强化版，是否有解锁/难度条件未知。

### 5.7 组特异奖励（C）

- g9 未达标（Eve_22）文案「只散落下几枚硬币」→ 官方可能给源石锭（参考实现取 2），但抓包响应里没有对应 delta（N=302/324 只看到 DICE pending），**未证实**。
- g8 达标（Eve_19）抓包直接带 `result.reward`（收藏品），来源是 WISH choice 的 `choiceAdditional.rewards`（本仓 `select_choice` 已透传）。g5/g11..g18 的达标奖励同样无 pending 证据，需逐组抓取或先按「无 reward」实现。

### 5.8 8/12 面与分布（C）

数据存在但无投点样本；均匀分布是假设（B 级不成立）。M 阶段按 `1..=face` 均匀实现并在探针里覆盖 8/12 面分支（无法对拍官服）。

### 5.9 初始次数与初始骰子（B）

- createGame 2/2：count = predefine 1 + display_dice_point 2 = 3；初始 `dice.id=""`。
- 同账号快照（ts=1689170587）交叉：`dice={id:rogue_2_dice_5,count:3}`、58 个 outbuff 全解锁、display_dice_point 合计 2。
- 本仓现状：`module_state`（`rlv2.rs:3014`）只加 `dice_predefine_count`，漏了 outbuff 的 display_dice_point（M5）。

### 5.10 抓包缺口

- 无 VIRTUE 结果样本、无 8/12 面样本、无 g20-22 命中、无 GOOD 秘匣（g9 roll>=5）样本、无 refreshShop 在 dice.count=0 时的样本。
- 抓包顶层 `result/ts` 客户端忽略（dice-choice.md 已说明）。

## 6. M 阶段实现清单（改 dice_event_content 的具体方案）

### 6.1 边界

- 不新增端点、不改 contracts/生成代码；生成是既有路由内部行为，WAL 记录仍用现有 op（`OP_RLV2_SELECT_CHOICE=225`、`OP_RLV2_CHOOSE_BATTLE_REWARD=222`、`OP_RLV2_DICE_CHOICE=229`、`OP_RLV2_FINISH_BATTLE_REWARD=223`），**不需要新 op**；下一个可用 op 是 231（见 `persist.rs:1222-1254`）。
- 新增的 run 级状态（重掷能力已用标记）必须写进 `rlv2.current.player`（随 WAL/快照持久化），重放才能一致。

### 6.2 新 helper（建议签名）

```rust
// 灯火档：最小 SanMax>=san 的 DiceGroupId
fn sancheck_group(pkg: &Package, theme: &str, san: i64) -> Option<String>
// CHALLENGE 模式灯火组 +18（只接受 rogue_2_dicegroup_1..4）
fn challenge_group(group: &str) -> Option<String>
// choice -> DiceChoices 映射（得偿所愿/招募/物资堆/宝藏/行医/狂徒）
fn group_for_choice(pkg: &Package, theme: &str, choice: &str) -> Option<String>
// 本局是否仍可「自我审视」重掷（outbuff_36 已解锁且未用）
fn free_reroll_available(player: &Value, theme: &str) -> bool
// 新生成器：组内 DicePointMax 升序取首个 roll<=max，并生成 mutation/virtue/reward
fn dice_event_content(
    pkg: &Package,
    theme: &str,
    now: i64,
    event_seq: i64,
    player: &Value,   // troop.chars / module.dice.id / module.san.sanity
    group: &str,
    is_sancheck: bool,
    reroll_count: i64,
    reward: Vec<Value>,
) -> Value
// 统一投点+档位（REROLL 复用；seed_key 形如 dice|<seq> 或 dice-reroll|<index>|<hist>|<group>）
fn roll_dice_result(pkg: &Package, theme: &str, player: &Value, group: &str, seed_key: &str)
    -> (i64 /*roll*/, Map<String, Value> /*result*/)
```

- `dice_event_content` 现签名（`rlv2.rs:4795`）额外读 `state` 不方便（调用点持有的是 `current/player` 局部变量），把 `player: &Value` 传进去即可。
- 随机源：`SeededRng::new(seed(now, theme, seed_key))`；`event_seq`（`next_event_index`）每事件唯一，REROLL 用 `dice-reroll|{index}|{history_len}|{group}`（现有格式）。

### 6.3 改造点（按优先级）

| # | 位置 | 改动 | 依赖 |
|---|---|---|---|
| P0-1 | `rlv2.rs:5144-5183`（select_choice LEAVE 层推进） | 用灯火档+CHALLENGE(+18)+rerollCount 调新生成器；抓包 zone0→1 无 DICE，建议判 `preZone >= 1`（等价于 next_zone>=2） | 无 |
| P0-2 | `rlv2.rs:5202-5212`（WISH） | 组改为 `group_for_choice(choice)`，无映射回退 g8；`is_sancheck=false`、`reroll_count=0`；reward 保持 `dice_rewards` | 无 |
| P1 | `rlv2.rs:4498-4590`（choose_battle_reward，sub==1 秘匣） | 发奖后：若 `sub==1` 且 `module.dice.count>0` → count-1、`state=PENDING`、push DICE(group9, sancheck=false, rr=0)，event_seq 用 `next_event_index`；WAL payload 已有 `{index,sub}`，replay（`lib.rs:13363`）用 `record.ts` 重放可复现 | 无 |
| P2 | `rlv2.rs:4597-4630` + `lib.rs:13391`（finishBattleReward 层末） | 官方 N=492 在层末推进 zone 3→4 并生成灯火 DICE；本仓 `finish_battle_reward` 既不推进 zone 也不生成 DICE。需先把「层末推进」语义做出来（同 P0-1 的 last_column 判定），再生成 DICE；同时 `finish_battle_reward(state)` 要加 `pkg/now` 参数并改 replay 调用 | 依赖层末推算（另一个切片/风险） |
| P3 | `/rlv2/refreshShop` | 该端点未实现（contract `implemented:false`）；实现后按 g5、count-1、sancheck=false、rr=0 生成 | 阻塞于商店切片 |
| P4 | `rlv2.rs:4232-4307`（dice_reroll_result） | 复用统一 `roll_dice_result`，保留「组不变、index 不变、history push、rerollCount 归 0」；若旧 rerollCount>0（消费了 outbuff_36 能力）则写 run 级已用标记 | 无 |
| P5 | `rlv2.rs:3014-3026`（module_state 初始次数） | 初始 count = predefine + Σ 已解锁 outbuff display_dice_point；`ensure_outer_theme` 已在此前执行（:122），可从 state 读 `outer.<theme>.buff.unlocked` | 无 |

### 6.4 dice_choice 配套

- LEAVE：`apply_dice_mutation`（:4149）已处理 `result.mutation`；需新增 `result.virtue` 的记账/下发（当前无），否则 VIRTUE 结果只能展示不能生效。
- REROLL：生成走统一 helper；能力标记在重掷成功时写 `player`（见下）；`rerollCount` 归一 0。

### 6.5 新增玩家状态字段（建议）

- `rlv2.current.player.diceRerollUsed: bool`（或 `module.dice.rerollUsed`，必须放在 WAL 重放会读到的位置；建议 player 顶层，避免改客户端 module schema）。语义：本局是否已用掉 outbuff_36 的「自我审视」重掷。
- 该字段只由 REROLL 分支写 true，生成时只读；`create_game` 初始化 false。重放 `OP_RLV2_DICE_CHOICE`（`lib.rs:13504`）按 `record.ts` 重执行 `dice_choice` 即可恢复。
- 如果后续 P3/P2 需要「outbuff_45 每节点一次」，建议把 `player.diceRerollUsed` 扩为 map/数组（节点 id），但本切片不做。

### 6.6 探针 case 清单（按既有探针范式）

1. createGame 后：`dice={id:"",count:3}`（预置 1+outbuff 2）；chooseInitialRelic 后 `id` 与 `face` 与 band relic 的 set_dice 一致；
2. 构造层推进：zone1→2 的 LEAVE → DICE sancheck=true、group=灯火档、face 正确、count 不变、rr=1；
3. 同上但 zone4→5（用过 REROLL 后）→ rr=0；
4. REROLL：rr=1 且 count>0 时允许、count-1、history=1、result 档位按同组重选、`diceRerollUsed=true`；再次进入新区域 → rr=0；
5. WISH：`choice_ro2_wish_1` → group=g8、rr=0、reward 透传、`_isSancheck=false`；
6. 秘匣：`chooseBattleReward sub=1` → DICE g9、count-1、rr=0；`sub=0` 不产生 DICE；
7. 8 面/12 面：把 seed 存档 `module.dice.id` 改成 dice_4/dice_41 → roll 范围 1..8 / 1..12；
8. verybad/mutation：把 san 改 0、roll 落到 Eve_8 → VERYBAD 2 人、同一 mutation id、`charBuff` 落 troop；san=65 落到 Eve_4 → 1 人；
9. 确定性：同一份 WAL 重放（kill -9 重启）后 pending DICE 完全一致、`diceRerollUsed` 保持；
10. 不回归：既有 `/rlv2/diceChoice` LEAVE/REROLL、`/rlv2/selectChoice`、`/rlv2/chooseBattleReward` 探针仍全绿；stderr 0。

### 6.7 风险

| 风险 | 影响 | 缓解 |
|---|---|---|
| CHALLENGE +18 只有 1 局样本 | 组选错 → 结果文案/效果错 | 按 mode 实现 + 标记 C；上线后用 CHALLENGE 抓包复核 |
| finishBattleReward 层末推进未实现 | 层末 DICE 缺失/位置错 | P2 依赖层末切片；先只做 P0/P1，P2 单独排期 |
| refreshShop 未实现 | 商店掷骰完全缺失 | P3 阻塞于商店切片 |
| g9/其它组特异奖励未知 | 秘匣失败无 2 源石锭等 | M 先不发放组特异奖励，NOTES 记录 C |
| VIRTUE 选取规则未知 | 启示随机可能与官服不同 | 1..14 均匀随机，标 C |
| mutation id 每局固定假设不成立 | 玩家排异组合不可复现 | 每事件随机，同事件共用；标 C |
| initial san 不由骰子切片决定 | 灯火档选错 | 保持读 `module.san.sanity`，初始灯火另切片 |
| 8/12 面无样本 | 投点分布无对拍 | 读字段 + 探针覆盖范围 |

## 7. 附录

### 7.1 与现有文档的关系

- `docs/research/rlv2-dice-choice.md`：wire、pending 形状、LEAVE/REROLL 结算（S 阶段已实现，WAL op=229）。本文只补**生成侧**，两者不重叠。
- `docs/research/rlv2-recruit-dice-shop.md` §2.2.1 / §4.2：diceChoice wire 与 DICE 形状的早期取证，可交叉引用。
- `docs/research/rlv2-endpoint-map.md`：refreshShop 等端点当前未实现（`generated.rs:1335 implemented:false`），P3 依赖该表。

### 7.2 抓包样本文件索引

样本响应（请求文件为同名 route 的 N+1）：
`rlv2_refreshShop_response166.json`、`rlv2_leaveShop_response180.json`、`rlv2_selectChoice_response238/242/254/338/420/424/500/574/578/610/616.json`、`rlv2_chooseBattleReward_response302/324.json`、`rlv2_refreshShop_response358.json`、`rlv2_leaveShop_response364.json`、`rlv2_finishBattleReward_response492.json`、`rlv2_diceChoice_response494.json`。
同账号快照：`account_syncData_response80.json`、`account_syncData.json`。

### 7.3 复跑命令

```powershell
& "C:/Users/1/.dsh/dsh-runtimes/dsh-primary-runtime/dependencies/node/bin/node.exe" tmp/dgen/verify.mjs
# 逐样本表：
$env:DGEN_TABLE="1"; & "C:/Users/1/.dsh/dsh-runtimes/dsh-primary-runtime/dependencies/node/bin/node.exe" tmp/dgen/verify.mjs
```

### 7.4 本轮未验证清单

- 官方 CHALLENGE 深海的其它组（g20-22）没有命中样本；只能按 +18 对称外推。
- VIRTUE 的 id 选择与强化版（8..14）条件。
- g9 未达标源石锭数量；g5/g11..g18 达标奖励物品池。
- 8/12 面投点分布；`refreshShop` 在 `dice.count=0` 时的行为。
- mutation id 是否本局固定（两样本都是 mutation_2，无法区分）。
