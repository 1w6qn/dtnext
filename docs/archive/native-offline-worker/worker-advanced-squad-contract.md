# 官方 worker：录像编队与 AIRL 输入契约

日期：2026-11-15。

本页记录已安装 PC 构建的离线元数据／原生方法，以及独立 IL2CPP host 中执行的纯托管探针。
未附加到正在运行的游戏，未读取账号存档，未启动 Unity、场景、AIRL driver 或战斗。
探针的 `char_owned_probe`／`owned_skin` 等是本地哨兵值，不是可用角色或新生成的战斗结果。

## 直接结论

`Journal.squad` 不能作为 AIRL 的 `squadJson` 使用。实际 AIRL plain converter 会接受这种 JSON，
但把角色关键字、等级、精英阶段、潜能、信赖和技能等级保留为默认值。这个失败不会自然表现为
JSON 解析报错，因此需要在进入战斗前显式转换与验证。

存在官方 `DataConvertUtil` 编队转换方法，但它依赖玩家模型、UI slot、静态 DB 和当前角色数据，
其原生方法体不是一个仅凭 `Journal.squad + {instId: charId}` 即可无损完成的离线转换器。
当前应保留 worker 请求中的原始 Journal；不能因补上了 JSON 形状就宣称回放已可执行。

## 真实的 AIRL JSON 边界

`AIRLBattleLoader._DoLoad` 使用 `Torappu.DB.IConverter.Deserialize<T>(ConverterInput)`。
`ConverterInput` 是包含 `text:string`、`bytes:byte[]` 的值类型；此处从桥的 JSON 字符串构造
`ConverterInput.text`。早期证据文件将它简写为 `Deserialize<T>(string)`，实际托管签名应以这里
的反射结果为准。

已解析的泛型实参：

| 桥字段 | 实际目标类型 | 原生元数据槽 RVA |
|---|---|---|
| `levelJson` | `Torappu.LevelData` | `0x8bd9830` |
| `squadJson` | `Torappu.AdvancedCharacterInst[]` | `0x8bd95e8` |
| `runeJson` | `Torappu.RuneTable.PackedRuneInput` | `0x8bda158` |

第三个槽的编码值 `0xc0093ecf` 对应 method spec 302951、method definition 43686、
generic inst 30190；实参类型定义下标 5186，即嵌套的 `RuneTable.PackedRuneInput`。

AIRL 的 `get_plainTextConverter` 在本构建返回 `Torappu.DB.JsonNetConverter`。独立 host 已使用
该实际 converter 的 `Deserialize<AdvancedCharacterInst[]>(ConverterInput)`，而不是 JS
替代解析器或自行编写的字段赋值函数。

## AdvancedCharacterInst 的字段与录像的对应关系

继承关系是 `AdvancedCharacterInst -> CharacterInst -> System.Object`。

| JSON 字段 | 类型／来源 | 已证实边界 |
|---|---|---|
| `inst.characterKey` | string，明确的 `charId` | 录像 `CharInfo` 没有该字段；只接受显式映射，不能从皮肤／技能名猜测 |
| `inst.level` | int，录像 `level` | 必须嵌套在 `inst` 内 |
| `inst.phase` | `EvolvePhase`，录像 `phase` | 当前原生枚举 0、1、2、3 分别是 `PHASE_0..3` |
| `inst.potentialRank` | int，录像 `potentialRank` | 保留原值 |
| `inst.favorPoint` | int，托管字段实际名 `favorBattlePhase` | 字段有 `JsonProperty("favorPoint")`；不要把录像值当账号原始信赖点重新查表 |
| `inst.playerInstId` | int，录像 `charInstId` | 带 `JsonIgnore` 和 `NonSerialized`，JSON 读入会保持 0；需在受控托管对象上恢复并验证 |
| `skillIndex` | int，录像 `skillIndex` | 顶层字段；保留原值 |
| `mainSkillLvl` | int，候选来源为录像 `skillLvl` | 是提供给 `SkillDB.TryGetSkill` 的有效等级；不能把专精等级 8..10 截成 7；完整 DB 转换尚未执行 |
| `skinId`、`tmplId` | string，录像同名字段 | 顶层字段；保留原值 |
| `uniEquipIds` | `{key:string, level:int}[]` | 录像只有单个 `uniequipId/uniequipLevel` 快照，不能把该数组当账号所有已解锁模组 |
| `showSpIllust` | bool | 录像未保存；原生转换会从皮肤状态计算，战斗相关性未在本次验证 |
| `masterInfos` | `{masterId:string, level:int}[]` | 录像未保存；原生 `_ConvertInternal` 实际读取它并查 `CharMasterDB`，不能一概声称可无损补空 |
| `overrideSkillBlackboard`、`overrideTalents` | 自定义数据 | 录像 `CharInfo` 未保存，适用场景需另行核实 |

`isAssistChar` 不属于 `AdvancedCharacterInst`。`ConvertToBattlePlayerData` 的真实签名另有
`assistChar` 参数，AIRL loader 的调用处为 `null`；因此含助战的录像不能仅把所有成员塞进
一个普通 slots 数组后声称语义保持不变。

原生字段证据：`CharacterInst.mainSkillLvl` 偏移 `0x34`。`_ConvertInternal` 在
`0xb0b71e` 读取它，`0xb0b731` 调用 `SkillDB.TryGetSkill`。录像记录则在
`BattleLogger.LogSquadAndRandomSeed` 的 `0x743bdf` 读取 `mainSkill.level` 并写入
`CharInfo.skillLvl`。这支持有效技能等级的候选映射，但没有代替完整角色 DB 的运行验证。

`inst.playerInstId` 的丢失并非纯显示问题：`_ConvertInternal` 在 `0xb0bb36` 读取它，随后
调用 `_GetUniqueIdByPlayerId`。准确的 replay 操作 ID 对齐仍需在完成战斗初始化后验证。

## 已执行的最小 JSON 探针

输入都是无账号关联的本地哨兵，结果见 `tmp/worker-advanced-squad-json-results.json`：

1. 把 `charInstId/charId/level/phase/favorBattlePhase/potentialRank/skillLvl/uniequipId` 放在
   原始录像那样的顶层。解析成功，但实际得到 `characterKey=null, level=0, phase=0,
   favorBattlePhase=0, potentialRank=0, playerInstId=0, mainSkillLvl=1`。
2. 改用 `inst.characterKey/level/phase/favorPoint/potentialRank`、顶层 `mainSkillLvl` 和
   `uniEquipIds`。解析后哨兵值完整进入这些字段：level 40、phase 2、favorBattlePhase 100、
   potentialRank 5、mainSkillLvl 10、一个模组；即便 JSON 明确提供 `inst.playerInstId=123`，
   托管字段仍为 0。
3. `Deserialize<PackedRuneInput>` 拒绝裸 `[]`，接受 `{"runes":[]}`。这只验证根 JSON 形状，
   未调用 rune 初始化，也未把空 rune 当成真实录像规则。

复现：

```powershell
python tmp/headless-native-owned-probe.py tmp/worker-advanced-squad-reflection.lua
python tmp/headless-native-owned-probe.py tmp/worker-advanced-squad-json-probe.lua
```

这些命令创建独立 host 并在 finally 只终止它自己的 Popen 进程；不接受目标 PID。

## 官方现成转换的有界检查

元数据返回值搜索共找到 17 个返回 `BattlePlayerData` 或其列表的方法；排除 xLua delegate、
property、Duplicate 和活动特化后，相关入口如下：

```text
DataConvertUtil.CreateBattlePlayerData(BattleStartController.BattleStartOption)
  -> DataConvertUtil._GenBattleSlotsWithPlayerData(
       SquadItemStruct[], PlayerDataModel, List<BattleLogger.CharInfo>, bool isAutoBattle)
  -> DataConvertUtil._GenCharInstWithPlayerData(
       SquadItemStruct, PlayerDataModel, List<BattleLogger.CharInfo>, bool isAutoBattle)
  -> BattleDataConverter.ConvertToBattlePlayerData(...)
```

`BattleStartOption.squad` 确实是 `List<BattleLogger.CharInfo>`。但是公开入口在 `0x278a9cc`
主动读取 `PlayerData.instance.data`，因此不能当作 worker 的无状态转换 API 调用。

私有 helper `_GenCharInstWithPlayerData`（`0x2799770..0x2799e20`）的依赖已从原生体确认：

- `0x27998a0..0x279990d` 读取传入 `playerModel.troop.chars`，并经 UI slot 的
  `cardModel.chrInstId` 查当前 `PlayerCharacter`。
- `isAutoBattle` 分支在 `0x27999f0..0x2799a3f` 匹配传入 `CharInfo.charInstId`。
  匹配后 `0x2799cae..0x2799d2c` 取出录像的模组 ID／等级，随后回到公共构建路径。
- 等级、精英阶段、潜能仍从当前 `PlayerCharacter` 读取（`0x2799ae3..0x2799b09`）；
  `0x2799b32` 查 `FavorDB.GetFavorBattlePhase`，`0x2799bb5` 调
  `CharacterUtil.LoadCharUISkinState`，`0x2799c0d` 调 `PlayerCharacter.GetFinalSkillLvl`。
- 方法存在 xLua hotfix 分支；没有加载对应官方 Lua 的纯 managed host 只代表原生 fallback，
  不能把 fallback 的行为冒称完整现行客户端行为。

因此显式 `{instId:charId}` 字典不足以安全调用该官方 helper。本次没有为了让调用返回成功
伪造完整玩家数据或 stub DB。下一步应在资源／DB／官方 Lua 就绪后检查正式回放路径如何应用
完整快照，或实现明确校验、恢复实例 ID 的本地对象转换，再用真实回放验证等价性。

`AutoBattleConvertUtil` 的有界方法列表包含压缩、解压、迁移、VerifyBattleLog、CreateBattleLog
以及活动附加信息提取；本次未发现它提供纯 `Journal.squad -> BattlePlayerData` 转换。
这一结论仅覆盖上述元数据及相关 helper 原生调用，不排除官方 Lua 有额外转换。

## rune 与 game mode

`Journal.runeList` 的真实类型是 `List<string>`，不是完整 `RuneData`。而 AIRL 需要：

```text
PackedRuneInput.runes: List<PackedRuneData>
PackedRuneData: id, points, mutexGroupKey, description, runes: List<RuneData>
RuneData: key, selector, blackboard
```

因此非空录像 rune IDs 还需要对应版本的本地 rune 表解析成原生规则。不能将字符串 IDs 包成
`{"runes": journal.runeList}` 就当作完成转换。`LevelData.runes` 也有独立意义，不能混为一类。

`RestartGame` 的 `gameModeType` 参数虽然声明为 Int32，原生构造 `GameModeMeta` 时取低字节。
反射枚举中 DEFAULT=0、ROGUELIKE=1、MULTIPLAYER=2，后续活动枚举延伸至 ARK_DEX_CAPTURE=26。
worker 应校验确定模式而不是依赖截断；原始 Journal metadata 没有该模式字段。
AIRL 调用 `ConvertToBattlePlayerData` 时 difficulty 固定传 1，即 NORMAL；这不代表其他难度
录像可以自动映射为普通难度。

## 证据索引与未完成事项

- `tmp/worker-advanced-squad-reflection.lua`／`-reflection-results.json`：字段、属性、真实参数、枚举。
- `tmp/worker-advanced-squad-json-probe.lua`／`-json-results.json`：实际 AIRL converter 的纯托管哨兵测试。
- `tmp/worker-advanced-squad-field-offsets.json`：原生字段布局交叉验证。
- `tmp/worker-advanced-squad-converters.txt`／`-logger.txt`：选定原生方法和日志字段来源。
- `tmp/worker-advanced-squad-playerdata-returners.json`／`-related-0..2.json`：有界官方转换 API 搜索。
- `tmp/worker-advanced-squad-official-replay-converter.txt`／`-official-slots-converter.txt`／
  `-official-char-converter.txt`：官方现成转换的明确依赖。

尚未完成：角色 DB 转换的端到端等价验证、官方 Lua hotfix 初始化、助战分流、实例 ID 与 replay
操作的实际对齐、非空 rune IDs 的规则解析、模式／难度选择，以及任何一帧真实战斗执行。
本页没有改变 prepare-replay 的 ready 定义，没有启用 checkin provider，没有生成 BattleStats。

## 2026-11-30：Windows 2.7.91 能力复核

本次在隔离的 Null Graphics Unity worker 执行了只读反射脚本，没有启动 AIRL driver、打开网络、切场景或执行 tick。阶段用既有 V079 本地资源，GameAssembly 与本机 2.7.91 文件逐字节一致（SHA-256 为 `cf7956bf88a61986859ef55c026d231713e2d12cf69ffd9a19779ab491cf76ff`）。

```powershell
python -B tools/il2cpp-bridge/worker/run-probe.py --stage tmp/beta59-native-20261121/candidate-stage-corrected --script tools/il2cpp-bridge/lua/worker/airl_capabilities.lua --output tmp/airl-capabilities-291-new --owned-process-exit --timeout 20
```

| 来源 | 核实内容 | 不代表 |
| --- | --- | --- |
| 2.7.91 实际 worker 反射 | `AIRLBridge` 暴露 `RestartGame(string,string,string,string,int)`、`ManualFrameTick(object)`、`GetGameFixFrameCount() -> uint`、`GetGameDataSample() -> object`、`GetLog() -> string`；loader 私有 getter 返回 `JsonNetConverter` 和 `airl_battle_scene`。 | 方法存在不等于能跑。空 worker 的已检查 AIRL hotfix 槽未绑定，未安装完整游戏生命周期。 |
| 2.7.71 方法体与本地输入契约 | `RestartGame` 会进入 `airl_battle_loader`；loader 输入是 LevelData、`AdvancedCharacterInst[]`、`PackedRuneInput`，不是录像中的 squad。旧版反编译的公开 `ManualFrameTick` 只显出 hotfix 分派；不得据此猜测 2.7.91 的参数形状或语义。 | 不用旧版反编译补写新版本字段，不把 `GetLog` 当完整 `BattleStats`。 |
| 2.7.91 staged `globalgamemanagers` 及 V079 manifest | UnityPy 读 BuildSettings 的 14 个场景，有普通 `battle_loader`，没有 `airl_battle_loader` 或 `airl_battle_scene`；同版资源 manifest 也没有这两项。 | 未证明其他版本、开发分发包或附加资源没有 AIRL 场景。 |

### 对卫戍协议接入的影响

`AIRLBridge` 是客户端已有的战斗采样接口，可参考它的输入和逐帧语义，但这份已安装构建不能直接复用其完整场景链。原生探针另确认 `AutoChessGameManager` 和独立的 `AutoChessLevelEnemyManager`，后者暴露 `Init(SceneRoundEnemyData)`、`GetRoundEnemies(int)`、`GenerateSelfBattleEnemyData(LevelData,List<SelfEnemyInfo>)`。这些是卫戍协议自己的敌波入口；普通关卡的 `StageDB`、录像 Journal 或一次 AIRL 方法调用不能替代它的模式初始化。

推荐继续用已有隔离 worker，单独初始化 AutoChess 正式地图、阶段状态和同版资源。先用**空棋盘、第一回合、固定敌波**验证真正开始、原生帧递增和自然结算，再加入一个可部署的干员。验收必须保存实际有序敌波、逐实例击杀/漏怪和回合前后生命；与 Rust 环境的同一轮 `battleKey` 核对，匹配后才能调用 `reportBattle`。带部署时还需核对坐标、朝向、等级、技能、装备和运行顺序。中断、缺报和映射不一致应停止该回合，不生成标签。**截至本次仅证明托管能力和资产缺口，没有产出卫戍协议原生战报，也没有将它登记为训练战斗后端。**
