# 卫戍协议辅助

## 使用

更新桥 DLL 后正常启动客户端，按 F8，在插件列表选择「卫戍协议辅助」，启用插件。
Android 沿用现有插件管理器触屏入口；本轮没有验证 Android 客户端。

默认停用；启用后默认仅在看板打开时每秒采样。看板显示：

- 当前活动、回合、玩家生命、金币、商店等级、部署上限。
- 回合剩余敌人、已漏敌人数、当前扣血及当前棋盘存活单位。
- 当前存活单位的简化交战结果、各假设的估计交战耗时。
- 「刷新看板」重新采样。「复制看板数据」导出完整阵容、估算假设和可用的出怪清单。

看板底部「插件设置」可关闭自动刷新、设置 500–5000 ms 的刷新间隔，以及
30–300 秒的模型时间上限。手动刷新始终重新采样；关闭自动刷新后过期快照会明确提示，
并隐藏原来的方向判断。隐藏管理器停止后台快照与预测工作。

## 出怪预览

用本地服务会话进入卫戍棋盘后，在「卫戍协议辅助」打开「出怪预览」。
左侧列出当前及后续有数据的回合和计划数量。右侧按敌人汇总所选回合，显示游戏内图标、名称及数量；类型较多时可翻页。若客户端缺少资源，则保留名称或敌人 ID，不显示空图标。
用「上一回合」「下一回合」浏览，用「刷新清单」立即重读。
复制的数据在 `waves.rounds` 下保留完整出怪条目，包括敌人 ID、数量、类型和动作编号。

插件读取客户端已生成的 `AutoChessLevelEnemyManager.allRoundEnemyData`，从已有的
`AutoChessGameManager.instanceOrNull` 获取管理器。PC 2.7.91 元数据保留上述访问链路及
`SceneRoundEnemyData.RoundEnemy` 的字段。本地联机加载时，客户端通过 `LoadingReady` 提交基础敌波，
后续回合可收到清单更新。清单的覆盖范围取决于客户端当前缓存，额外敌人和后续事件可能改变实际出怪。
采样使用本地登录与当前回环路由双重门控，官服会话不启用出怪预览。
[卫戍协议·规程序列 I](https://prts.wiki/w/卫戍协议·规程)

## 队友监控

本地服务的卫戍协议联机棋盘中，打开「卫戍协议辅助 → 队友监控」。按席位查看队友生命、
商店等级、连接和准备状态。整备时使用游戏原有的观战入口，可看到所观战队友的棋子、
已装装备和生效盟约，并记录已同步的摆位、朝向、增减棋子和换装变化。

监控页只比较连续收到的状态，不等同于完整操作日志；不会把棋子增减推断成买卖，
也不能补记刷新间隔内未收到的变化。离开监控页或当前对局时清除本次观察，
不主动订阅观战、不存档或上传队友数据，不涉及官服会话。

## 预测的含义

**这是当前已生成单位的简化普攻消耗战估算，不是原生整场战斗模拟，也不是经过校准的胜率。**
导出结果明确包含 `scope=current-live-units-only`、`battleOutcomeAvailable=false`、
`confidence=low`。不能把模型中的清除一方等同于卫戍实际回合胜负。

模型使用当前生命、攻击、防御、法抗、攻击间隔和可读坐标，读取当前攻击能力的伤害类型。
支持物理、法术、真实伤害和基本治疗；没有成功识别的攻击类型分别按物理和法术推演。
所有单位在模型起点都视为普攻就绪；之后按固定间隔行动，同一时刻同时结算。
有完整坐标时选最近目标，缺坐标时按稳定单位 ID；这些选择不能代替游戏原生寻敌。

已知伤害类型运行基线、我方输出 0.8／敌方 1.2、我方输出 1.2／敌方 0.8 三个场景。
存在未知类型时，基线拆为全物理和全法术，共四个场景；不利／有利场景还逐击取物法伤害包络。
这些倍率只是敏感性假设，不是概率或置信区间。所有场景方向相同才显示一致方向；
结果不一致、时间耗尽或事件预算不足时不会按生命比例强判胜者。

未模拟内容包括：攻击前摇／剩余冷却、技能释放与倍率、SP、位移、射程、阻挡、闪避与随机事件、
召唤、装备和羁绊未来触发、漏怪、后续波次以及整局经营。未知类型也可能包含未识别治疗单位。
元素伤害、协战、观战、首领回合、非自身棋盘和无法核实的阶段不提供估算。
准备与结算阶段会显示可读取的回合与经济信息，本地出怪预览可读取已生成的清单。

## 数据与安全边界

- 仅使用已存在的 `BattleController`、`AutoChessDataCenter.instanceOrNull`、
  `AutoChessGameStatus.instanceOrNull`；不调用会创建单例的 `instance`。
- 从 `unitManager.allUnits` 读取，适配 `UnorderedArray` 的小写 `count`；不扫描场景创建对象。
- 当前棋盘用 `playerSide` 过滤，友敌用原生 `SideType` 判断；出现无法核实的跨棋盘或复合阵营时拒绝估算。
- 从已有 `unit.attack`／`unit.combat` 能力引用读取，优先按 Heal 类型层次识别治疗。
  普攻 `damageType` 是 protected 属性，通过具体运行时类型反射读取；失败保留为未知类型。
  同时具备两种能力时优先 attack；不推演游戏后续何时选择另一种能力。
- 不安装 hook，不替换 Update，不写战场、随机流、玩家存档或游戏网络；只显式复制时写系统剪贴板。
- 最大 64 个存活单位，最多四场景，每场景最多 4096 次单位行动；不截断阵容生成假结果。
- 非有限数值、缺失字段、异常单位标识、无效攻击间隔会明确拒绝，不沿用上一次预测。
- 切回合、棋盘视角、模式阶段、控制器／数据中心、时间回退、离场及停用时，旧预测失效。

## 当前 PC 契约依据

以 2026-11-17 本机官方 PC 2.7.91 元数据及旧反编译源码交叉核对：

- `BattleController.isAutoChessMode`、`unitManager.allUnits` 和 Entity 的 FP 数值属性存在。
- DataCenter 的 `selfPlayerData`、`currentRound`、`isMultiPlayerHelp`、`inObMode`、`inBossRound`、
  `selfPlayerIndex`、`playerViewIndex`、`battleStatus` 存在；没有沿用已移除的 `isMultiPlayerBattle`。
- `AutoChessGameStatus.instanceOrNull.inSelfBattleState` 用于交战阶段门控。
- `Heal`／`RangedHeal` 不属于 `AbstractBasicAttack` 层次，因此单独识别治疗；
  未使用含 hotfix／虚调用分派的 `GetCurrentAttackOrCombatAbility()`。
  伤害枚举取当前客户端 `Torappu.Battle.DamageType`，不硬编码内存偏移或枚举数值。
- 没有发现可直接安全调用的独立 clone／predict／simulate 入口。当前 `StartBattle()` 返回
  IEnumerator，与旧源码 void 签名不同；本插件不调用此类活动战场操作。

元数据只能确认接口存在与签名，不能代替在真实棋盘上验证所有 getter、热更新及战斗语义。

## 自动化入口

现有 MCP 桥新增 `stronghold_state {}`，返回结构化快照、模型结果、快照年龄和适用边界。
通用插件管理继续支持：

```json
{"id":"stronghold-helper","enabled":true}
```

以上参数用于 `plugin_set_enabled`；一次性操作通过 `plugin_action`：

```json
{"id":"stronghold-helper","key":"predict"}
{"id":"stronghold-helper","key":"copy"}
```

配置验证不接受动作键；`plugin_set_option` 仅用于上述持久化选项。

## 验证与交付

本轮执行定向桥构建、修改文件的 Rust 格式检查、全部桥 Lua 的语法加载、MCP 工具目录核对，
以及隔离 Lua 5.3 手工探针。没有新增仓库自动化测试。

手工探针覆盖：快照原生集合形态、反射伤害类型／治疗／元素伤害、复制导出、结构化查询、
错误输入、禁用门控、旧结果清理、过期隐藏、切回合／视角／模式／场景失效。
纯模型覆盖同步同归、零攻击超时、物法最低伤害、真实伤害、治疗不复活、稳定排序、
输入不变、非法数值、重复标识、65 单位拒绝及事件预算截断。

64 单位、四场景、每场景 4096 行动的独立 Lua 5.3 样本单轮约 8–15 ms，
仅表示纯模型本机样本耗时，不含原生快照和真实游戏整帧成本。

真实客户端棋盘的数据读取、动态能力 getter、文字布局、实际预测偏差和 Android 仍未验收，
本轮没有为验证而自动开始战斗、消耗资源或修改随机状态。不能把构建成功计为原生整场预测验证通过。

最终构建时检测到 Arknights 正在运行，因此未替换已安装 DLL，也未重载运行中的插件。
已构建产物位于 `target/debug/il2cpp_bridge.dll`；正常退出游戏后再运行下面的安全更新脚本。

```powershell
. ./scripts/env.ps1
cargo build -p il2cpp-bridge
target/debug/il2cpp-bridge.exe mcp --list-tools
# 正常退出游戏后，保留旧 DLL 备份并更新：
pwsh -NoProfile -File tools/il2cpp-bridge/loader/update-bridge.ps1
```

接入已合并；现行入口为 [卫戍协议辅助插件](../lua/builtin/stronghold-helper/main.lua)，辅助模块与入口同目录。

## 自动采集本机单人训练数据

在插件配置里启用「卫戍协议辅助 → 自动导出本机单人训练数据」后，正常进入本机私服的单人卫戍协议。无需打开看板；离开、结算或关闭选项时自动结束文件。官服、联机、协战、观战、未知模式不写入。该功能不替玩家操作，也不改变随机数和结算。

- 产物：`dtnext-recordings/stronghold-training/ark-stronghold-training-*.jsonl`（相对游戏目录），与普通战斗记录分流。可用 `DTNEXT_STRONGHOLD_RECORDING_DIR` 指定本机绝对路径；Windows 不接受 C 盘路径。点击「复制训练数据路径」或读取 `stronghold_state.training` 查看文件及写入状态。未上传外部服务。
- 格式：同一文件一个运行，`dtnext-stronghold-training/v1`。按 `seq` 排序；`run` 为身份、首轮和钩子可用性；`state` 含轮次、阶段、经济、商店、持有棋子、摆放、羁绊和原生战斗计数；每秒采样，并额外在阶段变化和观察到结算时采样。只有实际观察到同局加载后进入首轮准备才可能标记为完整。
- `action_request` 来自单人原生请求入口，`accepted="unknown"`；不能把请求当成功动作。移动、出售等没有可核实参数时只保留动作类别。动作的原生捕获时间为相对毫秒，回合是 Lua 消费回调时观察到的上下文，不应用于严格重放。
- `round_result` 仅来自原生回合结束标志及计数，`end.ending` 只来自原生结算枚举。训练筛选时单列无 `end` 或 `end.partial=true` 的样本；`state.quality`、`gap`、`missingHooks` 和回调丢弃量用于定位具体缺口。即使没有标记缺口，快照也不是完整逐帧日志。
- 字段为白名单：不写玩家 UID、昵称、队友、账户信息、凭据、请求原文或模型预测。每局最多 20,000 行，写入由后台 I/O 线程处理；磁盘或队列出错时终止当前采集，截断文件不得充当完整训练数据。
