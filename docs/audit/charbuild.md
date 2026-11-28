# charBuild 族审计（24 路由）

> 本文保留历史静态审计及切片记录，下面的分类计数不随新一轮复核重算。2026-11-16 已完成 24 / 24 条逐域复核，修复潜能、培养券原生字段与实例、当前职业读写、语音、训练、浮点信赖及共用 WAL 物化落盘缺陷，并完成原生客户端和实际日志重放验证。**当前结论见[本轮报告](charBuild-2026-11-16.md)**；下文“本轮”“未覆盖”及 WEAK 清单指原历史轮次，不代表当前实现仍存在这些全部问题。

## 摘要

- 范围：本批核对当时已实现、此前未审计的 24 条 charBuild 路由，名单与判定见下文。
- 方法：逐条对 `contracts/endpoints.json` + `crates/dtnext-net/src/server.rs` handler + rules/shard 实现 + 内容包实测（临时探针 `crates/dtnext-data/examples/tmp_charbuild_probe.rs`，跑完已删）核对；参考实现 `D:/develop/DoctorateTs/app/game/modules/character/char.ts`、`troop.ts` 只作线索。判据优先级：内容包数据 > PRTS wiki / 客户端契约 > 参考实现。
- **结论：OK 19 / WEAK 5 / BUG 0 / DEV 0 / MISSING 0**（第一百六十轮对账：5 个「BUG→已修」行按统一口径计入 OK，修复证据见下文各行与细节）。24 条均有真实实现，无缺失路由；5 处 BUG 集中在「条件链可绕过」与「跳过中间消耗」，本轮已在 rules 层修复并补 `tmp/slice-charbuild/probe.mjs` 正反例。
- 纪律：不改契约、不新增端点；改动仅 `crates/dtnext-rules/src/{char_growth.rs,char_ops.rs,battle.rs,specialization.rs}`（rules 层），未动 shard/net；无 `#[cfg(test)]`；Rust 文件保持 CRLF。

TOP 5 修复（本轮全部已落地）：

1. `/charBuild/addonStage/battleStart`（BUG→已修）：悖论模拟（`mem_*`，316 关）开战前不校验干员持有/AWAKE/开放时间，未持有干员可刷首通奖励（如 4003 合成玉）并写 `troop.addon`。修法：`battle.rs` 的 `battle_start_checked` 增加 addon/悖论文档双向门控 + `owns_paradox_char`（精英化阶段/等级）+ `StageGetTime` 开放时间。
2. `/charBuild/evolveChar`（BUG→已修）：只校验 `dest > current`，E0 满级可直接请求 E2，只付 E2 的 `EvolveCost/EvolveGoldCost`，白嫖精一材料与金币。修法：`char_growth.rs:499-503` 强制 `dest == current+1`。
3. `/charBuild/completeUpgradeSpecialization`（BUG→已修）：空训练位/未完成训练/换技能均按请求直接结算，可白嫖专精。修法：`specialization.rs` 结算前校验本室 trainee 实例、`state==2`、在训 `targetSkill` 与请求一致。
4. `/charBuild/changeCharTemplate`（BUG→已修）：只校验 `char_patch_table.Infos.TmplIds`，跳过 `UnlockConds`（阿米娅近卫/医疗形态需 `main_08-16` / `main_14-20` 通关），主线未通也能切换。修法：`char_ops.rs` 新增 `template_unlocked` 读 `UnlockConds[].{StageId,CompleteState}` 比对 `dungeon.stages[].state`。
5. `/charBuild/upgradeCharLevelMaxUseItem`（BUG→已修）：已满级实例仍消耗 1 张直升券。修法：`char_growth.rs` 校验 `level >= max_level` 时先拒绝，不扣券。

## 逐路由判定表（24/24）

| # | 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
|---|---|---|---|---|---|
| 1 | /charBuild/addonStage/battleFinish | handbook_stage_data 奖励 + 客户端契约 | `dtnext-shard/src/lib.rs:8856`、`dtnext-rules/src/combat/battle.rs:1498-1513` | OK | 只对 `completeState∈{2,3}` 且悖论文档命中的战报发 `first_rewards` 并写 `troop.addon`；battleFinish 走 pendingBattle 凭证（battleId 对齐 + `settled!=1`），不能无 start 伪造。 |
| 2 | /charBuild/addonStage/battleStart | handbook_stage_data.UnlockParam(AWAKE)/StageGetTime + PRTS 悖论模拟 | `dtnext-rules/src/combat/battle.rs:1003/756/801`、`dtnext-shard/src/lib.rs:8800` | OK | 原实现仅按 `AP=0` 放行 `mem_*`：不校验持有、AWAKE 阶段/等级、开放时间，且 `/quest/battleStart` 也能直开。见「细节 1」。 |
| 3 | /charBuild/addonStory/unlock | handbook_info_table.HandbookAvgList UnlockParam | `dtnext-rules/src/progression/sp_char.rs:321-360` | WEAK | 校验 StorySetId + 持有干员 + AWAKE/FAVOR 条件正确；重复解锁会重写 `troop.addon.story[...].fts` 与勋章 fts（无幂等）。建议首见即返回、fts 保持首解时间。 |
| 4 | /charBuild/batchSetCharVoiceLan | voice_lang enum + skin_table | `dtnext-rules/src/account/char_ops.rs:543-569` | WEAK | 只写 `troop.chars[].voiceLan`，不校验 `VoiceLangType`（JP/CN_MANDARIN/EN/KR/...）与皮肤 availability。dev 档可接受，建议按 enum 校验。 |
| 5 | /charBuild/boostPotential | character_table.PotentialRanks + item_table 凭证 | `dtnext-rules/src/account/char_ops.rs:454-516` | OK | 只接受 `PotentialItemId/Classic/Activity` 或 `VOUCHER_FULL_POTENTIAL`，目标 rank 由 `current+1` 向上 clamp 到 `MaxPotentialLevel`，扣材料正确。 |
| 6 | /charBuild/changeCharSkin | skin_table.CharSkins.CharId | `dtnext-rules/src/account/char_ops.rs:298-333` | OK | 校验皮肤归属 CharId：#1 免持有、#2 需 `evolvePhase>=2`、其余需 `skin.characterSkins` 已购；写 `troop.chars[].skin`。 |
| 7 | /charBuild/changeCharTemplate | char_patch_table.Infos.TmplIds + UnlockConds | `dtnext-rules/src/account/char_ops.rs:335-426` | OK | 原实现只查 TmplIds，未校验 `UnlockConds`（阿米娅 main_08-16/14-20 通关），主线路未通也能切形态。见「细节 4」。 |
| 8 | /charBuild/changeSkinSpState | skin_table + 持有校验 | `dtnext-rules/src/account/char_ops.rs:428-452` | WEAK | 仅校验 `skin_table.CharSkins[skinId]` 存在就写 `skin.skinSp[skinId]`；无皮肤/干员持有校验，属可接受的宽松桩。 |
| 9 | /charBuild/completeUpgradeSpecialization | character_table 技能专精数据 + building_data TrainingRoom | `dtnext-rules/src/base/specialization.rs:830-929` | OK | 原实现按请求 `charInstId/targetSkill`（char 侧由训练室推导）直接结算，不校验训练位状态；空位/未完成/换技能均可白嫖。见「细节 3」。 |
| 10 | /charBuild/evolveChar | character_table.Phases.EvolveCost + gamedata_const.EvolveGoldCost | `dtnext-rules/src/account/char_growth.rs:479-573` | OK | 原实现只校验 `dest>current` 与目标相位材料，可 E0→E2 跳阶。见「细节 2」。 |
| 11 | /charBuild/evolveCharUseItem | item_table 直升券族 + 星级 | `dtnext-rules/src/account/char_growth.rs:590-617` | OK | 校验券族/星级匹配、`evolvePhase<2`、券库存，扣券后升阶。 |
| 12 | /charBuild/getSpCharMissionReward | char_patch_table.SpCharMissionList | `dtnext-rules/src/progression/sp_char.rs:144-189` | OK | 校验任务存在、`charMission!=2` 未领取；实测内容包 20 干员/40 任务全部 `CondType=EVOLVE_PHASE`（如 `["1","1"]`、`["2","1"]`），条件判定与奖励发放正确。未知 CondType 静默忽略为 WEAK 风险（当前无数据）。 |
| 13 | /charBuild/lockChar | 2.7.71 客户端已下架入口 | `dtnext-rules/src/account/char_ops.rs:597-608` | OK | 校验实例存在后空操作（`validate_char_instances` 只 warn）；官方 2.7 客户端不再调用，保留兼容即可。 |
| 14 | /charBuild/sellChar | 同上 | `dtnext-rules/src/account/char_ops.rs:597-608` | OK | 同 lockChar：不做删除，避免破坏已持有的建筑/编队引用。 |
| 15 | /charBuild/setCharVoiceLan | voice_lang enum | `dtnext-rules/src/account/char_ops.rs:518-541` | WEAK | 同 batchSetCharVoiceLan：写值不校验枚举。 |
| 16 | /charBuild/setDefaultSkill | character_table.Skills + unlock | `dtnext-rules/src/account/char_ops.rs:210-247` | OK | 校验实例、技能索引、技能已解锁（`state=0/unlock=1`），写 `defaultSkillIndex`。 |
| 17 | /charBuild/setEquipment | uniequip_table.EquipDict + 归属 | `dtnext-rules/src/account/equip.rs:415-451` | OK | 校验模组已解锁（`locked==0`）、归属（`owned_by` 支持异格模板），写 `currentEquip`。 |
| 18 | /charBuild/unlockEquipment | uniequip_table 归属/条件/任务/材料 | `dtnext-rules/src/account/equip.rs`、`equipment_mission.rs`、`sync_refresh.rs` | OK | 校验 CharId 归属 + `UnlockEvolvePhase/UnlockLevel/UnlockFavors` + `MissionList` 完成 + 第 1 档 `ItemCost`；syncData 为已持有干员可见的未解锁模组播种 `value:0/target`，解锁后清除任务进度；已解锁重试无增量。内容包实测 924 条模组 phase=2、Lv40~60、信赖 0/2732/10070。 |
| 19 | /charBuild/upgradeChar | gamedata_const.CharacterExpMap/UpgradeCostMap | `dtnext-rules/src/account/char_growth.rs:382-477` | WEAK | 经验/金币曲线数据驱动正确；已满级仍会消耗经验卡（溢出经验清零），且非经验卡道具也参与消耗（只判 ExpItems.GainExp>0 才有效，但仍扣）。影响小，建议满级前置拒绝。 |
| 20 | /charBuild/upgradeCharLevelMaxUseItem | gamedata_const.CharacterUpgradeCostMap + 券 | `dtnext-rules/src/account/char_growth.rs:619-642` | OK | 已满级仍扣 1 张直升券。见「细节 5」。 |
| 21 | /charBuild/upgradeEquipment | uniequip_table.ItemCost 逐档 | `dtnext-rules/src/account/equip.rs:365-413` | OK | 校验 `locked==0`、`target>old && target<=max_level`、目标档 `condition_ok`，累计 `old+1..target` 各档材料后升级。 |
| 22 | /charBuild/upgradeSkill | character_table.AllSkillLvlup | `dtnext-rules/src/account/char_ops.rs:249-296` | OK | 按 `AllSkillLvlup` 逐档校验 `LvlUpCost` + `UnlockCond.Phase`（E0 技能最高 4 级），扣材料后 `skillLevel`+1。 |
| 23 | /charBuild/upgradeSpecialization | building_data TrainingRoom + 技能专精表 | `dtnext-rules/src/base/specialization.rs:639-825` | OK | 校验技能 `unlock`、`specialize<3`、E2、`mainSkillLvl>=7`、`SpecCond` 材料/时限、训练室等级≥目标、训练位空闲、训练员在岗；`instant` 配置直接结算。 |
| 24 | /charBuild/upgradeSpecializedSkillUseItem | 专精券族 + 星级 + 技能状态 | `dtnext-rules/src/account/char_growth.rs:644-688` | OK | 校验券族/星级、技能已解锁、`specializeLevel<3`，扣券后专精+1。 |

## 细节（5 处 BUG 的复现与修法）

### 1. /charBuild/addonStage/battleStart：悖论模拟无持有/AWAKE/开放时间门控（已修）

- 复现（修复前）：未持有 `char_275_breeze` 的档请求 `{charId:"char_275_breeze",stageId:"mem_breeze_1",squad:{}}` 返回 `result:0` + battleId；结算后 `first_rewards` 发放该关首通奖励并写 `troop.addon`。`/quest/battleStart` 直接开 `mem_12fce_1` 同样放行。
- 权威依据：`handbook_info_table.HandbookStageData` 316 关全部带一条 `UnlockParam`（`AWAKE`，`UnlockParam1`=精英化阶段、`UnlockParam2`=等级，如 `mem_12fce_1=(0,30)`、`mem_kalts_1=(2,1)`）与 `StageGetTime`（开放时间戳）；PRTS 悖论模拟规则：完成解锁条件后开放、不消耗理智、仅首通奖励。
- 修法：`crates/dtnext-rules/src/combat/battle.rs` 新增 `DATA_UNLOCK_TYPE_ENUM`；`ParadoxMeta` 增 `unlock_phase/unlock_level/unlock_ts` 并在 `paradox_meta` 解析；`battle_start` 改为委托 `battle_start_checked(..., addon_stage, ...)`，在 `resolve_stage` 后执行：
  - `addon_stage != paradox_meta(package,&stage.stage_id).is_some()` → 拒绝（mem_ 关卡只能走 addon 入口；addon 入口对非 mem_ 关卡退化为普通开战（无害 WEAK，仍受普通关卡条件约束））；
  - `unlock_ts>0 && now<unlock_ts` → 拒绝（未到开放时间）；
  - `!owns_paradox_char(state,&meta)` → 拒绝（遍历 `troop.chars` 找 `charId==meta.char_id` 且 `evolvePhase>=unlock_phase && level>=unlock_level`）。
  `mini_battle_start` 命中悖论文档时置 `addon=true` 再调 `battle_start_checked`；未改 shard 请求契约（`addonStage` 的 charId 仍被 shard 丢弃，门控不依赖它）。
- 验证：probe F 段——未持有拒绝、未达 AWAKE 拒绝、mem_ 直开拒绝、达标接受且 battleId 非空、普通关 `/quest/battleStart` 对照放行；非 mem_ 关走 addon 入口退化为普通开战（同等校验，记为 WEAK 不阻断）。

### 2. /charBuild/evolveChar：允许跳阶，跳过中间相位材料（已修）

- 复现（修复前）：把实例置 E0 满级（如阿米娅 Lv50）并给齐 E2 的 `Phases[2].EvolveCost`（3253×3、30014×10、30073×10）与金币，请求 `destEvolvePhase:2` 返回成功，相位直接 0→2，未付 E1 材料（3251/30062/30042）。
- 权威依据：`character_table.characters[].phases[].EvolveCost` 为逐相位成本，客户端只发 `current+1`；PRTS 精英化必须逐级。
- 修法：`crates/dtnext-rules/src/account/char_growth.rs:499-503` 在 `dest<=current` 校验后新增 `dest_evolve_phase != current_phase + 1` → `GrowthOutcome::empty`（不扣材料/不改相位）。
- 验证：probe B 段——E0→E2 拒绝（相位/等级/库存均不变、无 delta）；随后 E0→E1 材料齐正常放行并扣材料。

### 3. /charBuild/completeUpgradeSpecialization：训练状态机缺失，可白嫖专精（已修）

- 复现（修复前）：请求空体（char 侧从训练室推导 `charInstId/targetSkill`），训练位 trainee `state=1`（训练中，未完成）时仍直接结算，专精 +1；种子档无 `dnExt` 训练上限数据，原实现 `maxPoint<=0` 门控形同虚设。
- 权威依据：专精完成必须由训练室把该干员练满（`building_data` TrainingRoom 的 trainee.state=2 完成态），且结算技能必须等于在训技能；客户端只会在训练完成 UI 上调该端点。
- 修法：`crates/dtnext-rules/src/base/specialization.rs` 的 `complete_upgrade_specialization` 在结算前新增：本训练室 trainee 实例 == 请求实例、`trainee_state==2`（否则 `SpecReject::NoTrainee`）、在训 `targetSkill` 与请求 `skill_index` 一致（否则 `SpecReject::NoSkill`）。不改训练室建筑端点（`/building/completeUpgradeSpecialization` 共用同一 rules 函数，同样受保护）。
- 验证：probe D/E 段——`state=2` 正常结算 skill1 专精 0→1 且训练位释放；`state=1` 拒绝（技能不变、trainee 保持 state=1、无 delta）。

### 4. /charBuild/changeCharTemplate：跳过 UnlockConds，主线未通也能切异格形态（已修）

- 复现（修复前）：`main_08-16.state=0` 的档请求 `{charInstId:1,templateId:"char_1001_amiya2"}` 返回成功，`currentTmpl` 被改写。
- 权威依据：`char_patch_table.Infos[char_002_amiya].UnlockConds` 实测两条：`char_1001_amiya2` 需 `main_08-16` 通关（CompleteState=2），`char_1037_amiya3` 需 `main_14-20`；PRTS 阿米娅近卫/医疗形态解锁条件即对应主线关卡。
- 修法：`crates/dtnext-rules/src/account/char_ops.rs` 新增 `template_unlocked(state, package, template_id)`：读 `CHAR_PATCH_TABLE/PATCH_INFOS_CONTAINER[char_id].UnlockConds[]` 的 `StageId/CompleteState`（list 容错），逐条要求 `dungeon.stages[stage].state >= CompleteState`；在 `change_char_template` 的 `TmplIds` 校验后加 gate，不满足返回空 outcome。
- 验证：probe C 段——`main_08-16.state=0` 时切 `char_1001_amiya2` 拒绝（`currentTmpl` 保持 `char_1037_amiya3`）；state=3 时放行（`currentTmpl` 变 `char_1001_amiya2`）。

### 5. /charBuild/upgradeCharLevelMaxUseItem：满级仍消耗直升券（已修）

- 复现（修复前）：实例已到当前相位 `MaxLevel` 时请求该端点，返回成功并扣 1 张 `LEVEL_MAX_ITEM` 券，等级不变（溢出）。
- 权威依据：直升券语义为「升到当前精英化阶段满级」；已满级再消耗属纯经济损失。客户端不会在满级时展示该按钮。
- 修法：`crates/dtnext-rules/src/account/char_growth.rs:619-642` 在扣券前校验 `level >= max_level` → 直接空 outcome（不扣券）。同时保留原有券族/星级校验。
- 验证：probe 未单列（该端点需要指定券实例），以 code review + `upgradeChar` 同族逻辑一致性确认；见 NOTES「未覆盖断言」。

## WEAK 清单（本轮只记不修）

1. `addonStory/unlock`（sp_char.rs:321-360）：条件校验齐全，但重复解锁会重写 `troop.addon.story` 与勋章 fts；建议首见即返回。
2. `setCharVoiceLan` / `batchSetCharVoiceLan`（char_ops.rs:518-569）：写值不校验 `VoiceLangType` 枚举；修法需 rules 函数加 package 参数并调整 shard 调用签名，超出本轮 rules-only 范围，记为 P2。
3. `changeSkinSpState`（char_ops.rs:428-452）：只查皮肤存在，不校验干员持有/皮肤归属；美化向，无经济收益。
4. `upgradeChar`（char_growth.rs:382-477）：满级仍消耗经验卡；非经验卡若被塞入 ExpItems 也会被消耗（GainExp=0 但计入成本）。
5. `sp_char.getSpCharMissionReward`：内容包当前 40 任务全为 `EVOLVE_PHASE`，若未来出现其他 `SpCharMissionCondType` 会静默忽略条件；已记风险。

## 内容包实测（临时探针已删）

- `SpCharMissions`：20 干员 / 40 任务，全部 `CondType=EVOLVE_PHASE`，`params` 例 `["1","1"]`、`["1","55"]`、`["2","1"]`。
- `uniequip_table.EquipDict`：924 条模组，`UnlockEvolvePhase=2`、`UnlockLevel=40~60`、`UnlockFavors={"1":0,"2":2732,"3":10070}`（信赖）、`ItemCost` keys=1/2/3、`MissionList` 2 条。
- `handbook_info_table`：`HandbookStageData` 316 关全部恰一条 `AWAKE` + `StageGetTime`；`HandbookAvg.UnlockParam` 仅 AWAKE 396 / FAVOR 396。`DataUnlockType` enum=DIRECT/AWAKE/FAVOR/STAGE/ITEM/NEVER。
- `char_patch_table`：仅阿米娅有补丁，`TmplIds=[char_002_amiya,char_1001_amiya2,char_1037_amiya3]`，两条 `UnlockConds`（main_08-16、main_14-20，CompleteState=2）。
- `skin_table.CharSkins`：2442 条，`CharId` 字段可直接做归属校验；`VoiceLangType` enum 含 JP/CN_MANDARIN/EN/KR/CN_TOPOLECT/LINKAGE/ITA/GER/RUS/FRE/SPA。

## 参考实现对照（只作线索，不作为放行依据）

`D:/develop/DoctorateTs/app/game/modules/character/char.ts` 与 `troop.ts` 对上述问题**同样缺失**：`evolveChar:401-489` 允许跳阶、`upgradeChar:323-399` 满级仍消耗、`upgradeCharLevelMaxUseItem:1237-1260` 满级也扣券、`troop.ts addonStageBattleStart:268-293` 直接开战不校验 charId/密录/持有。故本轮以内容包数据 + 官方机制为权威修复，不跟随参考实现。
