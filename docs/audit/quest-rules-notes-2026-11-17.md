# `/quest` 非战斗规则复核（2026-11-17）

本文记录本轮 `crates/dtnext-rules/src/combat/quest.rs` 的局部复核，保留此前剧情首通、主线记录、牛关领奖的已实施修复。网络、WAL、构建和隔离环境/真实客户端的本轮结果由统一审计报告记录；本文不把静态核对记作运行验证。

## 依据与确认缺口

客户端依据为 `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp`。内容包为 `data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`；只读查看同源官方转换语料 `D:/develop/DoctorateTs/data/excel/{stage_table,activity_table}.json`，并核对包内 manifest/schema 的容器和字段。

1. `Torappu/PlayerSquadMemberProto.cs`、`PlayerSquadTmpl.cs`、`RequestSquadSlot.cs`：普通槽的 `charInstId`、`skillIndex` 是 C# int，`currentEquip` 是 string；模板字典值为 `{skillIndex:int,currentEquip:string}`。`RequestSquadSlot.ShouldSerializeS_skillIndex/currentEquip` 说明模板模式下基础字段可省略。旧规则却把任意 `tmpl` 对象原样落档，例如 `{tmpl:{bad:1}}` 可进入强类型存档；错误的标量字段还会被静默当缺省值。
2. `SquadFormationRequest.slots` 是 `RequestSquadSlot[]`，`PlayerSquad.slots` 是槽位数组。参考存档 `D:/develop/ref/LocalArknights/responseFromHy.json` 的编队含 6 个对象和 6 个 null；`user.json` 也使用 null 填充未占位置。旧解析器在合法空槽处报“缺少 charInstId”。参考存档只用于结构印证，不充当当前官服会话抓包。
3. 包内 `activity_table.HiddenStageData` 索引恰有 2 条：`act19side_s01`、`act19side_s02`，各定义 2 项 Missions。`StageDataUtil.CheckHiddenStageEntryShow` 要求 `ShowStageId` 的状态大于 PLAYED；`Torappu.UI.HiddenStage/HiddenStageViewModel._GenMissionViewModel` 读取既有 `MissionCalcState`，以 `value >= target` 计算 complete。`PlayerHiddenStage` 持久模型为 `missions` 与 `unlock`。旧接口只查关卡存在，故普通关及未完成隐藏任务都能确认 unlock。
4. `mainline.cache` 旧归一化把缺失/非正 count 转成 1，故坏缓存可以凭空增加物品。旧规则还在发货前清空缓存，发货中途错误可能同时留下已发奖励与被清空缓存。
5. 当前官方转换语料中，11 个带 `s_extraInfo` 的 `spst_*` 关均恰有 1 组。现行牛关固定取第 0 组没有本版本的错组实证，不据历史 WEAK 文字臆造多组选择规则。既有逐关主线记录和牛关 fts/rts 修复见 [2026-11-15 报告](quest-reward-alignment-2026-11-15.md)。

## 本轮局部修改

- 编队保留 null 空槽与原位置；总槽位最多 12，非空槽位的 charInstId 不得重复。非空槽及模板按客户端类型校验，整数限 C# int 范围；模板仅落档 `skillIndex/currentEquip`，去掉任意额外键。非空 `currentTmpl` 必须有对应模板项。空技能缺省与 `-1` 保持兼容。
- 编队名拒绝全空白输入。成功编队/改名连同任务事件先在 `PlayerState::fork` 上执行，全部成功才提交。
- 隐藏关只接受官方 HiddenStageData 项；已解锁请求幂等；未解锁时要求入口已通关、既有 missions 数量与官方一致且每项正 target 已达成，只改 unlock，保留任务/未知字段。普通关、缺任务、空任务、部分任务和非法进度均拒绝且不写档。
- 缓存缺失/非整数/非正 count 作为坏条目跳过，合法缓存继续发放。缓存发放与清空、剧情关状态/解锁/奖励、牛关领奖、整次主线记录批量发货均在 fork 中完成后提交，错误不泄漏部分变更。

`parse_slots` 的返回形状现为 `Vec<Option<SquadSlot>>`，仓库内只有 `squad_formation` 调用；`squad_formation/change_squad_name/unlock_hide_stage` 等对外规则签名不变。新 WAL 的结果型持久化和旧 WAL 的隔离入口见下文，不能让历史输入自动套用新校验。

## 集成交接与验证边界

已做：按客户端成员/方法读取、包内索引与 schema 核对、官方语料和参考存档结构核对；仅对 `quest.rs` 执行 rustfmt，局部 `git diff --check` 通过。未在子任务重复运行构建、HTTP、原生客户端或 WAL；由主线程集中验证。没有新增自动化测试。

建议统一请求批次至少包含：保留中间及尾部 null 的成功编队；13 槽（包括全 null）、重复干员、`tmpl` 标量值、错误 skillIndex/currentEquip 类型、超 int 范围和未知干员拒绝；合法模板去除未知键；全空白名字拒绝；普通关/未知关/缺任务/部分任务隐藏解锁拒绝；2 项正 target 满值且入口通关时成功并保留 missions，重复请求空 delta；混合合法/非正 count 的缓存仅发合法部分、重复为空；缓存先含合法 GOLD 后含未知 CHAR，发货报错时缓存和余额均不变。

当前规则没有从战斗战报生成 `dungeon.hideStages[*].missions` 的生产器；不能把本次 unlock 资格校验称为“从零完成 DV 隐藏任务”的端到端实现。当前包隐藏任务的 UnlockTemplate 为空、UnlockParams 为 null，仅公开文案要求特定机甲击杀或不击败多萝西，不能把普通三星通关伪造为已满足这些条件。主线程需结合战报/客户端证据决定后续事件接线或如实记录缺口。

`SquadFormationRequest.changeSkill` 的客户端声明和 UI 对 defaultSkillIndex 的比较已经确认，但方法反编译不足以还原其服务端副作用，本轮不根据名称擅自改变干员默认技能或其他编队。外层若仍忽略该输入，应在统一报告中保留这一证据缺口。

## 隐藏任务可用字段复核

包内 schema `clz_Torappu_ActivityTable_ActivityHiddenStageUnlockConditionData` 的完整字段为 `UnlockStageId/UnlockTemplate/UnlockParams/MissionStageId/UnlockedName/LockedName/LockCode/UnlockedDes/TemplateDesc/Desc/Riddle`。没有独立 missionId、敌人 id、计数事件类型或事件参数数值字段。

| 隐藏关 / 任务序号 | LockCode（展示码） | UnlockStageId | MissionStageId |
| --- | --- | --- | --- |
| act19side_s01 / 0 | 01 | act19side_tr01 | act19side_03 |
| act19side_s01 / 1 | 02 | act19side_04 | act19side_05 |
| act19side_s02 / 0 | 03 | act19side_05 | act19side_06 |
| act19side_s02 / 1 | 04 | act19side_06 | act19side_07 |

上述 4 项的 `UnlockTemplate` 都是空字符串，`UnlockParams` 都是 null；`TemplateDesc` 只含未代入的文案占位符，例如“单位 {2}(Array) 触发事件 {3}(Array) 至少 {4} 次”。`Desc` 虽能表达机甲/多萝西要求，但不能由文案解析出稳定的敌人 id、事件、目标值或对战报的绑定。`MissionStageId` 和任务数组下标可以确定“在哪关、哪一任务”，不能证明“特殊条件已达成”。因此当前数据足以做 unlock 确认前的身份/既有完成态校验，不足以有据新增战斗事件求值器。既有 missions 的 target/value 也只是历史存档事实，本轮没有据此认证其产生过程，更不会重新写 target 来制造完成。

## changeSkill 证据分级

- **确定**：`SquadFormationRequest.changeSkill` 声明为 bool，并使用 `BoolToIntJsonConverter`。转换器 `ReadJson` 的可恢复代码为 `Extensions.Value<int>(JToken.Load(reader)) != 0`，即整数零为 false、非零为 true；其 WriteJson 方法体未完整还原，不能仅凭残缺 IL 证明所有写出细节。现有数值 wire 输入与该声明相容。
- **有线索但不足以规定副作用**：`SquadHomeState._ParseSquadFormationRequest` 在组装槽位时读取 `PlayerCharacter.GetDefaultSkillIndex()`，最后设置 changeSkill。可合理推断此标志与所选技能相对默认技能的变化有关；缺失的比较和聚合控制流仍不足以确定 true 时是否更新默认技能、只记任务/遥测、或影响其他编队。
- **参考实现不能补足**：DoctorateTs 的 routes/schema 声明并传入该字段，但 `character/troop.ts::squadFormation` 的参数和函数体只使用 squadId/slots，没有消费 changeSkill，故其现行行为是忽略，不构成官服副作用证据。当前官方 mission_table 中也未发现可直接绑定该标志的 ChangeSkill 模板。

## 旧 WAL 最小兼容边界

主线程已将新非战斗写入切为 `questVersion=2` 的分区结果型 WAL，只有 append_checked 成功后发布 prepared state；重放新日志直接应用已记录的变更分区。旧记录无版本且只含请求，无法从记录本身区分历史请求成功或拒绝。

本轮校验收紧会改变 4 类**旧成功**记录，故提供 `dtnext_rules::quest::legacy` 下的 `squad_formation/change_squad_name/unlock_hide_stage/mainline_cache`，只供无版本旧分支：

| 旧 op | 本轮漂移风险 | 兼容入口行为 |
| --- | --- | --- |
| OP_SQUAD_FORMATION | 超 12 槽、重复干员、超 int、错误字段类型的旧缺省归一、任意 tmpl 或缺对应模板现在会拒绝/改写 | 沿用本轮前的解析和写入形状，仍校验编队/干员存在；null 槽当时会被拒绝，旧日志仍拒绝，不因新解析器接受 null 而误执行历史失败请求 |
| OP_CHANGE_SQUAD_NAME | 历史空白名字原可成功，现在会拒绝 | 不增加 trim 校验，沿用旧写名及任务事件 |
| OP_UNLOCK_HIDE_STAGE | 历史普通关或未完成隐藏任务原可成功标 unlock，现在会拒绝 | 只按旧 StageTable 存在性校验，未知关仍拒绝 |
| OP_GET_MAINLINE_CACHE | 缺失/非正 count 旧规则按 1 发放，新规则跳过 | 保留旧数量归一化；成功发货结果和清空结果保持一致 |

OP_FINISH_STORY_STAGE、OP_GET_COW_LEVEL_REWARD、OP_GET_MAINLINE_RECORD_REWARDS 本轮只增加 fork 后提交，没有改变基线规则的完整成功结果，继续调用现行规则即可。fork 兼容入口不重现当时失败请求留下的部分发货/写入；这符合本轮“不恢复历史错误副作用”的范围，但不声称能逐字还原所有旧错误日志。2026-11-15 以前未版本化牛关/主线奖励语义也无法仅从输入辨别，本轮不新增自动补偿。旧 helper 需保留到旧请求型日志均由检查点覆盖且不再需要恢复时移除，新请求不得走 legacy。
