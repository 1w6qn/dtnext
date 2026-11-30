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
