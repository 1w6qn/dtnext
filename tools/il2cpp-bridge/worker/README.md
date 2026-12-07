# 官方战斗无渲染 worker（旧后端）

独立 Worker 已进入迁移期，优先在真实客户端验证 Lua 执行链路。目前仍保留旧入口、GUI、批测和打包，不能将下面的实验探针视为等价替代。

## 原生客户端 Lua 探针

重新构建并在**隔离的本机测试客户端**使用新桥。在已同步的本机私服启用「战斗」插件，关闭 MAA、战斗时间线、战斗训练及随机序列修改。进入关卡前，使用 `il2cpp-bridge client-solver start --stage main_01-07 --difficulty 1`。加 `--skip-story` 允许原生跳过可跳过的剧情。进度和停止分别使用 `client-solver status`、`client-solver stop`。

批处理也可直接向桥的本地结构化自动化接口提交：

~~~json
{"op":"automation","name":"submit","args":[{"command":"client_solver_probe","params":{"action":"start","stage":"main_01-07","difficulty":1,"ticks":9000}}]}
~~~

`stage` 使用实际服务器 stageId，不是显示关卡号。任务转为 `armed` 后，由用户手动进入该关的普通单人演习。探针不会开战、消耗理智、改速、改种子、操作官服或写独立 Worker 的回放队列。用同一 command 的 `status` 获取状态及已记入原生日志的动作，`stop` 停止继续发动作（不会撤销游戏已经接收的指令）。外层 `automation/status` 只查询单次命令的回执，不代表战斗已结束。

当前探针按客户端主线程画面回调采样，并记录跨过的 tick。可选的 `skipStory: true` 只在绑定本机演习后，遇到原生标记为可跳过的普通剧情时请求原生跳过；分支、教学、视频和不可跳过的剧情留给玩家，45 秒仍不结束会标记阻塞。`observed_finish` 只代表首次结算。保持本机演习结算画面，使用 `il2cpp-bridge client-solver verify`（或 GUI「原速复验」）：同一场演习以新原生战斗实例重放，要求完整操作队列、原种子、1 倍速、无失步、队列清空，并核对胜负、评级、生命、击杀和漏怪。拒绝、未能观察到初始队列或结果偏离时不标记 `verified`。尚未验证所有资源版本或真实关卡；脚本也不自动认定“完美通关”。GUI 和批测默认后端在真实关卡覆盖与复验达标后再切换。

## 旧后端说明

worker 在隔离的 Unity 2021.3.39f1 进程中离线执行原生战斗并读取 BattleStats。基础验证关卡为 V079 普通 1-7，原始录像在 4403 个确定性 tick 后自然胜利，击败 41 个敌人，剩余生命 10，游戏内用时 146.77 秒。实验入口也支持已准备场景的 V079 主线，以及 V080「星星不愿入睡」的 DS-1。

V080 的程序集、官方资源索引、原生资源清单及 DS-1 场景均按对应发行版指纹核对。此关的 `minimal` 配置只在无渲染设备上关闭该场景的草地渲染组件，活动环境、碰撞与战斗规则由原生引擎执行。运行时使用 `--experimental --presentation-profile minimal`。[DS-1 求解与实测](../../battle-solver/README.md#活动关卡-ds-1)

不要把输入请求的 `ready:true`、工具测试通过或 Unity 进入初始化当作战斗执行成功。
基础 `run-probe.py` 仍只报告诊断，不自动提升 `engineReady`／`battleStatsProduced`；
正式 `simulate-replay.py` 只有在进程、日志、自然结束、队列、时钟及原生统计校验全部通过后，
才写 `status:completed`、`completed:true`、`battleStatsProduced:true`。
内置对象探针的 `unityBootstrapReady:true` 本身仍不是完整战斗证据。

## 运行真实原生回放

现成验证 stage 为 `tmp/unity-worker-global-user-20261115-15-native-grading-options`。
准备器只负责解包原始录像；缺少外部 LevelData／roster 时退出码 3、ready=false 是允许的，
执行器随后使用官方 LevelUtils 和 SkinDB/CharacterDB 加载与校验，不猜角色身份：

~~~powershell
node tools/il2cpp-bridge/worker/prepare-replay.mjs D:/develop/checkin/.cache/replay-pull/1w6qn/main_01-07.b64 --jszip-from D:/develop/checkin --out tmp/my-native-request.json
python tools/il2cpp-bridge/worker/simulate-replay.py --stage tmp/unity-worker-global-user-20261115-15-native-grading-options --request tmp/my-native-request.json --output tmp/my-native-result
~~~

输出目录必须尚不存在。最终读 `my-native-result/result.json`；其中 `stats` 来自真正的
`BattleLogger.AchieveStats`，经官方请求 `SERIALIZE_SETTINGS` 导出，保留全部原始字段。
`finishOutcome` 根据原生 battleRank／进度和已核对的官方请求规则装配，不默认写三星。
完整重要／普通随机流的 seed arrays 与游标保存在 `rngStates`，只读取、不推进或重置。

执行器检查构建／数据哈希、正式场景 profile、实际 options、Null 图形设备、固定步长、
逐帧计数及两条 Journal 队列。缺资源、托管异常、进程失败、帧预算耗尽、取消回放或残留操作
均不会输出成功战报；不会用原 metadata 或 TS 模拟器兜底。`--max-ticks` 上限18000，
`--timeout` 上限120秒；`--batch-ticks` 仅改变 Unity 让出频率，不改变战斗步长。

本轮正式结果：`tmp/worker-formal-native-replay-75/`、`-76-repeat/`；含完整 RNG 的结果为
`-78-rng/`、`-79-rng-repeat/`。跨独立进程、不同让出频率的战斗数值与分类计数一致；
实际 `endTs`、SDK helper 的随机 heartbeat `extraInfo`、原生 `idList` 的顺序可能不同。
输出保留这些原始值，不排序或覆盖。重要／普通流实际使用的 Legacy 随机状态一致；
LegacyRandom继承的未消费System.Random基类数组由无参构造创建，跨进程可以不同。
`-80-rng-initial/` 额外保存开始／结束状态，实际验证两条流的基类数组在战斗中保持未变。
不能将这一证明表述为整个JSON或对象全部内部字节完全相等。原录像是2023年的输入，
记录时长146.599854秒与本次原生146.766525秒存在差异；差异原样记录，不改成历史值。
`-77-tick-budget/` 真实触发120 tick截停，结果为blocked且无成功stats。

`D:/develop/checkin` 已增加独立离线消费 API／CLI：

~~~powershell
node -r ts-node/register scripts/native-battle-data.ts --replay .cache/replay-pull/1w6qn/main_01-07.b64 --bridge-dir D:/develop/DoctorateNext/tools/il2cpp-bridge --stage D:/develop/DoctorateNext/tmp/unity-worker-global-user-20261115-15-native-grading-options --out native-result.json
~~~

以上命令在 checkin 根目录运行，只读取显式录像，不读账号配置。会话 access、beginTs/endTs、
服务端 battleId 仍由未来协议消费层注入；worker 原样输出的 hash 为`UNITY_EDITOR_SIGNATURE`、
packageName为空。没有将这些离线会话字段伪装为可提交的在线战斗请求。
空账号上下文下，原生统计的账号关联角色快照会使用idList回退（本次charList为空）；
这是实际原生输出，不是完整真实账号上下文的等价战报。

新建相同 stage 时使用 `stage-worker.py` 的这些显式选项，并提供已选中的真实资源闭包：

~~~text
--stock-player-settings --local-resources --local-audio-options --local-avg-controller --local-grading-options
--resource-bundle-list tmp/worker-battle-bundles-full-20261115.json --standardize-asset-bundles --battle-scene-profile main-01-07
~~~

使用 stock PlayerSettings 并选择战斗场景，或同时导出 AVG 和 Grading 选项时，stager 默认写入并核验原生 `AudioManager.m_DisableAudio`。普通诊断可用 `--disable-audio` 显式关闭设备，或用 `--keep-audio` 保留源设置。为无声战斗生成资源清单时，给 `select-resources.py` 加 `--silent-battle`。它从所选根中排除原生清单内仅登记音频剪辑的声音包，再完整展开其余根的依赖。证据文件的 `omittedAudioOnlyBundles` 列出最终排除的包。

该清单当前为303个包；正式stager从原安装只读复制并验证，不依赖实验性手工补丁。
不支持的关卡、助战、非空 rune/master/override、未知操作码等明确拒绝，扩展前需要独立验证。
Python工具完整回归 **170项通过、无跳过**，原始录像准备器 **9项通过**。
下文保留各阶段的初始化与故障排除证据。

## 玩法开局快照

主线和常规活动从原生 `StageDB` 读取关卡。独立 Worker 为每场战斗创建原生 AVG 主体，
并共享同进程的 VideoManager；`stage-worker.py --local-avg-controller` 随 AVG prefab 准备相应客户端的 CRI 视频插件。

战斗中开启 AVG 后让 Unity 单独推进画面帧，不消耗战斗 tick 或执行新的操作。原生允许跳过时调用正常的确认跳过入口；
不可跳过的普通对话尝试原生下一句，等待原剧情结束回调，再继续战斗。允许同时进行战斗的新手教学由真实战斗操作推进，
不会伪造教学信号或替玩家选择剧情分支。等待超过单段或单场上限会明确报错，不输出伪造完成结果。
`diagnostics.story` 记录已结束的剧情段数、原生跳过与下一句操作次数。该逻辑仅用于离线战斗，不把纯剧情节点当成战斗。剧情需要完整的同版资源依赖（包括 `ui/[uc]common/cutin_controller`）；如果标准 Unity 无法载入这些资源或缺少客户端专用文本接口，原生剧情仍可能被阻塞。

多玩法回放使用 `--experimental --presentation-profile minimal`。V079 的场景准备入口接收
`--roguelike-topic-table`、`--crisis-season`（可重复）或 `--climb-tower-table`，并核对相应玩法的
关卡、场景及专用资源依赖。可重复传 `--stage <完整关卡ID>` 定向准备。[场景准备脚本](../../battle-solver/prepare_mainline_scenes.py)

| 玩法 | 参数 | `gameMode` | `nativeInput` |
| --- | --- | --- | --- |
| 集成战略普通战斗 | `--roguelike-context` | `ROGUELIKE` | 生效的 `RoguelikeInput`，包含 `hp`、`maxHp`、`shield`、`outerBuffs`、`relicBuffs`、`extraBuffs`、`meta` |
| 危机合约 V1 / V2 | `--mode-context` | `CRISIS` | `stage` 含同季关卡记录的 `stageId`、`levelId`，V2 另含 `mapId`。`packedRunes` 含本场选择的原生规则 |
| 保全派驻 | `--mode-context` | `LEGION` | `legionInput` 含开局生效的 `professionSkillPart`、`trapInfos`，`packedRunes` 含本场附加的原生规则 |

快照是 UTF-8 JSON，顶层字段为 `schemaVersion`（值 1）、`requestSha256`（准备好的请求文件 SHA-256）、
`resolvedLevelId`（同请求）、`gameMode`、`nativeInput`。危机合约和保全派驻的 `packedRunes` 使用
`PackedRuneData`，条目 ID 依次对应 Journal 的 `runeList`。集成战略的 `meta` 使用同场生效的原生数据，
包含临时干员、角色效果、骰子、宝箱、认知和模式。特殊对决、续战快照及替换关卡仍需单独的运行时支持。

省略检查点参数会执行整场严格回放。观察和预测使用同一份快照，预测核对检查点中的原生开局输入哈希。
结果仅描述该场离线战斗，玩法的后续流程仍经各自的客户端与服务端协议推进。
卫戍协议的原生地图和回合走独立的多场景入口。[卫戍协议离线 worker](../../stronghold-lab/README.md#离线原生首轮接入)

## 2026-11-15 已通过的真实引擎验证

用户提供的官方支持包完整 MD5 为 `b1b27638be78bae6afcab791e4f88fe0`，
与官方 integrity 一致，Unity Technologies SF 签名有效。实际大小 325893008 bytes，
比发布 API 的字节字段多 912；没有把大小也记为匹配。安装器未执行。
离线提取的标准 DLL 为 `2021.3.39f1 (fb3b7b32f191)`，SHA256
`39ed3fd4fd1a86c34bf964c64b41671af487ead7e0041107e52c9345bad9a432`。
溯源记录：`tmp/unity-global-user-provenance.json`。

原客户端的 PlayerSettings 含标准引擎不认识的定制字段，直接使用会越界。
新增显式 `--stock-player-settings`，为独立 worker 构建 stock f1 启动配置；
保留已验证的 68 字节身份前缀，其余使用记录在 manifest 中的 worker recipe。
这不是客户端配置的无损转换。仅 Object 1 和其 byteSize 改动，其他对象字节／偏移不变，
原文件完整备份为 `worker_Data/globalgamemanagers.original`。
此可选路径需要 `requirements.txt` 中固定版本的 UnityPy；默认 stage 不依赖 UnityPy。

从仓库根目录可复现：

~~~powershell
python tools/il2cpp-bridge/worker/stage-worker.py --game-dir "D:/Game/Hypergryph Launcher/games/Arknights" --worker-exe target/debug/worker.exe --output tmp/my-global-worker --unity-player tmp/unity-global-user-extracted-20261115/Variations/win64_player_nondevelopment_il2cpp/UnityPlayer.dll --stock-player-settings
python tools/il2cpp-bridge/worker/run-probe.py --stage tmp/my-global-worker --output tmp/my-global-probe --owned-process-exit --timeout 15
~~~

`--owned-process-exit` 是显式的单任务进程策略：任务完成且报告写入、sync、原子替换成功后，
结束当前 worker 自身进程。不代表 Unity 优雅退出。默认仍请求 Application.Quit；
当前组合下该请求未使进程结束，默认模式会按超时返回 blocked 并保留最后的探针报告。
失败／未完成的任务不会因使用该选项变为成功。

实测报告：`tmp/worker-global-user-probe-11-integrated/result.json`、
`tmp/worker-global-user-probe-12-repeat/result.json`，以及含分层状态的
`tmp/worker-global-user-probe-16-bootstrap-ready/result.json`。
它们验证了 Null 设备、相同 OS 主线程、实际增加的引擎帧、原生 GameObject／Transform
跨帧保留 `(11,22,33)`、独立持久化路径和退出码 0。
当前托管元数据裁剪了 companyName getter 和 op_Implicit 暴露，探针不再依赖它们，
而是核对原生持久化路径及可读写的原生对象属性；错误路径的负向测试仍拒绝执行。

本地资源 options 已正式集成到显式 `--local-resources`，通过实际 MonoScript 校验并动态
解析引用，不固定猜测 path ID。原始 streaming index/manifest 复制后，真实 `inited=true`，
manifest 有 13,596 bundles、132,134 资产，映射覆盖一致，跨帧状态有效。
InitIfNot 会吞掉内部错误，因此探针仍检查真实状态。进一步的 DB/Lua 验证和复现见
`tools/il2cpp-bridge/docs/worker-local-resources-bootstrap.md`。

## 可复现的本地资源与 DB 验证

先用上述 global-f1 命令创建新 stage，额外添加 `--local-resources`。这一步只复制索引与
manifest，不复制所有 AB、账号目录或更新缓存。然后从原引擎导出真实解码后的 manifest：

~~~powershell
python tools/il2cpp-bridge/worker/export-resource-manifest.py --stage tmp/my-global-worker --output tmp/my-resource-export
python tools/il2cpp-bridge/worker/select-resources.py --manifest tmp/my-resource-export/resource-manifest.json --hot-update-list tmp/my-global-worker/worker_Data/StreamingAssets/AB/Windows/hot_update_list.json --prefix gamedata/ --asset config/config --out tmp/my-gamedata-bundles.json
~~~

选择器计算真实 bundle 依赖闭包，当前同版本得到 136 包、104,029,585 bytes。
以**新的**输出目录重新执行 stage 命令，并同时添加：

~~~text
--local-resources --resource-bundle-list tmp/my-gamedata-bundles.json --standardize-asset-bundles
~~~

`--standardize-asset-bundles` 是显式离线容器变换：本构建 AB 使用标准引擎不支持的
codec4/5（LZ4 token/offset 字节变种）。只重编码压缩层为标准 LZ4/none，所有 decoded node
字节、offset、flags、名称及 Unity 版本字符串保持；不重序列化游戏资产，不改 Lua 签名。
每包来源／输出 SHA256、node SHA256 和校验范围写入 stage manifest。短四位 `md5` 字段
不冒充 MD5 校验；完整 32 位 MD5 才按 MD5 验证。此路径需 requirements.txt 中的 lz4。

~~~powershell
python tools/il2cpp-bridge/worker/run-probe.py --stage tmp/my-worker-with-gamedata --output tmp/my-db-probe --script tools/il2cpp-bridge/lua/worker/database_probe.lua --owned-process-exit --timeout 30
~~~

正式报告 `tmp/worker-global-user-probe-42-formal-db-lua/result.json` 实测为 60 张表就绪、
FMOD 的 `requireConfig.bypass=true`、角色 ID 1403、官方功能版本 V079、10 份原始 Lua
战斗模块成功加载。实际 `enableBattleLua=false` 时原生主动清空回调；探针按此配置验证，
不会打开开关或把空回调标为 ready。它没有运行全量 entry／Feature、初始化 SDK 或运行战斗。

## 原始战斗场景与官方数据加载进展

显式 `--local-audio-options` 在资源 options 外导出实际 AudioOptions 及原始 AudioMixer 引用，
避免 CameraController.Start 中音频配置缺失的真实异常。默认选项与三份资源 alias 不变。
原始 1-7 场景副本只停用自动 BattleLauncher 与 UILoader 两个 GameObject（两个序列化字节）；
Controller、Map、Factory、Scheduler 等对象与引用保持。显式
`--battle-scene-profile main-01-07` 已将这项严格变换接入 stager；要求本地资源、标准压缩、
精确场景及原 MonoScript bundle，默认不应用。它仅支持已验证场景，不是任意场景的通用安全声明。

`tmp/worker-global-user-probe-46-scene-audio-options/result.json` 已验证实际场景图、Null 图形设备、
跨帧保留且没有托管异常。场景依赖、五个 icon hub 与角色／皮肤／技能／装备／敌人资源由真实
manifest 选择并保留压缩转换证据；它们仍是本地 staging，不读取账号目录。

关卡必须走 `LevelUtils.LoadLevel("Obt/Main/level_main_01-07")` 的官方本地加载链，
由 DBOptions.mode 选择实际签名／FlatBuffer converter。外部 JSON 普通反序列化会保留不适合
当前原生调用的条目，已复现 SPFA 越界；改用官方入口后该错误消失。
`tmp/worker-global-user-probe-57-official-level-shape/result.json` 验证地图 11×7、77 tiles、
27 routes（其中 route 0 是实际 null），以及七人原生编队，未运行战斗。

角色映射来自真正的 `CharQuery.FromSkinId` 和 CharacterDB 技能索引校验，未猜测皮肤字符串。
AdvancedCharacterInst.inst 是值类型；恢复 JsonIgnore 的 playerInstId 后必须写回 slot 再写回数组。
原生 team 转换实测保留全部七人的培养／技能／模组上下文，且 uniqueId 与 Journal 引用一致。

离线初始化还需要官方 `HotUpdateMgr.Init(false)`：只在独立 worker 的 PlayerPrefs common key
和 `worker_Data/PersistentData` 下读取本地状态，不进入全量 GlobalInitializer。缺少它会在可选
baked muzzle 的资源存在性检查中抛空引用。原生 `BattleInOut.hasInput` 只检查 battleId 非空；
探针使用独立标识 `owned-offline-worker`，否则 Initializer 会忽略已设置的手动模式并恢复默认值。

该阶段运行：`tmp/worker-global-user-probe-62-owned-input-replay/result.json`。
资源缺失日志已清零，官方关卡、原生 team 和确定性模式校验已通过，但
`BattlePluginExternalHost.OnGameInit` 当时仍抛空引用。后续通过原始AVG prefab解决，
正式完整执行结果见本文顶部。
自动回放会在完整 OnTick 中消费原始 Journal，不能再手工注入同一份操作。
官方固定步长为 `0.03333330154418945`，不能默认使用 Unity 新项目的 0.02。

运行器现在会将 Unity 生命周期异常、以及带上下文前缀并附真实托管堆栈的 catch 日志判为
blocked；任务正常 return 不能掩盖这些异常。无图形设备的 Shader 提示不冒充托管异常。
Python 工具完整回归现为 **117 项通过、无跳过**，包含 136 个实际 AB 的独立参考实现／UnityPy
只读交叉验证；日志 `tmp/worker-resources-regression-20261115-expanded-all.log`。

## 本轮已实现

- `prepare-replay.mjs`：原始 ZIP、base64 ZIP、BattleLog JSON → worker 请求。
  保留 Journal 的 timestamp、op 和扩展字段，不经过 checkin 现有 replayOps 转换。
  显式输入 LevelData 和最小角色映射，缺失时返回 unresolved／退出码 3。
- `stage-worker.py`：只复制需要的引擎／数据文件，创建独立 `worker.exe/worker_Data`。
  不复制原代理、桥、SDK、Qt 或原 PersistentData。
  将空场景 level6 作为入口；删除非引擎的 RuntimeInitialize 项；
  严格修改副本的公司／产品身份，隔离 Unity 持久化位置。
- `worker.exe`：单独的 Rust 可执行程序。启动前校验 manifest、关键文件 SHA256、
  序列化身份和输出路径，然后使用 `-batchmode -nographics`。
  常见 Winsock、WinHTTP、WinINet 和 CreateProcess 入口在本进程中返回拒绝。
- `run-probe.py`：只管理此次 Popen 创建的进程，保留退出码、异常模块/RVA、
  原生阶段、截断日志错误；限制时间、stdout 和 Unity 日志大小。
- 默认 Lua 探针要求真正的 Null 图形设备、独立应用身份和原生 GameObject 创建；
  没有成功执行这些检查时不报探针通过。
- 主线程脚本现在是跨帧协程：`coroutine.yield()` 将执行权交还 Unity，下一次主线程
  pump 再恢复同一任务。LuaEnv 通过 GCHandle 保留，任务结束后才请求退出；
  异常保留协程 traceback，已完成／失败的任务不能再次恢复。
- 显式 `--unity-player` 先比对序列化数据头和 DLL ProductVersion，严格保留 `c1` 等后缀，
  缺少版本证据或不匹配时在复制和启动前拒绝。版本一致仍不代表 ABI 已兼容。

联网入口拦截是当前受控原型的进程内措施，不是操作系统网络沙箱，也不是执行任意不可信
本地脚本的安全边界。默认空场景和初始化白名单用于避免进入原客户端 SDK／登录流程。

## 构建

从 DoctorateNext 根目录执行：

~~~powershell
cargo build -p il2cpp-bridge --bin worker
~~~

`default-run=il2cpp-bridge` 不变。Worker 不通过普通插件配置或桥 DLL 自动启动。

## 准备输入

最小 roster 文件只接受明确映射，例如：

~~~json
{"123":"char_123_example"}
~~~

~~~powershell
node tools/il2cpp-bridge/worker/prepare-replay.mjs replay.b64 --jszip-from D:/develop/checkin --level level.json --roster minimal-roster.json --out request.json
~~~

不发现／读取账号配置，不从皮肤或技能名称猜角色，不联网、不修改 checkin 数据。
players 中保留原始 squad 的等级、阶段、潜能、技能和模组等字段。
ready 仅表示准备器所需的 LevelData 与 charId 映射齐全，不表示原生战斗环境已就绪。
原生 AIRL 的 squadJson 实际需要 AdvancedCharacterInst[]，仍需正式转换与运行时验证。
实际 converter 已证明直接传 Journal.squad 会静默保留多个默认值；playerInstId 还会被
JsonIgnore 忽略。runeJson 另需 PackedRuneInput，不能直接放 rune IDs 数组。
字段、助战／模组边界及官方转换 helper 的依赖见
`tools/il2cpp-bridge/docs/worker-advanced-squad-contract.md`。
访问令牌、battleId、现场时间与请求加密继续由 checkin 的任务／协议层处理。

## 建立并运行隔离探针

输出目录必须不存在或为空。绝不把输出选为游戏目录或其子目录：

~~~powershell
python tools/il2cpp-bridge/worker/stage-worker.py --game-dir "D:/Game/Hypergryph Launcher/games/Arknights" --worker-exe target/debug/worker.exe --output tmp/my-unity-worker
python tools/il2cpp-bridge/worker/run-probe.py --stage tmp/my-unity-worker --output tmp/my-unity-probe --timeout 20
~~~

`--unity-player <显式本地DLL路径>` 可选择候选引擎，仅用于兼容性试验；
stager 记录来源／哈希并标记 compatibility 未验证，不宣称与游戏兼容。
`--skip-pump` 可区分 Unity 本身初始化失败和 IL2CPP 主线程服务失败。
`--script <本地Lua>` 是受控开发探针入口，只有引擎就绪后才可能在 Unity 主线程执行。
脚本可以在资源加载期间 `coroutine.yield('进度说明')`，但应只在已建立的本地资源配置下
操作场景；脚本正常 return 表示任务完成。默认 v2 探针会保留原生对象，等待
`Time.frameCount` 实际增加后再检查对象和读取场景信息。
报告中的 `mainThreadSteps` 是 pump 恢复次数，不冒充战斗固定帧数或已经执行的战斗 tick。

生成 `result.json`、`native-report.json`、`native-report.exceptions.jsonl`、
`native-report.unity.log` 与 stdout。预期的启动阻断也会返回结构化结果，
不会用录像里的既有击杀数拼出“新计算”的战报。

## 早期启动阻断与保留证据

1. 原客户端的 UnityPlayer 经自有进程调用 UnityMain，在其 `.tvm0` 启动路径出现
   `0xC0000005`，RVA `0x1f6c5c2`。不安装 IL2CPP pump 时同样出现。
   原厂 ArknightsBase 直接加载也返回 DLL 初始化失败 1114。
   没有修改这些保护入口或原安装文件。
2. Unity 官方发布 API 为 global `2021.3.39f1 / fb3b7b32f191` 指向的下载地址，
   在当前网络实际重定向到 unitychina.cn。下载包及提取 DLL 均有有效 Unity 签名，
   但 DLL 实际是 `2021.3.39f1c1 (da41b8c78001)`。
3. 该标准 c1 引擎进入无图形初始化路径，然后明确拒绝游戏数据：

~~~text
Invalid serialized file version.
Expected version: 2021.3.39f1c1.
Actual version: 2021.3.39f1.
Failed to load PlayerSettings (internal index #0).
~~~

最终可复现报告：`tmp/worker-standard-probe-03/result.json`，
引擎日志：`tmp/worker-standard-probe-03/native-report.unity.log`。
该探针正常返回错误码 1，没有进入战斗，没有产出统计。
早期探针发现的提前访问 IL2CPP 域问题已改为等待引擎第一次托管调用的正向就绪信号；
不能把早期探针自身问题误算作运行时 ABI 不兼容证据。

实际下载包 SHA256：
`82af358534687d67a3d3b5e80a6c18917bcced71f9ff9e6b29a4926de408b5ef`。
提取 DLL SHA256：
`a85bf7e6805198357d7d24907bd4de810a1b29690f086c0f4c7233913a579668`。
安装器未执行；使用固定提交的 MIT NSISBI 提取器，只提取指定 x64 Release DLL。
来源与提取记录：`tmp/unity-standard-provenance.json`。
官方 API 给 global 模块的预期下载字节数 325892096、integrity
`md5-sbJ2OL54uuavyreR5PiP4A==`，与实际区域重定向包不同。

现在对同一 c1 候选执行 stage 的 `--dry-run` 就会提前报告版本不匹配，
不再要求进入 Unity 才发现该错误。原来的启动失败报告仍保留，未修改资产版本字符串。
worker 也会拒绝没有精确版本预检证据的旧版显式 override stage，需重新导出副本。

补查官方备用下载主机、跨平台模块、Dedicated Server 包和保留 Host/SNI 的单次 DNS
定向请求后，仍未取得可核对大小／MD5 的 global 包；备用 server 包也返回了不同大小的
区域构建，因此未继续下载。逐项结果保存在 `tmp/unity-global-source-summary.json`，
没有关闭 TLS 校验或修改系统 DNS／代理配置。

## 剩余泛化与线上接入边界

精确 global f1 运行时与基础对象探针现已通过，使用的是新 worker 启动配置，
没有更改资产版本字符串或原安装。完整1-7回放与新统计也已通过；当前证明仍不覆盖所有
关卡、活动模式、助战、额外规则、未来版本、任意ABI或资源配置。

早期调查中的这些边界仍适用，正式执行器选择了单独初始化和原始场景profile：

- AIRLBridge 具有 RestartGame、ManualFrameTick、GetGameFixFrameCount 等实际实现。
- RestartGame 仍经 GameFlowController 加载场景，所需 airl_battle_scene 不在内置场景列表。
- AIRL GetLog 返回 Journal 容器，不是完整 stats；完整输出仍须单独收集 AchieveStats。
- 普通 battle_loader 带 SDK、Networker、Analytics 等，不能直接当成纯计算场景启动。

这些边界及原生证据见
`tmp/worker-bootstrap-evidence.md` 和
`tools/il2cpp-bridge/docs/native-battle-worker-2026-11-15.md`。
当前没有启用 checkin 的原生生产 provider，也没有提交任何网络战斗结算。
checkin 的新增消费入口为显式离线调用，保留默认combat行为与现有工作树改动。

### 离线回退后继续操作的验收探针

`verify-replay-branch.ps1` 使用 1-7 已准备的原生任务（第一步部署克洛丝，第二步部署玫兰莎）。它重建同一前缀两次作为对照，再重建第三次，取消原生代理并尝试走原生队列撤退克洛丝。只有撤退写入原生日志、原录像第二步未执行、两次对照结果一致才算通过。这是离线探针，不是回退当前客户端，也未覆盖两个操作同帧的回退。

```powershell
pwsh -File tools/il2cpp-bridge/worker/verify-replay-branch.ps1 -Stage $stage -PreparedTask $replayTask -Output D:/develop/DoctorateNext/tmp/new-branch-probe -PrepareOnly
```

`-PrepareOnly` 不启动 Worker；要验收原生分支，在允许隔离 Worker 写入 D: 日志的本地环境中移除该开关，另选一个新输出目录。生成和 Lua 编译均已通过；本次通过受限执行环境启动时，Unity 未能打开日志文件，未进入战斗。

### 独立 Worker：推演依赖与可精简项

这里把「不参与战斗规则」「可从无渲染 Worker 移除」「移除后能提速」分开判断。默认路线是独立离线回放，不含账号登录、插件 UI 或线上结算。

| 部分 | 结论 |
| --- | --- |
| 图形设备与 Spine 网格 | 图形设备已经是 Null。minimal 保留 `EverythingExceptMesh`、时间轴事件与骨骼，只省网格；不能把整个骨骼动画或模型当作纯展示删除。H8-4 的单次对照中，额外停用 19 个 Canvas 不改变已比较的结果，但总耗时 20.00 → 20.31 秒，不能据此推广为提速。 |
| 音频设备、纯音频包、音频预加载 | 已从无声路径剥离；V080 DS-1 与 V079 H8-4 真回放的结束帧、伤害、技能统计、两路 RNG 均一致，AudioClip 为 0。仍需保留发出动画事件的原生逻辑以及混合资源包。 |
| 普通关不用的 DB 表 | `battle-lite` 与 `battle-lean` 分别跳过 10 / 28 张表；受内存限制的 Linux 夹具证实有收益。名单含基建、商店、活动、集成战略、联机等表；不等于这些模式也能删，跨关卡/活动的默认路径继续用全量 DB。实测删 EnemyHandBookDB 会使出怪初始化失败；CharWordDB 也被干员出生路径读取。 |
| 完整诊断和重复扫描 | 错误堆栈、阶段明细、音频样例等不进入推演公式。H8-4 的单次对照中，缩短堆栈把 Unity 日志从 3.88 MB 降到 0.17 MB，但耗时 20.00 → 20.98 秒；优先视为节省输出空间，不是提速数据。另一个独立候选是合并 `presentation.lua` 的两次结束时 Skeleton 枚举，在同一结果集上校验，不删帧间的兼容处理。 |
| UI Loader、AVG、场景与操作队列 | 禁止自动开战和真实输入，不等于能删除全部 UI。原生 `GetPredefinedLocationPosition(CARD)` 依赖初始化后的 UI；删掉曾使带预设单位的 A001 失败。保留启动顺序、场景逻辑、有效操作/待重试队列、固定时钟和 RNG 检查，不用伪坐标或空状态替代。 |

优先降低重复初始化，而不是拆规则：V079 H8-4 的历史同输入中位数，独立进程 **19.00 秒**，同进程连续回放的后续局 **14.06 秒**；1-3 为 **8.08 → 3.08 秒**。下一步若验证更激进的裁剪，应分别对普通关、A001（预设位置）、H8-4（长局）和 V080 DS-1（活动场景）比对同一 Journal 的结束帧、操作消耗、结算、伤害/技能和两路 RNG；同时报告时延、峰值内存、日志大小。原生异常和资源缺失判定不能因减少日志而失效。

## 性能基准

full 和 minimal 两种战斗配置在加载数据库前关闭音频预加载，并在游戏自身的音频资源入口返回空音频对象。每局分别记录 `audioAssetRequestsSkipped`、`audioClipObjects` 和 `loadedAudioClipObjects`。V080 DS-1 在实际移除 28 个纯音频包的隔离副本中跳过 505 次请求，V079 H8-4 跳过 2754 次。两局创建的音频对象均为 0，结束帧、伤害、技能统计和两路随机流的初末状态均与各自原录像一致。

单关优先使用 release 版宿主。在 Windows 上加 `--low-latency` 可为这一个 worker 请求高性能调度。实际生效状态记录在 `probe/result.json` 的 `scheduling` 字段。该选项也可从 `battle-solver --verify-with` 传入。

~~~powershell
. ./scripts/env.ps1
cargo build --release -p il2cpp-bridge --bin worker
python -B tools/il2cpp-bridge/worker/simulate-replay.py --stage $worker --experimental --presentation-profile minimal --low-latency --batch-ticks 240 --request $request --output tmp/replay-single
~~~

对多个已准备好的 Journal 可以重复传 `--request`。worker 只初始化一次完整数据库，每局重新加载原生场景、编队和 Journal，上一场结束后卸载场景。带额外符文或固定编队的请求使用独立进程。每份请求保存原生结果、输入指纹与场景证据，共用进程出错时逐局使用独立进程复判。

~~~powershell
python -B tools/il2cpp-bridge/worker/simulate-replay.py --stage $worker --experimental --presentation-profile minimal --low-latency --batch-ticks 240 --request $first --request $second --output tmp/replay-series
~~~

批次根目录的 `result.json` 给出总墙钟、实际启动进程数和逐局报告路径。后续局的 `caseSeconds` 从上一局完成起计，包含卸载旧场景、加载新场景、完整逐帧演算和导出战报。首局还承担共享数据库初始化。单局命令沿用原有结果格式。

如果求解器仍在生成操作，可以提前启动一颗 worker，只为下一场战斗预热。命令中的请求路径可暂不存在。看到输出目录生成 `ready.json` 后，将完整的 prepared request 从临时文件原子重命名到该路径。worker 会校验实际提交的数据、运行一场真实战斗并退出。`--prewarm-wait` 控制就绪后的等待秒数，战报的 `prewarm` 字段分别记录准备、请求至判分和整体耗时。

~~~powershell
python -B tools/il2cpp-bridge/worker/simulate-replay.py --prewarm --stage $worker --experimental --presentation-profile minimal --low-latency --batch-ticks 240 --request tmp/next-replay/request.json --output tmp/next-replay
~~~

2026-12-02 在 i9-14900HX、V079 引擎上使用相同胜局的操作。独立进程比较 `a38befe4` 和 `3d86d47d`，两边使用相同的 45 秒场景加载期限。各做 5 次交替测量，表中为中位秒数，包含命令启动、数据库加载、战斗和写出结果，保留操作系统文件缓存。新版本的独立进程与连续回放开启 Windows 高性能调度。连续回放在同一进程插入另一种子的空操作败局，再测相同胜局 3 次。单次预热列另取开启高性能调度前的 3 次实测。

| 关卡 | 旧 release 独立进程 | 新 release 独立进程 | 单次预热后提交至返回 | 连续回放中的后续胜局 |
| --- | ---: | ---: | ---: | ---: |
| 1-3 | 8.66 | 8.08 | 3.92 | 3.08 |
| H8-4 | 19.91 | 19.00 | 16.01 | 14.06 |

单次预热到就绪另用 4.71 秒和 4.80 秒。两关分别完整演算 3,844 帧和 13,616 帧；逐项核对结算、伤害与技能统计、部署实例及两路实际随机流的初末状态。完整数据库保留 61 张表，BuffTemplateDB 的 BSON 解码与官方支持异步读取的 FlatBuffer 表并行，完成后仍按原有顺序初始化。

`benchmark-replay.py` 对显式指定的已验证录像分别测量原生 Python runner 和 checkin CLI。
每种方式先预热一次，再串行交替测量，每次都新建进程。依赖 `psutil`，不改变正式执行器依赖。
使用 `--stage`、`--request`、`--replay`、`--checkin`、`--expected` 和全新的 `--output` 明确提供路径；
默认各测5次，并另外执行3次生成脚本副本上的 Stopwatch 分段测量。
输出 `benchmark.json`、每次原始结果和日志；战斗统计或有效 RNG 与显式基准结果不符就失败。

2026-11-15 本机实测：原生完整调用中位10.958秒，checkin开发态CLI中位11.990秒；
分段回放推进中位1.776秒（含yield与校验），对应游戏内146.766525秒。
完整命令、内存口径、样本范围和限制见
`tools/il2cpp-bridge/docs/native-battle-benchmark-2026-11-15.md`。
