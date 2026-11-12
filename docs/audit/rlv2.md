# 集成战略 rlv2（4 条路由）语义审计

> 范围：第一百七十二切片新建的 4 条 implemented 路由——`/rlv2/createGame`、`/rlv2/chooseInitialRelic`、`/rlv2/chooseInitialRecruitSet`、`/rlv2/giveUpGame`（第 5 条 `/rlv2/finishEvent` 仍 planned，不在本表）。
> 方法（五源对照）：契约 `contracts/endpoints.json` + 2.7.71 客户端反编译类（wire 权威）+ 内容包 `roguelike_topic_table` 实测（数据权威）+ 官方真实客户端抓包 `D:/develop/DoctorateTs/reference/tmp/rlv2_*.json`（行为权威）+ 参考实现 `D:/develop/DoctorateTs/app/game/modules/roguelike/`（只作线索）；实现侧读 `crates/dtnext-rules/src/rlv2.rs`、`crates/dtnext-shard/src/lib.rs`、`crates/dtnext-net/src/server.rs`；行为证据来自切片172 探针 `tmp/s174/probe.mjs` 54 断言与本切片 `tmp/s176/probe.mjs`。
> 判据优先级：**内容包数据 ≈ 官方抓包 > 客户端 wire > 参考实现**。参考实现的错误注释与「官服抓包校准」记录可作为抓包结论的旁证，但不算独立证据。
> 档位：OK=语义与权威依据一致；WEAK=方向对但缺分支/字段/边界；DEV=偏离权威依据；BUG=会造成可见错误结果；MISSING=整块语义缺失。
> 说明：本条只读审计；切片172 的实现未改动（本切片只改了 giveUpGame 无对局时的 `result` 形状与契约元数据，见「附：本切片顺带修正」）。

## 结论先行

| 审计面 | 覆盖路由 | OK | WEAK | DEV | BUG | MISSING |
| --- | --- | --- | --- | --- | --- | --- |
| rlv2 开局链（createGame / chooseInitialRelic / chooseInitialRecruitSet / giveUpGame） | 4 | 3 | 1 | 0 | 0 | 0 |

一句话：**开局链的 wire 形状与存档形状 4/4 与官方抓包逐值一致，无 DEV/BUG/MISSING**；唯一 WEAK 是 `giveUpGame` 在「对局进行中」这一支只做了僵尸态清空，没有生成官方那套 17KB 的 `GAME_SETTLE` 结算 pending（依赖尚未实现的 `finishEvent`/`gameSettle`，属切片边界而非错误）。

TOP 遗留（按优先级）：

1. **giveUpGame 对局中放弃缺结算（WEAK，最高优先）**：官方 `rlv2_giveUpGame_response262.json`（17,636B）= `modified.rlv2.current{player,record}`，`player.state=PENDING`、`pending=[{index:"e_44",type:"GAME_SETTLE",content:{success:0,result:{brief:{...},record,buffBankPut},detailStr,popReport:false}}]`、`current.record={brief}`；我们 `rlv2.rs:520` 只把 `current` 八节置 null。修法在 `gameSettle` 切片：先实现结算摘要（`buildSettlement`）与 `GAME_SETTLE` pending，再把 giveUpGame 改为「写玩家镜像 `_` 结算态 + 八节保留 + 清 pending」。当前不修是因为 `finishEvent`/`gameSettle` 都未实现，提前生成结算页会让客户端进入无法收尾的 PENDING 态。
2. **createGame 的种子模式只落 `game.activity`（WEAK 级差异，但无客户端可达路径）**：官方 `activityId` 用于从 `outer[theme].activity.SEED_MODE[activityId].seed` 取本局预设参数（`rng.ts`）；本仓没有 `/rlv2/setSeed` 路由也没有种子活动数据，拿到 `activityId` 只写进 `game.activity`。等 setSeed 切片一起做，当前不单独判缺陷。
3. **开局随机（分队变体、随机招募组）用 `now+theme+select` 派生种子**：官方用每局 run seed。因为本仓尚无 run seed（setSeed/createGame 未生成），随机只能按请求时刻派生；选择结果本身合法（都是包内合法项），只在「同一请求重放是否同结果」这类审计口径上有差异（WAL 重放用记录里的 `now`，因此重放一致）。随 setSeed 切片替换。

## 逐路由判定

| # | 路由 | wire（客户端类 / 契约） | 我们的实现 | 判定 | 事实与证据 |
|---|---|---|---|---|---|
| 1 | /rlv2/createGame | `RoguelikeTopicCreateGameRequest`{theme,mode,modeGrade,predefinedId,activityId}（`Assembly-CSharp` dump）；契约 body `{theme:string, mode:string, mode_grade:i64, predefined_id?, activity_id?}`、envelope delta + `pushMessage`（compat） | `rlv2.rs:85-286`；net `server.rs:5331`；shard worker `lib.rs:11805`（WAL op=214，重放 `lib.rs:12376`） | **OK** | 官方抓包 `rlv2_createGame_response92.json`（99,558B，rogue_2/grade15）：`modified` 只有 `rlv2{current,outer}`，`current` 八节顺序 `player,map,troop,inventory,game,buff,record,module`；我们探针 44 项断言与之逐值一致（hp4/gold6/pop6/cap6、`toEnding=ro2_ending_1`、pending 4 条 `step[1,4]..[4,4]`、候选 band 13 个、招募组 4 项、`game{mode,predefined,theme,outer:{support},start,modeGrade,equivalentGrade}`、`map.zones={}`、`module.san=100/dice.count=1`、`outer.record.last=now`）。错误主题/难度 400 且不写档；CHALLENGE 无专属 init 行时归一 NORMAL（`rlv2.rs:97-110`，与 `game-init.ts:203-215` 一致）；`property.level/exp` 跨局保留（`rlv2.rs:118-119`）。细节见「细节 2」。 |
| 2 | /rlv2/chooseInitialRelic | `RoguelikeSelectInitialRelicRequest`{select:string}；契约 envelope delta | `rlv2.rs:288-408`；shard `lib.rs:11852`（op=215，重放 `lib.rs:12418`） | **OK** | 官方 `rlv2_chooseInitialRelic_response94.json`（4,103B）：节 `[player,record,buff,module,inventory]`；`inventory.relic.r_0={index:"r_0",id:"rogue_2_band_22",count:1,ts}`；`module.dice` `{id:"",count:3}`→`{id:"rogue_2_dice_5",count:3}`；`property.maxLevel` 10→11。我们按 pending 里 `GAME_INIT_RELIC` 的 `items[select]` 取 id（`rlv2.rs:305-327`），落 `r_N` 槽（`next_slot_index`），只应用有直接落点的三类 Buff：`set_dice`/`level_limitation_up`/`immediate_reward`（`rlv2.rs:348-393`）；探针断言 r_0=band_22、dice=rogue_2_dice_5、maxLevel=11、pending 消费、重复与非法 select 静默（与参考实现同口径）。未落地的 Buff（`recruit_cost`/`upgrade_cost`/`battle_extra_reward`）属未实现的对局内 buff 注册表，不影响本路由判定，见「细节 3」。 |
| 3 | /rlv2/chooseInitialRecruitSet | `RoguelikeSelectInitialRecruitSetRequest`{select:string}；契约 envelope delta | `rlv2.rs:415-512`；shard `lib.rs:11874`（op=216，重放 `lib.rs:12440`） | **OK** | 官方 `rlv2_chooseInitialRecruitSet_response96.json`（4,527B）：节 `[player,record,inventory]`；`pending` 只剩 `GAME_INIT_RECRUIT` 且 `tickets:["t_1","t_2","t_3"]`；`inventory.recruit.t_1={index,id:"rogue_2_recruit_ticket_tank",state:0,list:[],result:null,ts,from:"initial",mustExtra:0,needAssist:true}`。我们：无局 400（与参考 `RLV2_NO_ACTIVE_GAME` 同口径）、`GAME_INIT_RECRUIT` 缺失或 `tickets` 非空时幂等返回（`rlv2.rs:438-453`）、按 `RecruitGrps.Desc` 中文职业名映射发券（`RecruitGrps` 只有 `Name/Desc/IconId`，没有职业字段——见 `rlv2.rs:1126-1137`）、随机组发 `5star/quad_melee/quad_ranged`、`MONTH_TEAM` 随机 2 张、都不命中随机 3 张职业券（`rlv2.rs:1146-1209`），最后把券 index 写回 `GAME_INIT_RECRUIT.initRecruit.tickets`。探针断言 t_1..t_3 为 tank/caster/sniper、券字段形状逐键一致、重复调用幂等。 |
| 4 | /rlv2/giveUpGame | 客户端 `RoguelikeTopicGiveUpGameResponse` 只有基类 `PlayerDeltaResponse`、无自有字段（⇒ 官方 `result:"ok"` 是客户端忽略的兼容字段）；契约 body 空、envelope delta + `result`（json/compat） | `rlv2.rs:520-537`；shard `lib.rs:11901`（op=217，重放 `lib.rs:12462`） | **WEAK** | 官方两种形状：① 僵尸态（current 八节已 null）`response90.json` 474B / `res_1647.json` 212B = `{result:"ok", modified.rlv2.current: 8 节 null}`；我们与之一致（探针断言八节 null、二次调用 200/"ok"、重启仍清空）。② **对局中** `response262.json` 17,636B = `modified.current{player,record}` + `state=PENDING` + `GAME_SETTLE` pending + `record.brief`；我们未实现（直接清空）。⇒ WEAK，修法见 TOP 1。另：官方僵尸态再放弃仍下发 8 节 null，我们无变化时 delta 为空——客户端无消费点，不单独扣分。 |

## 细节

### 1) giveUpGame 对局中结算（WEAK）

- 官方样本：`D:/develop/DoctorateTs/reference/tmp/rlv2_giveUpGame_response262.json`（17,636B）。
  - 顶层 `{result:"ok", playerDataDelta:{modified:{rlv2:{current:{player,record}}},deleted:{}}}`；
  - `current.player.state="PENDING"`、`current.player.pending=[{index:"e_44",type:"GAME_SETTLE",content:{success:0,result:{brief:{level:4,over:true,success:0,ending:"",theme:"rogue_2",mode:"NORMAL",predefined:null,...},record,buffBankPut},detailStr:"...",popReport:false}}]`；
  - `current.record={brief}`（其余节不动，等 `gameSettle` 再清）。
- 我们：`rlv2.rs:520-537` 无论有无进展一律写 `current` 八节 null；`GiveUpOutcome::NoRun` 与 `Cleared` 只影响是否写 WAL。
- 缺口根因：`buildSettlement`（等级/结算藏品/结局/进度摘要）与 `GAME_SETTLE` pending 属于 `finishEvent`/`gameSettle` 切片；现在提前发 PENDING 会让客户端停在无法收尾的结算页。
- 最小修法（下一片）：新增 `settle_run(state, reason) -> Value(brief)`，giveUpGame 改为 `record.brief + GAME_SETTLE pending + state=PENDING`；`/rlv2/gameSettle` 落地后再把八节置 null。**在本切片内修复成本高（依赖地图/进度/结算数据），故保留 WEAK。**

### 2) createGame 与官方的差异清单（均不构成 DEV）

- **难度校验更严（fail-closed）**：官方先校验 `modeGrade` 是否登记在该主题任意 `init` 行（`game-init.ts:175-185`，只看等级不看模式），再在 `status.create` 里按 `(mode,modeGrade,predefinedId)` 找行；我们直接按三元组找行（`rlv2.rs:571` `find_init_row`），找不到就 400。对客户端可达请求等价；对「模式与等级不匹配」的脏请求我们更安全，不写坏 `game`。
- **`game.outer.legacy` 只在非空时写**：官方抓包该账号 `legacy=[]`，抓包里 `outer` 只有 `support`；我们与抓包一致（`rlv2.rs:230-235`），不为「形状完整」伪造空 `legacy`。
- **`outer[theme]` 只补基础节**：`ensure_outer_theme`（`rlv2.rs:706`）建 `collect/bank/bp/buff/mission/record`，不预建 `monthTeam/challenge/activity`（官方存档里这三个节是「玩到才出现」，见真实档 rogue_1..6 的键集差异）。
- **`pushMessage` 只有 rogue_6 的 `rlv2ScrapLimit`**（`rlv2.rs:279-281`）：官方 2026-08-11 黑流树海抓包结论（记录在参考实现注释）与 `game-init.ts:195-199`；我们自己的抓包语料是 rogue_2（无 pushMessage），所以「官方 createGame 对 rogue_6 必带该推送」证据等级=参考实现旁证，标**未验证（R1）**。
- **抓包中的难度灯火扣除推送**：官方 response92 带 `pushMessage=[{path:"rlv2SanRangeChg",payload:{sanAfter:70,sanBefore:100}}]`（难度修正把灯火 100→70）；本仓未实现难度修正/灯火上限表，切片172 明确不做（探针断言「无 pushMessage」与抓包不同），属**已知未实现**，在灯火/难度修正切片一起补。

### 3) chooseInitialRelic 只落三类 Buff（不判 WEAK 的理由）

- `band_22` 的 Buffs 里 `set_dice`/`level_limitation_up` 直接写 `current.module.dice` 与 `property.maxLevel`；`immediate_reward` 写 `property`（hp/gold/shield/capacity/population）。
- `recruit_cost`/`upgrade_cost`/`battle_extra_reward` 的目标是「本局 buff 注册表」，本仓尚未实现招募/商店/战斗奖励路由，落不了地也无法观测；官方抓包 response94 里也没有对应字段（这些效果体现在后续 `recruitChar`/`refreshShop` 的价格与奖励上）。
- `pick_band_grant`（`rlv2.rs:966`）处理 `rogue_5_band_23` 的 `^bandId_\d+$` 变体：内容包里有变体才替换，否则原样授予。

### 4) chooseInitialRecruitSet 的确定性（已知差异的量化）

- 随机分支用 `seed(now, theme, select)`（FNV 风格，`rlv2.rs:1053`）→ `pick_n`（`rlv2.rs:1069`，Fisher-Yates）。官方按 run seed 随机；本仓无 run seed 所以按请求时刻派生。
- WAL 重放用记录里的 `record.ts` 作为 `now`（`lib.rs:12440`），因此「崩溃后重放」与「死前响应」一致（探针 kill -9 用例覆盖）。
- `RecruitGrps.Desc` 是唯一职业线索（`Name/Desc/IconId` 三字段），按中文职业名出现顺序取券，`各两张` 识别 rogue_1 challenge 的 c4/c5；都不命中时随机 3 张职业券兜底。这是数据形态决定的实现口径，不是参考实现照抄。

## 未验证 / 待证

- **R1**：rogue_6 createGame 必带 `rlv2ScrapLimit` 推送——证据来自参考实现注释中的官服抓包结论，本仓抓包语料只有 rogue_2。
- **R2**：难度修正对灯火/上限的影响（`rlv2SanRangeChg`、`sanBefore=100 → sanAfter=70`）未实现；本切片不涉及，需在灯火模块切片补。
- **R3**：`chooseInitialRelic` 无对局时官方行为未抓包；我们回 400（fail-closed），参考实现是无 pending 静默 no-op。客户端无该调用路径。
- **R4**：`chooseInitialRecruitSet` 对 `recruit_group_random` 固定发 `5star/quad_melee/quad_ranged` 的依据是参考实现注释 + 内容包三张券都存在；未抓到官方随机组样本。
- **R5**：开局随机（band 变体/随机券）在官方是 run seed 派生，本仓是请求时刻派生；setSeed 落地后需替换并回归。
- **R6**：in-run giveUpGame 的 `brief` 字段全集（`level/over/success/ending/theme/mode/predefined/...`）只从一份抓包读出，字段语义（`over`/`success`）待 gameSettle 抓包补全。

## 附：本切片顺带修正（契约/元数据，非路由语义）

1. `/rlv2/giveUpGame` 的 `result` 由 `source:"client"` 改 `"compat"`（客户端类无该字段，官方 wire 恒 `"ok"`）；无对局时也回 `"ok"`（原回 `1`），与官方 474B/212B 样本一致。
2. `contracts/type-overrides.json` 补手工映射，修掉 `misc.md` 记录的契约元数据缺口：
   - `/reslock/lockInventory` → `ItemRepoReslockInventoryRequest/Response`（delta）；
   - `/reslock/lockConsumable` → `ItemRepoReslockConsumableRequest/Response`（delta）；
   - `/templateTrap/setTrapSquad` → `SetTemplateTrapRequest/SetTemplateTrapResponse`（delta），并显式列出 `trapDomainId/trapSquad` 字段（类在 `Torappu.UI.TemplateTrap/` 子目录，生成器只解析根协议类，类名对了但字段为空）；
   - `/performanceStory/startStory` → request `PerformanceStoryRequest`（响应类在 2.7.71 CS 树不存在，保持 null）。
3. QA17 发现重生成回归（MF-2）：切片171 手工对齐的 12 条 `/user/*` 映射没有持久化到 overrides，全量重生成后被冲掉（4 条变 null、6 条 `fields=[]`、`checkIn`/`login` 字段错乱）。修法不是回退文件（回退会让 `type-map -Check` 失败），而是给 `tools/type-map-gen` 的 OverrideDef 增加 `request_fields`/`response_fields`，把这 12 条字段按 HEAD 逐项持久化（confidence 记为 manual-override），重生成后与 HEAD 语义 diff 只剩 confidence 与 4 条本切片目标。
   重新生成后 type-map：348 paths / 192 request+response / 6 request_only / 147 unmatched / 30 overrides。

## 验证与边界

- `tmp/s176/probe.mjs`：giveUpGame 无对局 `{result:"ok"}` 且不写档不写 WAL、有对局八节 null、二次幂等、kill -9 重放一致；`createGame→chooseInitialRelic→chooseInitialRecruitSet→giveUpGame` 全链路回归（含错误主题/难度 400 不写档、真实档 syncData 稳定）。
- 回归：`tmp/s174/probe.mjs` 54/0（A45 断言已随 giveUpGame 新 wire 更新，QA17 复核确认）、`tmp/s175/probe.mjs` 19/0；`build --workspace --all-targets` 0 warning、`contract.ps1 -Check` 315 endpoints / 348 codes / 311 covered / 348 mappings、`type-map.ps1 -Check` up to date。
- 边界：本审计**不含** `/rlv2/finishEvent`（planned）与地图生成；这两块的取证见 `tmp/rlv2/zone1-captures.md`、`tmp/rlv2/zone1-algorithm.md`（并行调研产物，下一片据此实现）。
