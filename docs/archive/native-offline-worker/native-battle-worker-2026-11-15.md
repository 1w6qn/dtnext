# 官方战斗引擎无渲染执行：可行性与 checkin 接入边界

调查日期：2026-11-15。目标为 `D:/develop/checkin` 使用官方原生战斗逻辑，
给定战斗录像和必要的版本／数据上下文，输出实际执行得到的战斗统计。

同日后续进展：用户提供了完整 MD5 与官方 integrity 一致的 global f1 支持包。
现已通过真实 Null 图形设备、OS 主线程、原生对象跨帧与隔离路径验证；
报告 `tmp/worker-global-user-probe-16-bootstrap-ready/result.json` 标记
`unityBootstrapReady:true`。后续本地 manifest、60 张 DB、原始 1-7 场景图、官方 LevelUtils
关卡加载和七人原生编队转换均已通过；真实 inited 已为 true。
最新已完成普通1-7完整原生回放：4403 ticks后自然胜利，新统计为41击杀、HP10、146.766525秒，
队列0/0、无缺失资源或托管异常。正式执行器和独立checkin离线API／CLI均已实现。
最新操作和分层状态见 `worker-local-resources-bootstrap.md`，下文保留前序调查证据。

## 当前结论

已完成限定构建／普通1-7的“原始Journal → 官方战斗完整运行 → 新BattleStats”执行器，
命令见 `worker/README.md`。仍需完整Unity运行时和原始场景／资源图，使用Null图形设备；
不能将GameAssembly.dll直接当作没有Unity依赖的纯函数库。其他关卡、活动与额外规则未泛化。

可行性需要分别验收：

| 目标 | 本轮证据／状态 |
| --- | --- |
| 读取官方类型、方法、布局 | 已完成，离线元数据与独立宿主反射相互核对 |
| 不启动游戏，运行官方 RNG | 已有原生回归验证 |
| 不启动 Unity，构造 BattleController 托管对象 | 独立宿主探针成功；未代表场景有效 |
| 不启动 Unity，创建原生 GameObject | 独立宿主明确失败，缺失 Unity 对象创建 icall |
| 不初始化图形设备，但保留 Unity 运行时 | 已验证Null设备、完整1-7回放和原生统计 |
| 一个真实录像产生原生完整 stats 对象 | 已通过，战斗数值／计数和有效Legacy RNG一致；保留会话字段、idList顺序及原录像时长差异 |
| checkin 调用原生 worker | 已新增显式离线API／CLI；默认线上combat仍保持原路径 |

本地 UnityPlayer.dll 的文件版本为 2021.3.39.0，产品版本 2021.3.39f1。
Unity 2021.3 官方文档中，`-nographics` 与 `-batchmode` 配合使用时不初始化图形设备；
这不保证游戏自身的启动、SDK、资源、场景和回放入口会自动工作。
文档：`https://docs.unity3d.com/2021.3/Documentation/Manual/PlayerCommandLineArguments.html`。

## 已找到的原生执行边界

当前 PC 客户端有以下真实方法，而非计划中的自定义 API：

~~~text
BattleController.LoadAutoReplayGame(
    List<BattlePlayerData>, LevelData, MapData, Journal, Difficulty)
BattleController.StartGame()
BattleController.ManualFrameTick(FrameData, bool)
BattleController.OnTick()
BattleLogger.AchieveStats(BattleController) -> BattleStats
BattleLogger.AchieveJournal(BattleController) -> Journal
~~~

GameModeMeta 还有 `isDeterministic`、`allowManualTick`。
这些字段和入口支持继续调查确定性手动推进，但单凭方法存在不能证明所有模式均可脱离引擎。
实现必须保留原生模式、固定 tick、输入顺序、LegacyRandom 以及 PRD 等状态，
不能以 TS 近似算法或按录像已知击杀数修正来替代原生执行。

独立宿主的实际反射继承链为：

~~~text
BattleController
  -> SingletonMonoBehaviour<BattleController>
  -> UnityEngine.MonoBehaviour
  -> Behaviour -> Component -> UnityEngine.Object
~~~

BattleInitializer 同样来自 SingletonMonoBehaviour。
实际创建 GameObject 的隔离探针返回：

~~~text
System.MissingMethodException:
UnityEngine.GameObject::Internal_CreateGameObject(
    UnityEngine.GameObject, System.String)
~~~

这说明裸 IL2CPP 宿主没有注册 Unity 对象创建能力。
不能用空 GameObject／资源／伤害方法 stub 的“成功退出”证明官方战斗已复现。

进一步核对的原生初始化路径为：

~~~text
LoadAutoReplayGame
  -> _PreLoadGameInternal
       -> LoadCamera
       -> _factory.CreateTimeline
  -> _LoadGameInternal
       -> _InitCameraAndMapEffects
       -> Map.Init
       -> _InitTilesAndWidgets
~~~

BattleFactory 还按资源创建 Character、Enemy 和 Tile。
这条初始化链解释了为何仅有托管控制器和手动 tick 方法仍不足以执行战斗。
不能据此断言所有逻辑均必须绘制；需要验证的正是“引擎对象／资源存在，但图形设备不初始化”的路径。
相邻元数据方法地址界定的反汇编区间可能包含填充或邻接代码，
证据仅使用已核对的入口调用链，不将整段所有 call 都当作可达依赖。

## 录像之外仍需的数据

Journal 包含 metadata、squad、logs、randomSeed、runeList。
它不是完整关卡或全数据快照。原生入口另需 LevelData、MapData 和 BattlePlayerData。
LevelData 还涉及地图、选项、路线、敌人／enemyDbRefs、波次和预置对象。
干员、技能、天赋、模组、敌人和 Prefab 数据必须与被执行客户端版本匹配。

checkin 的 Squad 快照含 charInstId、皮肤／模板、技能、等级、精英阶段、潜能、信赖战斗阶段、
助战标记和模组等，但不含 charId。需要明确的实例 ID → charId 映射，
不能仅因 skillId 或皮肤名看起来可解析就盲猜。

已核实的本地真实样本：

- 录像：`D:/develop/checkin/.cache/replay-pull/1w6qn/main_01-07.b64`。
- 原始关卡：`D:/develop/checkin/.cache/ark-data/levels/obt__main__level_main_01-07.json`。
- 录像层事实：7 人、11 操作，standardPlayTime=146.599854，41 杀、0 漏，生命 10。
- levelId：`Obt/Main/level_main_01-07`。
- 时间戳为秒，范围约 0.466666222～127.799881。

以上只表示输入录像里的记录已读出，不表示本轮已重新执行得到相同结果。
原始关卡 JSON 也不能代替其余客户端资源和数据库。

## checkin 的实际接入位置

已读源码：

- `src/protocol/models.ts:97`：BattleLog／Journal 结构；`:142`：Squad。
- `src/protocol/crypto.ts:81`：decodeBattleReplayInput，支持 ZIP、base64 和 BattleLog JSON。
- `src/tasks/combat.ts:819`：getBattleReplay；`:867`：现有同步模拟装配。
- `src/domain/battleData.ts:162`：deriveBattleEntry；`:370`：buildBattleData。
- `src/core/config.ts:656`：BattleLogEntry；`src/domain/battleDataValidation.ts:97`：结构校验。

建议新增异步 provider，让原始 BattleLog 进入隔离原生 worker，
由 worker 返回完整原生 stats、实际结果／tick／fixedPlayTime、客户端和数据版本、运行诊断。
不要先降格成现有 SimBattleResult，否则会丢失高级统计和属性快照。

接口边界的设计应为：

~~~text
原始 BattleLog
  + charInstId -> charId 映射
  + 同版本 LevelData / MapData / 战斗数据与资源
  + worker 运行上限
      |
      v
官方原生回放 + 固定 tick 推进
      |
      v
原生 BattleStats + GameResult + tick/fixedPlayTime + 版本/诊断
      |
      v
checkin 现有任务/协议层加入 battleId、access、现场时间等，再生成请求 payload
~~~

独立 worker 不需要账号密码、登录 token 或提交战斗结算的权限。
当前 GameAssembly 是 Windows x64 客户端；Linux 部署的 checkin 不能直接加载此 DLL，
应将 Windows 执行器作为独立进程／服务边界，而不是伪装为可跨平台的 Node 模块。
协议和并发隔离属于后续实现设计，本轮没有部署服务。

`battleData` 还应区分两个层次：

1. 统计条目：`{stats,isCheat,completeTime}`。
2. 结算明文 payload：额外含 battleId、completeState、killCnt、validKillCnt、platform 等。

录像本身不包含本次新战斗会话的 access 和现场 begin/end。
这些值以及网络加密留在 checkin 的 task/protocol 层，不应从旧录像伪造。
isCheat 的来源／序列化也须按真实协议边界验证，不能用占位值冒充官方生成。

## 不能复用为原生证明的既有路径

checkin 当前有 V4/V5 纯 TS 无渲染模拟器；它们是规则重建，并非官方原生执行。
V4 的 align 会记录 fabricatedKills/fabricatedDamage/flippedKills，
其对齐结果不能作为官方引擎复现成功的证据。
V5 当前 DotNetRandom 使用 0／21 游标，也不是本轮已验证的 LegacyRandom 0／31 活动状态。

另外发现线上 `src/tasks/combat.ts:1932` 的 replayOps：

- 将所有 timestamp 除以 1000，而本地真实样本是秒。
- op1 当 skill、op2 当 retreat；离线 truth-replay 工具与样本表现为 1=撤退、2=技能。

未来原生接入必须直接使用原始 Journal，不经过该转换。
这是已有 TS 路径的问题，本轮没有顺手更改线上作战或提交逻辑。

仅从录像 metadata 推导 stats 时，敌人、技能和属性等富字段仍不完整；
该样本在完整结构校验中会出现 ENCOUNTER=0 小于击杀数 41。
“能解压录像”“已知录像结果”和“引擎实际执行成功”必须分开验收。

## 交付验收门槛

下一阶段最小成功条件是：在隔离、无图形设备的工作进程中，
不登录、不提交网络结算，以同版本完整输入运行上述 1-7 录像至原生结束，
调用 AchieveStats 得到非空完整统计，并与真实战报逐字段核对。
至少重跑两次，比较完整统计、终态和随机状态／调用序列；不能只比较击杀数和耗时。
还需确认第二场独立任务不受上一场静态状态影响，以及超时／崩溃不会影响 checkin。

本轮保留的原始证据位于 DoctorateNext 的 tmp：

- `headless-native-entry-metadata.json`、`headless-native-engine-metadata.json`。
- `headless-native-reflection.lua`、`headless-native-reflection-results.json`。
- `headless-native-owned-probe.py` 和 constructor 探针输出。
- `headless-native-disassembly.txt`、`headless-native-callgraph.json`。
- `headless-native-evidence.md`：原生侧复现命令、观察／推断／未知项及反汇编边界说明。
- `headless-unity-player-commandline-evidence.txt`：匹配本地 Unity 版本的官方参数说明摘录。

元数据／反汇编是静态证据，反射和隔离调用是运行时证据。
当前未跑完完整录像，未启动或操作真实游戏，未接入或更改 checkin 的线上执行路径。
EarlyInit 试探仅得到 xLua 方法不可见的 nil 错误，没有执行该原生方法，
不将这个绑定层失败误算成另一条 Unity 依赖证据。

## 后续原型实现与实测

用户继续后，已新增 `worker/` 工具链和独立的 `worker.exe`，
具体使用与当前状态见 `tools/il2cpp-bridge/worker/README.md`：

- 回放 ZIP/base64/JSON 原样规范化为显式版本的 worker 请求，不改变时间戳或操作枚举。
- 隔离数据副本、空场景入口、独立序列化公司／产品名、SDK 初始化筛选和关键文件哈希。
- 独立 UnityMain 进程、常见联网／子进程 API 拒绝、主线程 Lua 探针和有界诊断运行器。
- 启动失败、崩溃、超时、截断 JSON 均保留明确的 blocked 状态，不产生伪造战斗统计。

原厂 UnityPlayer 在自有进程进入 UnityMain 时发生 `0xC0000005`，
排除 IL2CPP pump 后仍复现。直接加载 ArknightsBase 也返回初始化失败 1114。
未修改原安装文件或这些原厂启动入口。

官方 global 2021.3.39f1 下载在当前网络被重定向到 unitychina.cn，
实际取得并离线提取的是签名有效的 2021.3.39f1c1 标准 Player。
该引擎实际进入无图形初始化，但明确拒绝 `globalgamemanagers` 的 2021.3.39f1 版本。
最终报告：`tmp/worker-standard-probe-03/result.json`；
原生原文：`tmp/worker-standard-probe-03/native-report.unity.log`。
这还没有通过原生对象探针、第一帧战斗或完整回放。

继续实现后，候选运行时现在会在创建副本之前进行精确版本预检：
从 `globalgamemanagers` 的序列化文件头读取 `2021.3.39f1`，用 Windows 版本资源 API
读取 DLL ProductVersion，仅去掉末尾括号内的 revision，保留 `c1` 等构建后缀。
对已有 c1 候选的真实 `--dry-run` 已返回退出码 1，输出目录未创建；
worker 本身也拒绝缺失该预检证据的旧版显式 override manifest。
版本一致仍只是启动前必要条件，不等于 ABI、原生对象或战斗执行通过。

为资源与场景异步加载补上跨帧脚本服务：独立 LuaEnv 由 GCHandle 保留，
脚本 `coroutine.yield()` 后由下一次主线程 pump 恢复；结束或出错后不能再次恢复，
错误保留协程 traceback。默认 v2 探针还要求 Time.frameCount 增加，
并确认创建的 GameObject 跨引擎帧仍有效。
暂停／恢复、局部状态、nil 返回、异常与终止语义已在真实 xLua 独立宿主通过；
该宿主没有加载 UnityPlayer，所以不能据此宣称 Unity 主线程集成已验证。
`mainThreadSteps` 记录的是 pump 次数，与战斗固定帧数无关。

验证记录：完整 Rust 回归 124 项通过（`tmp/worker-continue-regression.log`）；
随后新增的 override manifest 校验与其余 worker 单测共 3 项通过，worker 重新构建成功。
stage／runner／输入准备器的工具测试分别为 21／4／9 项通过。
worker 自检仍实测拒绝 socket、HTTP 与子进程入口，且不加载 Unity。
独立审查发现并修复了脚本末尾 `]` 与 Lua long-string 包装分隔符跨边界拼接的问题；
真实 xLua 回归直接调用生产源码构造函数，覆盖尾部数组索引、多种分隔符碰撞、CRLF
和末尾注释，修复后通过。
还移除了 hook 发布后的后台初始化阶段写入，避免主线程已写出成功终态后，
被稍晚的 `pump installed` 报告覆盖而误判失败。

新一轮官方来源调查也未取得 global 精确包：备用主机仍出现区域跳转或连接失败，
MAC_OS／LINUX 元数据没有 Windows IL2CPP 模块，两个 Dedicated Server 候选的
区域响应大小也与官方预期不同。没有下载这些已知不符的大包，完整有界调查结果在
`tmp/unity-global-source-summary.json`。没有把候选文件的存在或签名有效当作版本兼容。

另找到官方 AIRLBridge 的 RestartGame／ManualFrameTick；
squadJson 需要 AdvancedCharacterInst[]，GetLog 只返回 Journal 容器。
进一步的真实 converter 探针已确认 Journal.squad 直接传入会静默丢字段，
JSON 中的 playerInstId 会被 JsonIgnore 忽略，runeJson 需要 PackedRuneInput。
完整托管签名为 IConverter.Deserialize<T>(ConverterInput)，JSON 字符串在其 text 字段。
官方现成编队转换仍依赖 UI slot、当前玩家培养数据、静态 DB 和官方 Lua hotfix，
不能把最小 charId 映射当成完整输入。详见
`tools/il2cpp-bridge/docs/worker-advanced-squad-contract.md`。
其 airl_battle_scene 没有列入内置场景；资源／DB／Lua 初始化仍需验证，
不能将 AIRL 名称存在当成现成可运行的战斗引擎。
详细证据：`tmp/worker-bootstrap-evidence.md`。

最终构建与格式检查通过，桥接完整回归 **106 项通过**，
工具测试 **26 项通过**（stager 13、runner 4、录像准备器 9）。
原生自检验证 socket、HTTP 和子进程入口被拒绝，但不加载 Unity。
测试通过不等于引擎执行成功；目前仍没有新的原生 BattleStats，
没有启用 checkin 的原生线上 provider，也没有提交网络结算。
