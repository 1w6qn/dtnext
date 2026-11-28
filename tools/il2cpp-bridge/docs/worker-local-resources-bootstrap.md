# 无渲染 worker 的本地资源边界

日期：2026-11-15。全部运行发生在独立 stage 和其 Popen 进程内。
未进入 SDK 初始化链、登录或 GameFlow。后续已通过原始1-7完整无渲染回放与新BattleStats导出；
当前支持范围和命令见 worker/README.md。下文按阶段记录实际证明范围与已修复阻断。

## 已完成的基础引擎验证

用户提供的完整支持包 MD5 与官方 integrity 完全一致，签名有效。
离线提取的 UnityPlayer 为 global `2021.3.39f1 (fb3b7b32f191)`。
其版本与游戏序列化文件一致，但游戏 PlayerSettings 的定制字段使标准读取器越界。
`--stock-player-settings` 创建的是新的、明确非等价转换的 worker 启动配置。
原始文件有完整备份，其他管理器对象的字节和 offset 保留。

正式 stager 建立的
`tmp/unity-worker-global-user-20261115-07-integrated` 已运行内置对象探针多次：

- `worker-global-user-probe-11-integrated/result.json`
- `worker-global-user-probe-12-repeat/result.json`
- `worker-global-user-probe-16-bootstrap-ready/result.json`

这些报告均位于 `tmp/`。结果为 Null 设备、正确 OS 主线程、实际帧推进、
GameObject/Transform 原生状态跨帧保留、隔离的持久化路径，退出码为 0。
最后一份报告明确区分 `unityBootstrapReady:true` 与
`engineReady:false`、`battleStatsProduced:false`。

退出码 0 使用了显式 `--owned-process-exit`，在完成报告落盘后结束自身进程。
它不是 Unity 优雅退出。默认 Application.Quit 请求在当前组合下未使进程结束，
超时报告会保留最后的 probe 结果。

标准引擎日志还显示游戏元数据裁剪了部分 MemoryProfiler 回调，并输出 Null 设备下的
shader 不支持日志。已通过的对象边界不等于所有引擎／托管绑定均已兼容。

## 最小资源入口为什么失败

在空入口场景中，已有 `GlobalOptions` 和 `PCCursorRuntimeConfig`。
直接调用 `ResourceManagerEntry.SetImplementation()` 会在
`SingletonScriptableObject<T>.instance` 的数组访问处失败，资源实现仍为 null。
证据：`tmp/worker-global-user-probe-10-resource-entry/native-report.json`。

从只读 `level4` 的 `GlobalOptionsHolder`（path ID 286，152 字节）恢复出实际引用：

| 序列化字段 | 外部文件 | path ID |
| --- | --- | ---: |
| `_resourceOptions` | `sharedassets1.assets` | 3546 |
| `_dbOptions` | `sharedassets1.assets` | 3541 |
| `_luaOptions` | `sharedassets1.assets` | 3544 |

这些 ID 是本构建的观察，不是跨版本稳定契约。原始 holder 也引用了 SDK 和网络配置，
实验没有加载该场景或 holder，亦未暴露那两个配置。

## 已验证的本地 options 实验

`tmp/worker-resource-alias-prototype.py` 仅在独立副本中给内置 ResourceManager 的
`m_Container` 增加三个本地别名，指向上述真实对象。它将 ResourceManager blob
追加到文件末尾，更新对应 object record 和 v22 file size，并核对其他对象原始字节／
offset 不变。原 PlayerSettings profile 的保留证据只适用于该 profile 操作之前后，
资源别名是后续单独记录的变换。

此段为早期实验记录；后续正式实现见下文。不要继续把该临时脚本当作通用资产转换器。
实验 stage：`tmp/unity-worker-global-user-20261115-08-local-options`。

实际 `Resources.Load` 得到的类型为：

| 本地别名 | 实际原生加载对象类型 |
| --- | --- |
| `dtnext-worker/resource-options` | `Torappu.Resource.ResourceOptions` |
| `dtnext-worker/db-options` | `Torappu.DB.DBOptions` |
| `dtnext-worker/lua-options` | `Torappu.Lua.LuaOptions` |

随后 SetImplementation 成功，实际实现是 `Torappu.Resource.AB.ABResourceManager`。
证据：`tmp/worker-global-user-probe-14-load-options/native-report.json`。

实际字段值：

- ResourceOptions：PRODUCTION；resourcePath=`Assets/Torappu/DynamicAssets`；
  staticResPath=`Assets/Torappu/Shaders`；abPath=`AB`；gameDataPath=`GameData`。
- DBOptions：PRODUCTION；defaultEncryptType=`CRYPTIC_A`；
  excelEncryptType=`CRYPTIC_WITH_SIGN`。
- LuaOptions：cryptType=`CRYPTIC_WITH_SIGN`；luaFolder=`GameData/[UC]Lua`；
  entryFile=`entry.lua`。

## InitIfNot 返回不等于资源已就绪

`ResourceManager.InitIfNot()` 在本构建会捕获并记录内部初始化错误，调用本身可正常返回。
临时 stage 没有复制 StreamingAssets/AB，日志包含：

```text
Failed to read manifest info from BundleRouter
[ResourceManager] Failed to load resource manifest [], streaming [True]
[ResourceManager] Init failed with error :
System.NullReferenceException
```

因此第一版诊断中的 `resourceInit=true` 仅表示调用返回，不能用作 readiness。
补充读取实际 `instance.inited` 后值为 **false**，严格探针按预期返回 blocked。
证据：`tmp/worker-global-user-probe-17-resource-readiness/result.json`。
它没有把内部吞掉的错误变成成功，也没有执行 DB 或 Lua 初始化。

## 已解决：正式 options 与原始 streaming manifest

`local_options.py` 从四份明确输入（managers、level4、sharedassets1、脚本资产）动态恢复
holder 和目标引用，通过实际 MonoScript namespace/class/assembly 与 holder properties hash
验证布局。仅追加 ResourceManager blob，其他对象字节／offset 保持；不再固定路径 ID。
由显式 `stage-worker.py --local-resources` 调用，默认路径不做此变换。

BundleRouter 静态调用与实际文件一致：

```text
StreamingHotUpdateInfo.GetOrLoadImmediately
  -> StreamingAssets/AB/Windows/hot_update_list.json
  -> manifestName = 41ae9b221e84c6ff47871ca907c538d2.idx
  -> 官方 manifest converter
  -> 真实 resManifest / BundleManager / asset map
```

只复制原始 JSON 和 idx，`inited` 即为 true。正式探针使用实际 backing field（interface
wrapper 不直接暴露 resManifest），核对 manifest 非空、13,596 bundles、132,134 资产及
完全覆盖的 asset map，并跨真实引擎帧重新检查。
证据：`tmp/worker-global-user-probe-26-formal-resource-verified/result.json`。

`export-resource-manifest.py` 复用正式探针，在独立 worker 中通过原始 converter 导出 JSON；
父进程核对返回的字节数和资产／bundle 数量，不在 Python 猜加密格式。
正式导出位于 `tmp/worker-resource-manifest-export-formal-20261115/`，SHA256：
`53cce22a97dcc6f8897ed12b92055b5eddf5de8ad9a893630f6e17fc4ac1fe40`。

`select-resources.py` 对导出资产键做明确 prefix／exact 选择，再闭包整数依赖图；
`gamedata/` 加 `config/config` 得到 136 包、104,029,585 bytes。依赖、重复、索引、路径和
资源量都有限制。输出清单交给 `--resource-bundle-list`，不会自动复制整个安装目录。

## 已解决：标准引擎不能读取的 AB 压缩块

原始配置 bundle 是 UnityFS v8、codec4。标准 Unity 报 wrong version/build target，
UnityPy 同时报告 custom compression/LZHAM；根因是该包使用 LZ4 字节变种而非版本不匹配。
经现有参考实现逐块交叉，codec4/5 的 token 半字节交换、match offset 为大端。

显式 `--standardize-asset-bundles` 只在独立副本重编码容器为标准 LZ4／none，不重序列化
node、不改任何 Lua／表内容，不调整 Unity version 或 target。每 node 和整个 decoded stream
逐字节／SHA256 保持，目录名称、offset、flags 也保持。所有原始文件前后哈希不变。
`bundle_codec.py` 的有界解析、合成损坏输入测试及 136 个实际包的独立 UnityPy／参考实现
交叉验证均通过；最大 decoded 包 39,947,440 bytes，测得转换 1.963 秒，整个清单最慢包
2.509 秒。该操作仅发生在离线 staging，不放进 Unity 帧回调。

同一配置包仅改压缩层后，原生 `ResourceManager.Load('Config/config')` 返回真正 TextAsset，
`Torappu.Config.DynamicConfig.instance.Load()` 返回 true。
证据：`tmp/worker-global-user-probe-27-config-standard/` 至 `-29-four-db-standard/`。

本地 index 有些 `md5` 仅四位十六进制（meta=1），不是 MD5。正式 exporter 记录这种字段
但只验证文件大小和独立来源 SHA256；完整 32 位 MD5 才实际计算比较，未把四位字段记为
官方 MD5 校验成功。

## 已验证：DB 与官方战斗 Lua 配置边界

完整正式 stage：`tmp/unity-worker-global-user-20261115-11-standard-bundles`。
正式脚本：`lua/worker/database_probe.lua`。
证据：`tmp/worker-global-user-probe-42-formal-db-lua/result.json`。

- 官方 `DBLoader.LoadTablesSync(true,false)` 返回 true；61 个配置表中实际 60 个 inited。
- 未加载的是 `TorappuFMODDB`，其真实 `requireConfig.bypass=true`；这个配置是 struct，
  不能当 boolean 来测试。探针对任何非 bypass 的未加载表仍失败。
- CharacterDB 的 1403 个 ID 可枚举，实际 ContainsKey 查询自身键成功，且跨帧保持。
- 391 份 core Lua 由官方解密器只读导出用于检查；没有运行完整 entry。实际 byte[] 经 xLua
  直接变成 Lua binary string，无需 Encoding.GetString，后者在此裁剪构建可能误选重载。
- 单独加载 10 份原始官方 battle 基础模块，确认功能版本 V079、只有 BattleMgr 被注册、
  action／ability 定义实际存在。没有加载 Feature／UI／network models。
- 同版本原始动态配置的 `enableBattleLua=false`。原生 LuaOnlyBindCallback 在 false 时
  **主动清空** callback，isCallbackReady 也返回 false；这是实际策略，不是丢失的引用。
  探针保留该配置并验证绑定／释放策略，不打开开关、不手改 m_inited、不填假 callback。
- MethodInfo 的两参数 Invoke 在此 xLua 包装可能被误选为 BindingFlags 重载；正式探针使用
  明确的五参数 Invoke 与真实空 Object[]，实际 private getter 已调用成功。

正常返回不代表全量 Lua 初始化：完整 entry 会先加载 Feature、绑定多类原生服务，
InitFeature／InitBattle 和 HotfixProcesser 又会吞异常。最小模块验证不等同完整 entry ready，
当前 disabled callback 更不能标为 luaBattleBridgeReady=true。

## 已验证：实际战斗场景、音频 options 与编队

原始资源键 `scenes/obt/main/level_main_01-07/level_main_01-07` 可通过
`ResourceManager.LoadSceneAsync(..., Additive)` 加载。独立副本仅将 BattleLauncher 和 UILoader
所在 GameObject 的 m_IsActive 从 1 改为 0，共两个字节；保留其他对象／节点字节、offset、
类型与引用。profile 变更的两个节点字节不冒充压缩标准化的“全部 decoded node 未变”证据。
原始场景仍会自动启动战斗／UI，不能直接激活未经此校验的整场景。

首次场景对象断言通过，但实际 Unity Start 抛 AudioOptions 缺失和音频 listener 的托管异常。
运行器已修正为此时仍 blocked（probe44），不能仅以脚本 return 或退出码 0 作为成功。
显式 `--local-audio-options` 沿原生 holder 导出真正 AudioOptions、AudioMixerHolder 和八个
同文件 mixer/group 引用；没有创建默认假配置。补上五个 icon hub 后，probe46 同时通过
真实 Controller／Map／Factory／Scheduler、Null 设备、场景对象跨帧与无托管异常检查。

原生 `CharQuery.FromSkinId` 和 CharacterDB.skillId 实测为七个 Journal 成员恢复明确 charId，
没有做皮肤字符串裁剪或读取 PlayerData。实例 snapshot 经过真正 AIRL plain converter 解析为
AdvancedCharacterInst[]，恢复带 JsonIgnore 的 playerInstId 时须先复制 inst 值类型，再写回
slot 和数组。probe49 的公开 `BattleDataConverter.ConvertToBattlePlayerData` 返回七个真正的
BattleCharacterData，培养／技能字段与 original instance ID 派生的 uniqueId 均验证一致。

证据：`tmp/worker-global-user-probe-45-native-roster/`、`-46-scene-audio-options/`、
`-49-native-team-convert/`。它们均没有推进战斗。

## 已验证：官方关卡与 owned 手动模式输入

外部 LevelData JSON 通过普通 converter 解析后，LoadAutoReplayGame 在 SPFA.GenerateNextMap
抛 IndexOutOfRangeException（probe51）。改用官方
`LevelUtils.LoadLevel("Obt/Main/level_main_01-07")` 后，寻路异常消失并推进到 Deck 创建。
该入口先走 ResourceRouter/BattleMiscDB 路径，再按 DBOptions.mode 选原始签名／FlatBuffer
converter，最后写回 levelId；不需要玩家或 SDK。

probe57 的真实关卡为 width=11、height=7、二维 map=7×11、77 tiles、27 routes，route0 为 null。
外部普通 JSON 解析的 map 维度同样是 7×11，因此不能把此前异常归因于“需要手工转置地图”。
原生入口修复了该失败，不对某一个字段的根因作超出证据的归因。

Deck 创建还会检查可选 baked muzzle 资源，需要先调用官方 `HotUpdateMgr.Init(false)`。
它只读 common PlayerPrefs 状态和 stage 的 `worker_Data/PersistentData/Bundles/hot_update_list.json`。
无本地更新列表时，官方正常创建的空类型字典也是合法状态，无需伪造资产存在性。
角色／皮肤／技能／装备、当前关卡六类敌人和相关特效的真实资源闭包已补充到 owned stage，
来源与输出哈希、字节验证分别保留在 `worker-replay-resource-extension-*.extension-proof.json`。

模式输入必须在 Scene/Initializer 之前传入 BattleInOut。hasInput 只检查 battleId 是否非空；
单独写 gameModeMeta 仍会在 DoPreProcess 中回落到默认配置（probe58/59）。
使用纯本地标识 `owned-offline-worker` 后，probe62 在场景初始化后读回
isDeterministic=true、allowManualTick=true 和全局 deterministic 标志，全部通过。

## 已解决：AVG、Grading、完整回放与官方序列化

probe62 的 ExternalHost 空引用不是缺手造checker：其OnGameInit会访问缺失的AVGController。
原始level4的Torappu.AVG.AVG单_prefab字段指向完整AVGController GameObject，包含原始相机、
教程面板与按钮。显式 `--local-avg-controller` 按脚本身份／hash／PPtr动态恢复并导出alias，
只实例化原始prefab，原生OnInit自行隐藏。没有创建空组件或补造引用。probe67在补齐预置EMP
资源后完整LoadAutoReplayGame正常返回；probe69前三个native tick与跨帧不自动叠加检查通过。

完整运行补齐真正用到的投射物、特效、音频资源后，还触发真实GradingOptions依赖。
新增显式 `--local-grading-options` 导出原始配置，未关闭效果或修改其参数。
最终303包依赖清单可由正式stager直接建立，不需要实验性补丁；场景profile也已正式可选集成。

第一次AchieveStats成功返回但普通JsonConvert导出失败。官方
PlayerDataRequestHandler.SERIALIZE_SETTINGS包含ListDict、bool/date与Obscured值转换器；
使用该原始设置后完整导出成功，未过滤字典／丢字段，也没有调用AOT代码生成哨兵。
probe73实测4403个native tick、自然FINISHED/WIN、41击杀、生命10、146.766525秒、队列0/0，
日志无资源缺失／托管异常，输出完整33字段BattleStats。

正式 `simulate-replay.py` 现通过prepared request执行同一路径；ready=false可接受，
角色身份交给本机DB权威解析。正式75/76两个独立进程、不同让出频率的战斗统计一致，
仅endTs和SDK helper的随机heartbeat不同；后续78/79发现原生idList顺序也可能变化，始终保留原序。
实际使用的Legacy随机数组和游标一致，未消费的System.Random基类数组在不同进程不相等；
80另保存开始／结束状态并实际验证每条流的基类状态在战斗中不变，不能宣称全对象字节确定。
原录像时长146.599854秒来自2023年，本次V079重新计算为146.766525秒；差异保留在结果中。
77真实120 tick预算失败返回blocked，无成功stats。

Python工具完整回归 **170项通过、0跳过**（含实际136包与真实profile/options只读校验）；
日志 `tmp/worker-native-final-regression-20261115.log`，原始录像准备器另9项通过。
checkin新增显式离线API/CLI，尚未修改或自动启用线上combat/provider。
空账号会话使原生_GenerateCharList走idList回退，本次charList为空；保留这个实际结果，
不伪造账号快照。离线统计导出不等于真实账号/在线结算上下文完整复现。
仍需独立验证其他关卡、助战、非空rune/master/override及未来版本，当前不作通用成功承诺。
