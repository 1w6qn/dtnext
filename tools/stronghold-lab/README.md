# 自研规程 AI：休整期训练

本目录是 DoctorateNext 自己的训练实验，不调用 `tools/stronghold-rl` 的环境、训练器或模型。Rust 环境加载规程 V3_1 内容包，在内存中用 `dtnext-rules` 推进经济和装备规则；Python 标准库实现线性 Q 学习、模型落盘与独立评估。不启动服务器、客户端或原生桥，不读写玩家档案。独立训练二进制需显式启用 Cargo 的 `stronghold-lab` 特性，正式服务的默认构建不包含它。

## 构建与运行

从仓库根目录运行，`$package` 指向含规程 V3_1 活动表的本地内容包目录：

```powershell
. ./scripts/env.ps1
cargo build --locked --offline --target-dir target/client-service-build -p dtnext-bin --features stronghold-lab --bin dtnext-stronghold-env
$envExe = './target/client-service-build/debug/dtnext-stronghold-env.exe'
$package = './tmp/autochess-implementation/socket-smoke/package' # 示例：本机规程验证包
python -B tools/stronghold-lab/train.py --env $envExe --package $package train --episodes 256 --eval-episodes 64 --seed 4139 --output tools/stronghold-lab/.work/prep-v1
python -B tools/stronghold-lab/train.py --env $envExe --package $package evaluate --model tools/stronghold-lab/.work/prep-v1/model.json --eval-episodes 64 --seed 4139 --output tools/stronghold-lab/.work/prep-v1-eval.json
```

训练输出 `model.json` 和 `evaluation.json`。模型保存内容包哈希、环境与训练器文件摘要、配置和权重。复评要求相同的环境和训练器；训练不会覆盖已有实验目录。每个种子下分别评估训练策略、买人优先规则策略和合法动作均匀随机策略，逐局结果均保存。训练和评估的环境种子使用互不相交的范围。

本机固定种子 4139 验证：训练 256 局，三个策略各在同一组 64 个留出种子上评估，平均分分别为训练策略 23.42、随机 19.45、买人优先 35.31。独立加载模型复评的 JSON 完全一致。这个结果只验证闭环与复现性，不代表学出的策略优于人工规则。

## 环境合约

子进程每行读写一个 JSON 对象。请求为 `{"op":"describe"}`、`{"op":"reset","seed":1}`、`{"op":"step","action":0}`。动作索引对应上次响应的 `actions`；非法索引和终局后的动作不会推进状态。成功响应为 `{"ok":true,"value":...}`。相同内容包、种子和操作顺序产生相同轨迹；`step` 给出 `reward`，终止后动作列表为空。Rust 环境在隔离状态上调用实际规则，只有通过校验的动作才会进入列表。

首个任务是 3 个连续休整期，固定 `mode_single_funny`、`band_amiya` 和合成招募阵容（常规可见的棋子，不使用账号持有情况）。开放招募、购装、刷新、升级、空槽装备和结束回合，每回合最多 16 个经营动作。尚不开放站位、售卖、冻结、替换装备及主动指令；不生成敌人或模拟战斗。

评估分数是实验目标：普通干员为 `3 + 等阶`，精锐乘 4，每件已装备道具加 2，每级调度中心（初始等级除外）加 3，单步奖励为分数变化。它**不是胜率或原生强度**。实际战斗的训练应接入能产生真实结算结果的战斗后端，而非增大代理任务模型。

## 固定波次回放

不传 `--wave-dir` 时，原休整训练协议和奖励不变。固定波次模式另用 `dtnext-stronghold-wave-replay-v1`，不让旧训练器误用新奖励。它读取规程 V3_1 [固定版本的前三个独立波次文件](https://github.com/Kengxxiao/ArknightsGameData/tree/6f63c14e27b847ef74b53b00fe51fc322b3cd7ff/zh_CN/gamedata/levels/activities/act3autochess)，不是 `m01` 底图中的初始化占位怪。只处理 `waves` 的固定主波次，不推断活动分支、随机敌人替换、联防或 Boss。三回合是**实验切片，不是完整模式**。

```powershell
$waveDir = './tools/stronghold-lab/.work/v3_1-levels'
New-Item -ItemType Directory -Force $waveDir | Out-Null
$source = 'https://raw.githubusercontent.com/Kengxxiao/ArknightsGameData/6f63c14e27b847ef74b53b00fe51fc322b3cd7ff/zh_CN/gamedata/levels/activities/act3autochess'
foreach ($round in 1..3) {
    $file = 'level_act3autochess_{0:00}.json' -f $round
    Invoke-WebRequest -Uri "$source/$file" -OutFile (Join-Path $waveDir $file)
}
python -B tools/stronghold-lab/wave_eval.py --env $envExe --package $package --wave-dir $waveDir --no-defense-seed 4139 --output tools/stronghold-lab/.work/no-defense.json
```

评估入口逐一校验原始源文件的 SHA-256；原始文件和结果留在本地。结束休整后环境进入 `battle`，给出敌人键、等级、实例 ID、出生时间、路线和阵容。结果以 `reportBattle` 提交：`battleKey` 绑定种子、回合和动作历史，`defeated` 和 `escaped` 必须不重叠且完整覆盖本回合发出的实例。实例 ID 是实验室按源动作展开的编号，并非原生网络 ID。使用单人规则的扣血公式，起始生命读取策略数据；剩余生命归零或第三回合结算后终止。每步奖励是剩余生命变化。

`wave_eval.py --trace <文件>` 可复放外部战报，JSON 形状为 `{"seed":4139,"rounds":[{"round":1,"preparationActions":[],"battleKey":"...","defeated":[],"escaped":[1,2,3,4,5,6]}]}`，实际文件需写到终局。对外部战报只验证实例与结算，不证明击杀来自原生客户端。内置空阵对照实测 6、15、22 个敌人全部漏过，生命为 25→19→4→0。**没有模拟寻路、交战、技能或计算胜率，不能用此回放器训练战斗策略。**

## 自研基础战斗后端

`combat_eval.py` 用正式波次、路线和本地打包数据驱动 `basic-combat-v1`，然后把模拟器产出的击杀与漏怪逐个提交给 Rust 环境结算。不依赖 Stronghold-RL，也不启原生客户端。准备阶段使用真实商店规则；三个对照策略为不部署、只用不能对空的近战、以及允许部署领主。部署位置由规则基线选择，模型尚未学习这些动作。

在上述构建和波次目录准备完成后，准备同一固定版本的四张原始 JSON 表。可从 [该版本 CN 数据目录](https://github.com/Kengxxiao/ArknightsGameData/tree/6f63c14e27b847ef74b53b00fe51fc322b3cd7ff/zh_CN/gamedata)获取；三个属性表在 `excel/`，敌人表在 `levels/enemydata/`。运行时会检查每个文件的 SHA-256。

```powershell
$tables = './tools/stronghold-lab/.work/v3_1-combat-tables'
New-Item -ItemType Directory -Force $tables | Out-Null
$gameData = 'https://raw.githubusercontent.com/Kengxxiao/ArknightsGameData/6f63c14e27b847ef74b53b00fe51fc322b3cd7ff/zh_CN/gamedata'
foreach ($file in @('activity_table.json', 'character_table.json', 'range_table.json')) {
    Invoke-WebRequest -Uri "$gameData/excel/$file" -OutFile (Join-Path $tables $file)
}
Invoke-WebRequest -Uri "$gameData/levels/enemydata/enemy_database.json" -OutFile (Join-Path $tables 'enemy_database.json')
python -B tools/stronghold-lab/combat_eval.py --env $envExe --package $package --wave-dir $waveDir --tables $tables --seed 4139 --episodes 8 --output tools/stronghold-lab/.work/combat-eval.json
```

本次验证覆盖固定步长 0.1 秒、源出生时刻和轴向路径、可部署低地、范围与方向、地面阻挡容量、对空限制、物理与法术普攻、被阻挡敌人的反击。超时不会自动算作击杀或漏怪。每个结果保存站位、出场与排除棋子、敌人 ID、回合结算和可由 `wave_eval.py --trace` 复放的 `trace`。

这是**实验模拟器**：只支持先锋／冲锋手、铁卫、斗士、术战者和领主六个分支（不含自编模板），用基础属性插值，未模拟技能、天赋、装备、盟约战斗效果、敌人主动技、未被阻挡敌人的远程攻击、随机替换、完整原生地图映射和原生精确索敌。没有把模拟器的击杀或剩余生命当成官服的结果；战斗奖励尚未接入学习循环。

## 原生客户端示范数据

`native_training.py` 使用现有 Windows IL2CPP 桥的主线程只读采样，不依赖 Stronghold-RL 的模拟器或训练器。它复用仓库里的桥传输代码；不会启动客户端、切服、点击、调用下单函数、改存档或请求官服。需要一个**已经连接到明确指定的本地 DoctorateNext 服务**的带桥客户端，进入《规程》极速单人的普通调度阶段。官服、观战、联防、领袖与特殊商店都不采样；状态未同步或战斗训练修改器开启时也拒绝。

从仓库根目录执行，端口改成该本地会话实际端口。先采一次，在游戏里手动做**一个**操作，界面确认变化后再次采样。样本需在同局同回合、120 秒内配对。标签支持 `buy:<槽位>`、`refresh`、`upgrade`；不符合已观测的资金、槽位、刷新或等级变化时拒绝，宁可漏采。

```powershell
$bridge = './target/client-service-build/debug/il2cpp-bridge.exe'
$dir = './tools/stronghold-lab/.work/native-demo'
New-Item -ItemType Directory -Force $dir | Out-Null
python -B tools/stronghold-lab/native_training.py observe --endpoint http://127.0.0.1:8443 --bridge-exe $bridge --output "$dir/before-01.json"
# 在本地游戏中只完成一个买入、刷新或升级。
python -B tools/stronghold-lab/native_training.py observe --endpoint http://127.0.0.1:8443 --bridge-exe $bridge --output "$dir/after-01.json"
```

建立 `pairs.json`，形如 `[{"before":"before-01.json","after":"after-01.json","action":"buy:0"}, ...]`。至少两局且留出一局后剩至少两条训练示范；建议在多局均衡采集。候选仅表示可负担，不冒充原生完整合法动作掩码。

```powershell
python -B tools/stronghold-lab/native_training.py learn --pairs "$dir/pairs.json" --output "$dir/native-shop-model.json"
```

模型训练目标是匹配人类选择，按整局身份划分训练与留出数据；它不输出胜率，不自动执行动作，也不使用模拟器填补缺失样本。原生隔离 worker 的既有回放入口不是《规程》的可用战斗接口。自动重置对局、执行动作及使用原生战斗奖励的训练仍另待接入。

## 原生战斗结算采集

可在**独立本地服务**启动前显式设定 `DTNEXT_STRONGHOLD_NATIVE_CAPTURE` 为尚不存在的绝对 JSONL 路径。TCP 监听与对端都必须是回环地址。只记录 V3_1 极速单人前三回合、经本地服务实际接纳并推进的普通个人战结算；不记录重连补报、重复战报、其他模式、账号资料、票据或整个网络包。采集故障只告警，不影响游戏。不要在主服务上启用。

```powershell
$env:DTNEXT_STRONGHOLD_NATIVE_CAPTURE = Join-Path (Resolve-Path tools/stronghold-lab/.work) 'native-rounds.jsonl'
# 在同一窗口启动已隔离且 TCP 仅监听回环的本地服务，客户端进入规程极速单人。
# 采集结束后退出该服务，避免归一化正在写入的文件。
Remove-Item Env:DTNEXT_STRONGHOLD_NATIVE_CAPTURE
python -B tools/stronghold-lab/native_wave_import.py --capture tools/stronghold-lab/.work/native-rounds.jsonl --wave-dir $waveDir --output tools/stronghold-lab/.work/native-rounds-normalized.json
```

归一化保留接纳的敌人组顺序，沿组展开编号，并按“动作序号、敌人键、组内序号”向固定波次映射。若敌人数虽相同但身份不同、战报缺项、有重复、同一实体同时击杀又漏过，或者有衍生敌人，不生成可直接交给固定实验的完整分区。未报告实例明确记为 `unknown`，不当作击杀。没有被服务接纳的中断回合不产生记录。记录里的结算血量与服务端实际推进一致；尚未验证原生布局坐标到实验棋盘的转换，不能拿它当端到端训练样本。回环接纳本身也不证明是正式客户端，隔离协议样本始终按合成数据处理。

## 卫戍协议专用训练 worker

`native_worker.py` 是可常驻的本地子进程，不走通用战斗回放 worker，也不加载 Stronghold-RL 训练器或模型。运行范围是 `act3autochess / V3_1 / mode_single_funny`，沿用上面已有的只读观察探针、战报导入和商店示范训练逻辑。单次 CLI 也保留，读取相同格式的产物。

```powershell
$work = './tools/stronghold-lab/.work/native-demo'
New-Item -ItemType Directory -Force $work | Out-Null
python -B tools/stronghold-lab/native_worker.py --work-dir $work --wave-dir $waveDir --endpoint http://127.0.0.1:8443 --bridge-exe $bridge
```

驱动程序通过 stdin 每行发送一个 UTF-8 JSON 请求，stdout 每行收到一条带相同 `id` 的响应，失败为 `ok:false`。命令按顺序执行，收到响应再提交下一条：

```jsonl
{"id":"capabilities","op":"describe"}
{"id":"before","op":"observeShop","output":"before-01.json"}
{"id":"after","op":"observeShop","output":"after-01.json"}
{"id":"rounds","op":"importRounds","capture":"native-rounds.jsonl","output":"rounds.json"}
{"id":"fit","op":"learnShop","pairs":"pairs.json","seed":4139,"output":"native-shop-model.json"}
{"id":"stop","op":"close"}
```

- `observeShop` 首次请求时才连接已运行的本地桥接，随后复用连接。两次采样之间要在客户端手动执行一个动作。未到可采集阶段返回 `recorded:false`，不会留下空样本。
- `importRounds` 读取本地服务已写完的战报；缺行、敌人缺报等不会补成胜负。输出仍标明 `trainingReady:false`，因为原生站位映射与完整胜负标签尚未验证。
- `learnShop` 消费工作目录里的 `pairs.json` 及其前后样本，输出商店行为排序模型以及按整局留出的示范一致率，不是胜率。
- 所有请求引用工作目录内的简单文件名，既有产物不会被覆盖。离线跑导入或拟合时可不传桥接参数；`close` 或 stdin 关闭只停止 worker 自己的桥接辅助进程，不启动、退出或操作游戏。

## 离线原生首轮接入

给训练 worker 同时传 `--offline-stage <隔离 Unity 舞台>`、`--env $envExe`、`--package $package`、`--wave-dir $waveDir`，无需客户端或账号。发送：

```json
{"id":"round-1","op":"probeOfflineRound","seed":4139,"output":"offline-round-01.json"}
```

worker 取 Rust 实验环境第一回合的空棋盘战斗输入，在隔离 Unity 主线程用原生 `LevelData` 解码后，核对敌人顺序、数量、路线索引和出现时间，再调用 `AutoChessLevelEnemyManager.GenerateSelfBattleEnemyData`。已在 V079／Windows 2.7.91 验证解码得到 6 个实例、3 条路线；生成实战计划时缺少由 `BattleController` 托管的 `AutoChessDataCenter`。这是输入诊断，不是原生战报；`ok:true` 表示完成诊断请求，产物仍为 `status:blocked`。该接入不调用 `reportBattle`，不退回 Python 模拟，不生成胜负。

Windows 资源检查：启动 worker 时可再传 `--resource-index <发布包的 hot_update_list.json>`。它对照舞台与发布包的精确资源版本和索引名，并逐项报告 M01 的索引、活动包、主场景和三个子地图，不等于验证了全部运行时依赖。安装包 StreamingAssets 为 `26-10-20-11-10-38-04170990`；已在同一客户端的 `Arknights_Data/PersistentData/Bundles` 找到 `26-11-13-06-34-18-84612175` 和六项关键资源。两套清单都写 `V079`，不能只比较清单格式版本。

构建匹配舞台时，若源文件是客户端已解包的缓存，追加 `--local-resources --resource-root <已解包的 Windows 资源快照> --expected-resource-version 26-11-13-06-34-18-84612175 --unpacked-resources`。构建器按清单 `abSize` 验证长度，有完整 MD5 时必须匹配；四字符字段不是 MD5，仅校验长度并记录实际 SHA-256，不标记为通过官方 MD5。快照可以合并同版本缓存和内容相符的静态资源；不改安装文件、不复制存档，也不自动联网。

原生导出已核实 15,826 个 bundle 与 202,242 个资源条目；从本机缓存和静态资源逐步补齐正式 M01、第一回合和其依赖后，原生数据库 61 项全部就绪，正式 M01 能创建 AutoChess 控制器和宿主数据中心。使用下列独立场景探针继续核对原生多场景启动（不是 `probeOfflineRound` 所做的固定敌波解码）：

```powershell
python -B tools/il2cpp-bridge/worker/run-probe.py --stage <正确资源舞台> --output <新的诊断目录> --script tools/il2cpp-bridge/lua/worker/stronghold_m01_scene_probe.lua --owned-process-exit --timeout 40
```

探针用原生容量常量初始化格式化器，并在正式主场景之前加载原生子地图；只观察加载状态，不推进帧或伪造结算。带 `[BattleLauncher]` 前缀的托管异常也会使 runner 判为 blocked，不能用进程退出码 0 代替启动成功。补齐 286 项所选资源后，已实测通过多场景导入所需的地格资源阶段；下一处阻塞是 stock Unity 没有客户端特制的 `GraphicsSettings.get_useBuiltinForwardSRPBatcher`，M01 控制器还没有完成加载，不记为开战或战报。

## 训练目标：多模式整局通关率

`clear_rate.py` 以原生**整局自然结算**为目标：通关奖励 1，战败 0；超时、中断、不可运行和缺报都没有奖励标签。阵容评分、剩余生命和首轮诊断不用于这项评估。单人、合作和本地教学的模式按实际 `modeId` 区分，评估计划显式选定目标模式，不把当前尚不支持的模式伪装成已评估。

```powershell
python -B tools/stronghold-lab/clear_rate.py --plan plan.json --outcomes completed-runs.json --output clear-rate.json
```

计划（`schema: dtnext-stronghold-clear-plan-v1`）包含 `activity: act3autochess`、`version: V3_1`、`backend: offline-unity-autochess`、`contentSha256`、`modes`、已固定的留出 `seeds`、`policies`（基线和候选的 SHA-256，依序）。两策略在每种模式用同一批种子。本工具不会自行划分训练与留出种子，切分要由上游固定。

结果包（`schema: dtnext-stronghold-episode-outcomes-v1`）包含同一活动、版本、后端、内容哈希，以及 `episodes`。每项带 `mode`、`seed`、`policySha256`、`status`；自然完成时另带 `termination: natural`、`outcome: clear|defeat`、`settlementRound` 和唯一 `settlementSha256`。未完成状态是 `blocked`、`timeout`、`interrupted` 或 `no-report`。评分器校验结果包结构和配对覆盖，不认证战报来源。只有两策略在计划内所有模式和种子均完整时才发布等权总通关率与差值，否则只报告各模式完成数及缺失原因。当前原生首轮探针不会产出整局结果包。

V3_1 的回合上限以 `battleDataDict` 为准：快速单人 9 回合；`mode_single_1` 至 `mode_single_4`、`mode_multi_funny` 14 回合；`mode_single_5` 至 `mode_single_20`、合作普通／困难／深渊为 15 回合；本地教学 4 回合。通关必须在该模式最后一轮自然结算；真实战败可以提前发生。另列 `round15MacroClearRate`，仅汇总有完整配对覆盖的计划内 15 回合模式，不把达到第 15 回合视同通关。优先以 `mode_single_5` 做首次 15 回合验收。

## 本地客户端 32× 实战核对

现有战斗控制新增显式 `battle_action` 动作 `speed32`。需要已打开的战斗控制，以及同步到回环地址的卫戍协议单人自战阶段、本人视角、未启用训练修改。它只设置客户端战斗计时倍率；切出本轮、断开本地会话、到 45 秒期限或引擎改变时会恢复原速（不会覆盖其他来源刚改的值）。可以用 `speed-reset` 提前恢复。

离开 32× 时记录实际推进帧数与客户端战斗时钟/真实耗时比。原生 setter 接受 `timeScale=32` 不等于实际达到 32 倍。只有客户端真正发出的自然结算回合才算训练战报，不能用速度记录替代。

### 原生入门引导的路由信号

如果「选择策略」页面已经可见，但同一次 `mode_training_2` 引导仍卡在 `auto_chess_band_routed`，可在主线程显式运行 `native_tutorial_route.lua`，把 `__ENDPOINT__` 替换为当前回环地址。脚本只为当前引导对象补发一次已发生的页面就绪通知；页面未就绪、引导不匹配或已过等待步骤时不会启动、重开或跳过任何引导，也不写完成标记。先观察当前脚本和页面，避免再次点「开始训练」来推进后续步骤。

实测卡死是两个先后发生的问题：如果原生页面已经切换而 AVG 仍在等待路由事件，透明遮罩会一直拦截点击；如果在策略列表就绪前放行 AVG，下一段会找不到 `auto_chess_band_item`。后一种情况下，只更新服务层身份不够，早于身份绑定创建的策略视图还会保留空 UID 或旧的 `WAIT_CHOOSE`。

排查时，在「本局信息」页先执行 `native_tutorial_identity.lua`（绑定当前本地玩家）；到「选择策略」后，先执行身份脚本，让原生视图从已修正的模型重新加载，再执行路由脚本。路由脚本核对精确指令游标和当前可操作的策略控件，只在仍等待时补发；已前进的同一段不会被重开。两脚本均限定到已同步的本地 PC 入门模式，不写战斗或引导完成记录。

若原生队伍已经进入自选干员，界面仍停在策略选择且转场锁未释放，可在同一回环会话中手动运行 `native_tutorial_diy_recovery.lua`（两次间隔至少 8 秒）。它只在同一指引、界面和转场连续停住时恢复原生界面，不代发指引信号，不改策略、干员或战报。

如果战报已成功提交但入门协议结算页因空 UID 黑屏，可使用 `native_tutorial_settlement_recovery.lua`。脚本仅在原生训练已完成、前台结算尝试仍锁住且唯一空 UID 确认为本地玩家时运行；仅恢复结算界面，不重新提交战报或改写成绩。已经正常显示的结算页不受影响。
