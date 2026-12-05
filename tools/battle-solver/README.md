# 战斗求解器

输入关卡和玩家实际持有的干员，输出编队、技能、坐标、朝向和操作时间。默认目标 `perfect` 要求满生命、三星、全目标结算和零漏怪。使用 `--goal clear` 寻找任意通关解。

## 以 H8-4 为例

在仓库根目录运行。将三个路径换成自己的玩家存档、与游戏版本匹配的 LevelData 和已准备的原生 worker。[隔离原生 worker 的准备说明](../il2cpp-bridge/worker/README.md)

```powershell
. ./scripts/env.ps1
cargo build --release -p battle-solver
$player = "D:/GameData/player.json"
$levels = "D:/GameData/zh_CN/gamedata/levels"
$worker = "D:/workers/v079/slot-0"
.\target\release\battle-solver.exe --stage H8-4 --roster $player --levels $levels --verify-with $worker --low-latency --goal perfect --seed 17 --max-evaluations 15 --native-candidates 5 --max-actions 150 --max-seconds 1150
```

- 关卡接受编号或 stageId。H8-4 的地图在 `obt/hard/level_hard_08-04.json`，也接受用双下划线展开目录的文件名，或直接指定该 JSON。
- 存档接受 `troop.chars`、同步响应中的 `user.troop`、单个 troop 分区或简化名单。完整存档按当前形态枚举已解锁的技能和各自的专精，使用实际等级、精英阶段、潜能、信赖和已装模组。简化名单只搜索给出的技能。其 `phase`、`skillIndex` 从 0 开始，`skillLevel` 为实际 1 至 10 级，支持直接提供 `favorBattlePhase`。
- 缺省内容包跟随 `data/resources/current.json`，可用 `--package` 指定已索引内容包。[内容包说明](../../docs/data/01-tables.md)
- `--max-squad`、`--max-actions`、`--max-seconds` 分别限制编队人数、玩家操作数与最后可操作的游戏秒数。`--max-evaluations` 限制快速评估的草案数，`--native-candidates` 限制原生候选数。可重复传入 `--verify-with`，每个路径必须是独立的 worker 副本。并行批次完成后即检查是否已达标。
- `--json` 输出结构化结果。`--native-output` 可指定新的证据目录。目录下的 `solution.json` 保存最佳结果，每个评估目录保存当时提议的操作与原生报告。部署格的行、列从 0 开始，原点在左下角。
- 在 Windows 上专门求解一个关卡时可加 `--low-latency`，候选生成与最终复放都会向系统请求该 worker 的高性能调度。
- `--continue-from` 可将同关卡、内容包、种子、目标和干员练度的既有搜索用作下一次的起点。程序重新验证新方案。`--draft-index N` 可单独导出指定编号的原生候选，用于把实战评估交给冻结测评集。

## 外部原生复验器

同机前端可使用 `--external-native-verify` 配合 `--verify-with`，并设置 `DTNEXT_NATIVE_VERIFY_NODE` 和 `DTNEXT_NATIVE_VERIFY_SCRIPT` 为两个本机绝对文件路径。求解器用标准输入传递候选 JSON，用标准输出接收原生结算 JSON，传入隔离 Worker 和本轮证据目录。有外部复验器时不会使用轻量模拟筛选。此入口不会在未配置时回退到 Python；普通命令的现有使用方式不变。

## 离线原生逐 tick 求解

`battle-solver realtime` 接收已选定的编队。题面包含 `stageId`、`levelId`、`seed`、`expectedEnemies`、与候选输入格式一致的 `squad`，另可提供 `runeList`。可从已有的 `candidate.json` 用 PowerShell 的 `Select-Object stageId,levelId,seed,expectedEnemies,squad` 取出题面，并用 `ConvertTo-Json -Depth 12` 保存为 UTF-8。每关执行一次原生决策对局。完美结算会启动新 Worker 进程独立复放。

```powershell
$env:DTNEXT_WORKER_SCRATCH = "D:/workers/low-scratch"
.\target\release\battle-solver.exe realtime --input D:/input/realtime.json --worker D:/workers/v079/slot-0 --output D:/evidence/realtime-01
```

低完整性 Worker 需要已创建且带可继承 Low 完整性标签的临时目录。输出使用新目录。策略从空 Journal 开局，在每次 `ManualFrameTick` 前读取当前费用、可部署卡、原生可建造格、技能就绪状态和敌人位置。策略每拍最多提交一个部署或开技，原生引擎推进后核对队列，撤销该拍被推迟的提案。每次开技后须观察到就绪状态解除或换上新的干员实例，才允许再次开同一技能。

行商和处决者首次上场时，优先给其他已就绪干员选位。如果另一张可出场的常规卡只差少量费用（差额不超过当前候选的部署费），策略会存费。敌人距出口至多一格，或费用连续 90 个战斗 tick 未变化时，策略允许花掉这笔预留费用。原生回执确认首次部署后，该干员可按正常牌序再部署。

当两条地面路线的出口相距至少三格时，策略用场上存活敌人的原生路线终点和地面干员的阻挡位置，为先锋、近卫、重装和特种选择部署区域。出口两格内已有阻挡时优先补防其他出口，已逼近出口的敌人仍可获得支援。部署前继续检查当前费用、卡牌就绪状态和格位合法性。

| 参数 | 默认值 | 含义 |
| --- | ---: | --- |
| `--tick-us` | 4000 | 每拍决策的墙钟期限，扫描中及提交前检查 |
| `--tick-work` | 512 | 每拍允许的工作量检查次数 |
| `--decisions` / `--actions` | 18000 / 128 | 整局决策次数及操作提案次数上限，被原生引擎拒绝的提案也占一次 |
| `--max-ticks` / `--worker-seconds` | 18000 / 120 | 每次原生运行的战斗帧上限及 Worker 进程墙钟上限，独立复放沿用相同设置 |

耗时直方图统计决策回调，包含提交调用。原生战斗推进和帧后回执另行执行。时间预算采用协作式检查。原生调用及 Windows 调度可能使单次回调耗时超过期限。超时或工作量耗尽会丢弃尚未提交的操作。策略读取异常会停止该局的后续决策，Worker 可继续推进并保留异常证据。预算耗尽后的自然结算仍按真实战况记录。

`summary.json` 保存预算、耗时直方图、就绪证据、每个提案与原生回执。`actions.json` 从实际 Journal 对齐决策帧、实际生效帧及序号。`generation` 和 `strict` 保留编队、种子、资源和引擎指纹、原生输出及执行脚本。复放只读取实际操作日志，逐项核对操作、结算、帧数和有效战斗随机流。对于 LegacyRandom，额外验证未使用的继承随机流在每次对局内从未推进。返回码 0 表示独立复放完美通过，1 表示本次原生结算未达完美，2 表示未评分或输入错误。

## 搜索与判定

搜索从关卡的地形、路线、出兵、部署费用和自有干员出发。先按各路线的预计抵达时间、敌方防御和法抗、干员射程、阻挡与治疗覆盖筛选阵容，再让原生战斗检验入围候选。H8-4 的 51 个结算目标包含 39 名敌人和 12 名平民。对「不息恶火」的拦截只考虑平民同一行、实际位于火球前方的可部署格。[不死的黑蛇技能资料，修订 447006](https://prts.wiki/w/%E2%80%9C%E4%B8%8D%E6%AD%BB%E7%9A%84%E9%BB%91%E8%9B%87%E2%80%9D?oldid=447006)

原生运行提供实际击杀、漏怪、结算时刻和未执行的操作。本批没分到 Worker 的候选进入限长候选队列，按最新原生漏怪记录重新排序；草案额度用尽后仍可用余下的原生预算复验队列。下一批候选可保留站得住的开局，针对漏过的敌种移动站位、更换技能和重新分配防护。生成策略可以等待原生费用和技力就绪。达到目标后，程序将实际发生的玩家操作冻结成时间表，再交给普通原生回放独立执行。`verified` 对应这条时间表的自然结算。结果同时记录搜索过的草案数、候选数、原生运行次数及墙钟耗时。

使用 `--verify-with` 开始新搜索时，已支持轻量模拟的关卡可先复放一个预计达标的固定时间表。这次复放占用一个原生候选名额。若首案通关但未达到目标，且仍有轻量预算与至少两个原生名额，求解器可用较小预算生成另一个方案。相同的编队和时间表只复放一次，至少一个名额留给常规原生搜索。只允许一个原生候选时直接使用原生搜索。轻量搜索和原生草案筛选各自最多使用 `--max-evaluations` 次，结果通过 `lightweightEvaluations` 和 `drafts` 记录两者的用量。

普通关卡还会记录实际漏过的敌种、干员阵亡和敌人经过的格子。下一案据此调整拦截点、对空朝向和治疗覆盖，可在费用与冷却允许时重新部署阵亡干员。求解与冻结题面的测评共用这一修正方法。原生搜索遇到部署未展开或击杀不到一半已知敌人的败局时，会优先试一次不同首发。能更换首发的反馈修正也可直接入选。敌人只有原生面板时，候选按已知路线和出生时刻布防，最终击杀、漏敌与胜负由 worker 计算。

地图带 `night` 标记时，视野会改变开局及战斗中的可部署格。计划格不可用时，已就绪的干员会改到附近可部署格。附近没有合适格子时，求解器可用关卡发放的骑士之徽照亮计划格。道具部署计入操作预算，实际牌组身份和落点写入操作表，并用普通原生回放复核。[长夜临光战场规则，修订 431462](https://prts.wiki/index.php?oldid=431462)

在 317 名自有干员的存档上，以满生命三星为目标从空场生成 6 个草案，评估 2 个候选。首个候选只保住 1 点生命，求解器据此调整后半场开技。第二个候选独立复放后剩余生命 2/2，击败 39 名敌人，12 名平民全部抵达。V079 引擎共运行 3 次，搜索到验证用时 61.48 秒。12 人编队执行 61 步，游戏内用时 453.87 秒。其中一次需要在 65.133 秒主动撤退占格的魂灵之影，再部署玛恩纳。

不提供 worker 时，轻量模拟对已建模的伤害、治疗、阻挡、费用和技能使用 0.25 秒步长，通关结果标为 `predicted`。使用完整存档时，默认技能和已建模的其他已解锁技能共享同一干员名额，求解器会分出部分评估预算尝试换技。遇到护送、动态符文、条件出兵或轻量模型无法解释的敌人能力时，求解器根据真实地图、可见排程和编队练度给出 `candidate`，并说明需要原生验证的部分。新指令可由匹配版本的游戏引擎执行，未知动态出兵以原生结算计数。输入中的无效地图坐标和损坏数值会报错。[战斗机制知识库](../../docs/kb/index.md#combat)

轻量模拟按内容包的特性和已装模组定期扣除行商的费用。费用不足时，行商自动撤退并释放部署名额。老鲤首次获得「有备无患」护盾时的替代扣费也计入模型。护盾被晕眩或冻结消耗后的再次扣费由原生验证覆盖。[老鲤天赋与模组，修订 435020](https://prts.wiki/index.php?oldid=435020)

战术演习的击杀回费从关卡全局效果读取。击杀后增加的费用可用于后续部署，仍受关卡费用上限约束。V079 的 LS-4 每次击杀回 3 费。[LS-4 关卡说明](https://prts.wiki/w/LS-4)

轻量模拟支持按战斗、出兵波次或出兵片段时钟停驻的路线检查点。若敌人到达检查点时已超过指定时刻，就继续移动。原生搜索在给完整阵容评分时计入这些停驻时刻，复用各路线的预计抵达时间与可攻击区间。V079 的 LS-5 首个敌人在检查点等到出兵片段开始后 55 秒。[敌人移动规则，修订 455918](https://prts.wiki/index.php?title=敌人移动&oldid=455918)

```powershell
.\target\release\battle-solver.exe --stage 1-7 --levels $levels --roster D:/input/roster.json
```

`not-found` 表示预算内未达标，`unverified` 表示现有回放未能给出达标证明。达标返回退出码 0，未找到返回 1，待验证、资源不足或输入错误返回 2。原生搜索需要所选地图的场景和所用干员资源。条件出兵、额外路线和战中分支可能改变实际目标数，这时 `exactEnemyCount` 为 false，通关以原生结算为准。冻结阵容从同版皮肤表与形态表还原升变干员，使用基底实例和对应形态的技能。输入须使用自有干员。

## 导出操作与录像

求解时加 `--export-dir <新目录>`，或对已有的求解结果运行 `export`。默认一次生成以下三个文件。

| 文件 | 用法 |
| --- | --- |
| `operations.txt` | 中文编队、练度和逐步操作。时间从开局起算，坐标为左下角起算的（行, 列）。 |
| `maa.json` | MAA 本地作业。指定技能槽和升变职业，专精、潜能、信赖和模组列在作业详情中。坐标按左上角起算的 [列, 行]，在一倍速下从识别开局卡组后计时。连续点击和设备延迟会影响实战时机。 |
| `battleReplay.b64` | 客户端 `battleReplay` 字段使用的 Base64 ZIP。保留原生 Journal、种子、编队实例和通关结算，可交给 worker 的录像读取器。 |

```powershell
.\target\release\battle-solver.exe export tmp/h8-search --out tmp/h8-exports
.\target\release\battle-solver.exe --stage 1-7 --levels $levels --roster $player --export-dir tmp/1-7-exports --export-format text,maa
```

导出录像需要入选候选的原生通关证据。在移动整个搜索目录后仍可直接导出，证据单独存放时用 `--proof-dir` 指定。候选和模拟预测可选 `--format text,maa`。旧版结果用 `--levels` 补地图高度，需要召唤物名称或升变职业时再提供 `--characters character_table.json`、`--forms char_patch_table.json`。每次导出使用一个新目录。[MAA 战斗流程协议](https://docs.maa.plus/zh-cn/protocol/copilot-schema.html)

## 活动关卡 DS-1

2026 年 12 月 2 日使用国服 V080 和同一份 317 人存档，从 DS-1「小仙女」的实际出兵、地图和练度生成首个候选。8 人编队执行 7 次部署、7 次开技。生成和严格复放都在游戏内 114.30 秒击败 13 名敌人，3/3 生命、三星。正式求解入口共用 17.40 秒，另将导出的 BattleReplay 回读并重放，三星结算一致。[活动公告](https://ak.hypergryph.com/news/4913)

```powershell
.\target\release\battle-solver.exe --stage act56side_01 --package $v080Package --levels $levels --roster $player --verify-with $ds1Worker --low-latency --seed 17 --max-evaluations 1 --native-candidates 1 --export-dir tmp/ds-1-exports
```

## 冻结测评

主线测评从 V079 冻结题库按章节选关，导出只含阵容、练度、规则与种子的题面。轻量基线、原生候选和失败反馈改进三轮提交均由同一原生裁判逐关评分。默认还会针对残余滞空敌人补查，并仅对改变的提交重新判分。输出保存每关的状态、操作、用时和原生证据，缺少候选的题保留在分母中。需要准备冻结请求目录和同版干员表。[主线测评入口](mainline_benchmark.py)

```powershell
$pkg = "D:/GameData/indexed-package"
python -B tools/battle-solver/mainline_benchmark.py --requests D:/native-batch/requests --solver target/release/battle-solver.exe --package $pkg --levels $levels --characters D:/GameData/zh_CN/gamedata/excel/character_table.json --worker $worker --output tmp/mainline-evaluation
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

2-4 的冻结名单只有深海色，求解器从实际卡组部署 4 次触手，剩余 4/5 生命。10-2 用两次低费部署守住开局，剩余 2/3 生命。随后加入护送关的滞空威胁估计与出口后备，R8-8 在同一套正式裁判下以 1/3 生命通关，八题全部通过。用原生搜索入口从空场重跑 R8-8，第一个候选即通过严格复放。

## 全息作战矩阵

用同一版本的内容包和原生 worker 求解全息关卡。内容包的 `crisis_v2_table.RecalRuneData` 决定有哪些关卡、每组必须选择的基础指标、互斥的附加指标及分值。国服 V079 包含两批共八关，每关最高 25 分。[全息作战矩阵规则，修订 407538](https://prts.wiki/index.php?title=全息作战矩阵&oldid=407538)

```powershell
.\target\release\battle-solver.exe matrix-list --package $pkg --score 25
.\target\release\battle-solver.exe --stage level_recalrune_01-02 --matrix-score 25 --package $pkg --levels $levels --roster $player --verify-with $worker --goal clear --seed 17
python -B tools/battle-solver/full_matrix.py --solver target/release/battle-solver.exe --package $pkg --levels $levels --roster $player --worker $worker --output tmp/matrix-25-results
```

将 `matrix-list` 的 JSON 传给场景准备工具的 `--matrix-inventory`，与同版原生 `--scene-overrides` 一起解析矩阵关卡复用的场景。求解使用矩阵自身的 LevelData。可用 `--matrix-selection` 指定另一组同分指标。批跑可重复指定独立的 `--worker`，增大 `--attempts` 并沿用输出目录可以接续使用同一存档和种子重试。

候选使用指标改变后的部署成本、可部署格和敌人路线。原生候选与严格复放分别应用同一组官方指标，核验基础组、互斥和总分。以三星结算确认矩阵计分，原生判定可放行的敌人遵循关卡规则。批跑报告 `report.json` 记录各关通关状态，成功项提供操作表和 BattleReplay。独立运行原生回放时保留同一目录中的 `request.json` 与 `mode-context.json`。

## 全主线测评

V079 的 753 个作战难度档均已尝试，逐章、逐难度成绩和未判分原因见[全主线实测结果](results-v079.md)。

求解启动只打开战斗使用的 11 张内容表及其索引，按存档形状提取编队所需分区。对同一份 317 人存档交替运行 11 对独立 release 进程，单个草案的中位墙钟从 154.0 降至 100.8 毫秒（H8-4）、156.5 降至 114.5 毫秒（DS-1）、173.5 降至 123.6 毫秒（1-3）。这一计时到输出草案为止，生成的编队、练度与操作逐字节相同。

全量入口从官方关卡表和区域表枚举可作战的主线、支线、训练与绝境关卡。各难度保留自己的 stageId，同一显示编号下的标准、磨难、剧情体验、突袭等作战档分别判分。纯剧情节点和临时挂在主线区域的活动关不计入。冻结题面沿用原练度、阵容、技能和随机种子，其余自由编队关卡使用指定玩家存档与种子。目标为任意通关，另记剩余生命和星级。[关卡清单](mainline_inventory.py)

```powershell
. ./scripts/env.ps1
cargo build --release -p battle-solver
$tables = "D:/GameData/zh_CN/gamedata/excel"
python -B tools/battle-solver/full_mainline.py --stage-table "$tables/stage_table.json" --zone-table "$tables/zone_table.json" --characters "$tables/character_table.json" --requests D:/native-batch/requests --roster $player --package $pkg --levels $levels --solver target/release/battle-solver.exe --worker $worker --output tmp/all-mainline --seed 17 --candidates 2
```

可多次传入独立的 `--worker`。每张地图先尝试一个候选，早期失守后优先调整低费起手，阵容已展开仍然失守时可集中阻挡、治疗与输出守住出口。护送目标面临长期滞空敌人时优先安排对空与后备。相同地图、编队、练度、种子与附加规则可以复用本次搜索已经验证过的操作，各难度仍以自己的关卡 ID 重新战斗。生命上限高于已知目标总数时，可先用普通原生回放直接验证零操作通关。固定编队关卡由原生关卡预设组队，目前评估零操作方案。

`report.json` 按全量分母列出首轮及追加搜索的通关数、失败数、未判分数、原生场次及累计用时。每一条通关都对应原生引擎实际完成的普通回放，报告区分关号与难度档。逐关证据在 `cases` 下，并行墙钟时间在 `timing.json`。使用同一输出目录和 `--resume` 可接续原测评并追加候选预算。[全量入口](full_mainline.py) · [原生场景准备](prepare_mainline_scenes.py)（加 `--all-stages` 包含活动和难度变体，`--stage <完整关卡ID>` 可重复传入；可用 `--level-routes` 导入同版原生路径结果，数据别名与场景别名分别核对；同场景关卡各自校验 LevelData 依赖。）

场景准备的 `--worker-binary` 可为独立工作目录安装同源码 release worker。多批共用一台机器时，`--min-free-mib` 可按可用内存错开进程启动。用多个批次复核时，可用 `--stage` 选择特定难度档，`--draft` 指定候选编号。合并成绩时会逐项检查题面、种子、关卡数据及原生证据。输出包含逐章汇总、每个难度档的成绩表与原生战报路径。[成绩汇总工具](mainline_report.py)

要把同版本关卡表中有战斗地图的活动、日常、剿灭等也算进分母，可在 `full_mainline.py` 后加 `--all-stages`；保留主线冻结输入，其他有场景的关卡用固定存档。缺地图或缺匹配场景时单列未评分，不作为败局。多个原生槽的资源内容不一定相同。如果留存的 Unity 日志明确指出某关缺少依赖，可加 `--require-bundle <关卡ID>=<相对资源路径.ab>`，可重复传入；即使场景存在，也只将该关分配给包含这些依赖的槽。所有槽缺依赖时标为 `missing-native-dependency`，不会发起战斗。用新的输出目录复测，不混入原报告。原生 LevelData 导出若将布尔值序列化为 0/1，用 `normalize_native_level.py --input <原始导出> --output <新文件>` 准备求解器输入，原生评分仍使用原始资源。低完整性 Worker 如需避免写入 LocalLow，可将 `DTNEXT_WORKER_SCRATCH` 设到已存在、独立且继承 Low 完整性标签的专用临时目录；不要改 Worker 或游戏目录的权限。
