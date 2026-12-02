# 战斗求解器

输入关卡和玩家实际持有的干员，输出编队、技能、坐标、朝向和操作时间。默认目标 `perfect` 要求满生命、三星、全目标结算和零漏怪。使用 `--goal clear` 寻找任意通关解。

## 以 H8-4 为例

在仓库根目录运行。将三个路径换成自己的玩家存档、与游戏版本匹配的 LevelData 和已准备的原生 worker。[隔离原生 worker 的准备说明](../il2cpp-bridge/worker/README.md)

```powershell
. ./scripts/env.ps1
cargo build -p battle-solver
$player = "D:/GameData/player.json"
$levels = "D:/GameData/zh_CN/gamedata/levels"
$worker = "D:/workers/v079/slot-0"
.\target\debug\battle-solver.exe --stage H8-4 --roster $player --levels $levels --verify-with $worker --goal perfect --seed 17 --max-evaluations 15 --native-candidates 5 --max-actions 150 --max-seconds 1150
```

- 关卡接受编号或 stageId。H8-4 的地图在 `obt/hard/level_hard_08-04.json`，也接受用双下划线展开目录的文件名，或直接指定该 JSON。
- 存档接受 `troop.chars`、同步响应中的 `user.troop`、单个 troop 分区或[简化名单](examples/roster.json)。完整存档按当前形态枚举已解锁的技能和各自的专精，使用实际等级、精英阶段、潜能、信赖和已装模组。简化名单只搜索给出的技能。其 `phase`、`skillIndex` 从 0 开始，`skillLevel` 为实际 1 至 10 级，支持直接提供 `favorBattlePhase`。
- 缺省内容包跟随 `data/resources/current.json`，可用 `--package` 指定已索引内容包。[内容包说明](../../docs/data/01-tables.md)
- `--max-squad`、`--max-actions`、`--max-seconds` 分别限制编队人数、玩家操作数与最后可操作的游戏秒数。`--max-evaluations` 限制快速评估的草案数，`--native-candidates` 限制原生候选数。可重复传入 `--verify-with`，每个路径必须是独立的 worker 副本。并行批次完成后即检查是否已达标。
- `--json` 输出结构化结果。`--native-output` 可指定新的证据目录。目录下的 `solution.json` 保存最佳结果，每个评估目录保存当时提议的操作与原生报告。部署格的行、列从 0 开始，原点在左下角。
- `--continue-from` 可将同关卡、内容包、种子、目标和干员练度的既有搜索用作下一次的起点。程序重新验证新方案。`--draft-index N` 可单独导出指定编号的原生候选，用于把实战评估交给冻结测评集。

## 搜索与判定

搜索从关卡的地形、路线、出兵、部署费用和自有干员出发。先按各路线的预计抵达时间、敌方防御和法抗、干员射程、阻挡与治疗覆盖筛选阵容，再让原生战斗检验入围候选。H8-4 的 51 个结算目标包含 39 名敌人和 12 名平民。对「不息恶火」的拦截只考虑平民同一行、实际位于火球前方的可部署格。[不死的黑蛇技能资料，修订 447006](https://prts.wiki/w/%E2%80%9C%E4%B8%8D%E6%AD%BB%E7%9A%84%E9%BB%91%E8%9B%87%E2%80%9D?oldid=447006)

原生运行提供实际击杀、漏怪、结算时刻和未执行的操作。下一批候选可保留站得住的开局，针对漏过的敌种移动站位、更换技能和重新分配防护。生成策略可以等待原生费用和技力就绪。达到目标后，程序将实际发生的玩家操作冻结成时间表，再交给普通原生回放独立执行。`verified` 对应这条时间表的自然结算。结果同时记录搜索过的草案数、候选数、原生运行次数及墙钟耗时。

在 317 名自有干员的存档上，以三星为目标从空场生成 6 个草案，评估 2 个原生候选。第二个方案和独立复放均获三星。V079 引擎共运行 3 次，本机从搜索到验证用时 107.40 秒。编队 12 人，执行 60 次操作，游戏内用时 453.87 秒，击败 39 名敌人，12 名平民全部抵达，剩余生命 2/2。[该次求解的编队与操作表](examples/h8-4-v079.txt)

不提供 worker 时，含乌萨斯平民的关卡返回待验证候选 `candidate`。普通静态关卡可以使用轻量模拟搜索，结果标为 `predicted`。下面的命令可直接使用示例练度。轻量模型用格点寻路和 0.25 秒步长模拟伤害、治疗、阻挡、费用和已建模技能，输出会列出相关限制。[战斗机制知识库](../../docs/kb/index.md#combat)

```powershell
.\target\debug\battle-solver.exe --stage 1-7 --levels $levels --roster tools/battle-solver/examples/roster.json
```

`not-found` 表示预算内未达标，`unverified` 表示现有回放未能给出达标证明。达标返回退出码 0，未找到返回 1，待验证、资源不足或输入错误返回 2。原生搜索需要所选地图的场景和所用干员资源。条件出兵、额外路线和战中分支可能改变实际目标数，这时 `exactEnemyCount` 为 false，通关以原生结算为准。原生回放输入对助战和显式切换形态的干员有限制。

## 冻结测评

主线测评从 V079 冻结题库按章节选关，导出只含阵容、练度、规则与种子的题面。轻量基线、原生候选和失败反馈改进三轮提交均由同一原生裁判逐关评分。默认还会针对残余滞空敌人补查，并仅对改变的提交重新判分。输出保存每关的状态、操作、用时和原生证据，缺少候选的题保留在分母中。需要准备冻结请求目录和同版干员表。[主线测评入口](mainline_benchmark.py)

```powershell
$pkg = "D:/GameData/indexed-package"
python -B tools/battle-solver/mainline_benchmark.py --requests D:/native-batch/requests --solver target/debug/battle-solver.exe --package $pkg --levels $levels --characters D:/GameData/zh_CN/gamedata/excel/character_table.json --worker $worker --output tmp/mainline-evaluation
```

`benchmark.py` 读取仓库 1-7 V079 正式组的名单、技能、种子、目标与操作预算，在各自独立的原生战斗中逐例计分。同条件可以复用求解器自己生成的候选，八个种子分别由现有裁判核对。[测评集及评分规则](../battle-eval/README.md)

```powershell
python -B tools/battle-solver/benchmark.py --mode improved --levels $levels --worker $worker --output tmp/solver-evaluation
```

2026-12-02 的跨章节对照使用 V079 广覆盖题库。在有已匹配原生证据的偶数章节中，各取关卡 ID 排序第一道零附加符文的主线题，共 8 题。7 题为普通档，第 16 章使用题库冻结的 `main_16-02#s` 特殊档。改进过程在同一组题上使用失败反馈。

| 方法 | 通关 | 战败 | 无可评分候选 |
| --- | ---: | ---: | ---: |
| 轻量模拟生成后交原生判分 | 1 | 3 | 4 |
| 首轮原生候选搜索 | 5 | 3 | 0 |
| 根据失守路线调整起手、使用自有召唤物 | 7 | 1 | 0 |

2-4 的冻结名单只有深海色，求解器从实际卡组部署 4 次触手，剩余 4/5 生命。10-2 调整为两次低费部署，赶在猎犬抵达前守住两条路线，剩余 2/3 生命。R8-8 在本次预算内未通关。该题的两个补充草案生成了相同操作，后续批测会在启动原生战斗前合并重复策略。
