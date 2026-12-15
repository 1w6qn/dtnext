# 战斗求解器

[最终能力验收标准](acceptance.md)涵盖全关卡、自动编队、极限练度、求解效率和实机复现。[能力差距与分阶段实现计划](roadmap.md)列出当前限制、实现顺序和各阶段完成条件。运行前先按[客户端演习说明](../il2cpp-bridge/docs/client-solver.md)准备隔离环境。

## 从账号求解到演习复验

从仓库根目录运行。准备当前发布对应的关卡 JSON、只读账号存档或同步响应（含 `troop.chars`），以及同次构建的求解器、桥 CLI 和客户端已加载的桥 DLL。以下使用 debug 产物。清单与求解目录都用新路径。

~~~powershell
$solver = '.\target\debug\battle-solver.exe'
$bridge = (Resolve-Path '.\target\debug\il2cpp-bridge.exe').Path
$levels = '.\data\levels' # 换成实际目录，或指定单关的 level_main_01-07.json
$player = '.\tmp\player.json' # 换成要使用的账号名单
$run = '.\tmp\solve-1-7'
& $solver inventory --levels $levels --out .\tmp\stage-inventory.json
& $solver --stage main_01-07 --levels $levels --roster $player --run-dir $run --estimate-fragments
Get-Content -LiteralPath "$run/solution.json"
~~~

`inventory` 不传 `--levels` 时只读元数据。普通、突袭、其他难度变体和仅支持草案的入口分别计数。常驻回顾、集成战略、保全派驻和全息矩阵另列在 `supplemental`，可能与主表重合。地图 `parsed` 只表示能读取关卡结构。玩法目标、原生入口和通关仍须单独核实。

求解默认从名单自动选人选技。可用 `--constraints 文件.json` 限制选择，字段均可省略。例如要求带黑角、禁用夜刀、至多一名术师，并指定银灰入队时携带一技能。

~~~json
{"required":["char_500_noirc"],"banned":["char_502_nblade"],"professionLimits":{"CASTER":1},"lockedSkills":{"char_172_svrash":0},"allowSupport":false}
~~~

`lockedSquad` 可指定完整有序名单，`required` 只锁定部分人选，无须全部部署。`lockedSkills` 从 0 起算。`lockedForms`、`lockedModules` 按干员 ID 检查当前形态和模组，本体写干员 ID，无战斗模组写 JSON 的 `null`。不会自动切形态、切模组、升级或借助战。约束与名单冲突、缺失干员、几何草案或简化名单均拒绝带约束求解。

默认保留动态出兵限制。示例中的 `--estimate-fragments` 对带 `blockFragment` 的出兵、光标、敌情和剧情按静态排程估计，可能影响开技和部署时机。遇到需要精确动态时序的关卡请去掉此选项。关卡 JSON 支持行数组或 `rowSize/columnSize/matrixData` 扁平矩阵，导出时须保留真实路线索引。

**只有 `solution.json` 含 `planId` 时才能继续。** 先在已同步的隔离本机私服打开目标普通或突袭演习的可编辑编队页，移除助战并关闭冲突插件。核对 `plan.json` 后指定允许改写的队伍。下面的命令会写入第 4 队，游戏可在开战时保存队伍。加 `--check-only` 只核对当前选中队伍，不写入、不布置演习。

~~~powershell
$gamePid = 1234 # 换成已加载配套桥的实际游戏 PID
& $solver practice --run-dir $run --bridge $bridge --expected-pid $gamePid --team 4
~~~

看到已布置提示后在 90 秒内手动进入同关演习。程序按封存时刻部署与开技，默认容许延迟 30 tick（求解时可用 `--window-ticks` 设置）。保持结算画面，程序自动请求原生录像复验。中止用下节的 `stop`。每次执行在 `attempt-*` 单独保存编队、初战、复验和最终结果，失败时查看 `result.json` 与 `firstDivergence`。重复执行同一份方案会新增场次。

求解记录包含参数、输入摘要、报告及计时，不复制整份账号。Windows 的 `solverProcess` 只计求解器进程 CPU 时间与峰值工作集。使用同发布的可演习自有队伍，支持部署、无目标开技、撤退和再部署，最多 128 步。执行前核对本地发布、内容包和方案摘要，入场核对应用版本、关卡与实际队伍。客户端实际载入的热更资源版本尚不能独立读取，回执标记 `clientResVersionChecked=false`。

## 地图、失败修正与逐关演习

在仓库根目录加载 `. ./scripts/env.ps1`，用同版内容包和已安装的 PC 游戏提取地图。`--game` 指向包含 `Arknights_Data` 的目录。省略时只用本机发布缓存，输出可能不完整。不会联网补下载。单独验证突袭时传完整关卡键，如 `--stage 'main_01-07#f#'`。关卡编号默认只匹配普通难度。

~~~powershell
cargo run --offline -p data-package --example export-levels -- --game $game --out $levels
~~~

开启 `--estimate-fragments` 后，轻量搜索支持单种预设的 1 级障碍物。先试初始路线，未达标再比较能延长路线的单箱、双箱布局，所有布局共用 `--max-evaluations` 预算。只考虑开局费用可负担的箱子，逐步检查地面路线。若实机开局零杀漏怪，且改道涉及的首波敌人尚未出现，单箱候选可先上干员再等回费放箱。费用和再部署间隔取自内容包，突袭按生效的关卡规则修正。模型按全部箱子已落地估算路径，实际生效时间、可部署性和改道效果由客户端确认。调整初始装置数量的关卡不启用放箱。机制参考 [PRTS 障碍物](https://prts.wiki/w/障碍物) 和 [2-3](https://prts.wiki/w/2-3)，本次适配 PC 2.8.01。

保留原始失败目录。用 `--feedback` 指定失败场次，继承该场已有的修正历史，可重复传入多个场次。必须匹配账号、发布、地图、难度、目标、约束与操作预算。复验只在同局同种子、原生执行完全部操作后明确漏怪战败时才作为负反馈，原始初战和复验分别保存。配置错误、取消、超时、日志不一致和同步失败不会触发自动重搜。新方案会排除已失败的动作与技能组合，调整首漏前的部署位置、开技和回费等待。连续开局零杀漏怪时降低原首发的优先级。操作完成后仍漏怪时尝试在首漏前增援，并优先补防缺少阻挡的地面路线。已观察到的占格会排除相同部署前缀下的冲突格。开局变化后根据召唤物代号降低相关干员原位置及上场后冲突格的评分。同一来源在不同格子多次阻断部署时优先换人。首次漏怪时间取首次观察到漏怪的采样帧。用 `--native-trial` 可另行封存轻量模拟打完整场但未达标的非空方案供试跑，记录为 `candidate`。该选项也允许忽略未建模的预设装置卡，保留地图上可见装置的占格。候选仅在模拟结束且有动作时封存，标明 `trialDevices` 和 `unmodeledDevices`，即使轻量模型满生命也不计预测通过。部分预设激活、分支和环境效果可在保留警告和占格的前提下试跑，见 [允许范围](src/level/trial.rs) 和报告的 `trialMechanics`。缺失机制的候选即使轻量模型达标也只计试跑。几何草案不进入该入口。

~~~powershell
$failed = '.\tmp\round1\attempt-实际场次'
& $solver --stage main_01-09 --levels $levels --roster $player --estimate-fragments --feedback $failed --run-dir .\tmp\round2
# 从已有方案派生一次撤退和再部署。默认回到原格，也可同时指定 --row、--col 和 --direction。
& $solver revise --from $run --run-dir .\tmp\cycle --operator char_497_ctable --retreat-at 20 --redeploy-at 61
# 只去掉障碍物，保留选人、方向和出场时刻，供另开自然新局对照。
& $solver revise --from $crateRun --run-dir .\tmp\without-crates --without-crates
~~~

`revise` 只调整已封存自有编队的操作，保留上游方案摘要，不沿用原预测成绩。冷却、费用、实际可部署格及原生撤退权限由演习确认。需要等自然新局和独立录像复验达标后才计入实机成绩。

[逐关执行脚本](practice-series.ps1)会打开关卡、点击演习按钮、应用指定队伍并开战。只在已同步的隔离私服使用，启用战斗插件，关闭 MAA 和其他战斗控制器，保持主界面或关卡列表。传入已封存的方案目录，或传入完整关卡 ID 和名单逐关求解。普通和突袭的入口分别核对，只点击演习。重复传入同一目录可另开自然新局。

默认失败即停。加 `-ContinueOnDefeat` 后，重搜用完或正常未命中时，核实战败或未达标回执后结算并继续。`-PredictedOnly` 限制封存方案和后续重搜都须预测达标。指定 `-Roster` 与 `-RetryLimit` 后，只有初战结算未达标、未执行完就漏怪战败或确认复验漏怪战败才自动重搜，每关单独计次。遇到操作阻断、身份不匹配、其他复验错误或派生方案时保留现场，检查回执后再继续。每次重搜新建目录，沿用原题面、限制与试跑许可。求解模式可附加 `-Constraints`、设置每次求解的 `-MaxEvaluations` 或显式启用 `-NativeTrial`。

~~~powershell
& .\tools\battle-solver\practice-series.ps1 -LaunchPath $launchPath -Team 4 -RunDir @($run, '.\tmp\round2') -Speed 4 -SkipStory
& .\tools\battle-solver\practice-series.ps1 -LaunchPath $launchPath -Team 4 -Stage 'main_01-07','main_01-07#f#' -Levels $levels -Roster $player -OutputDir .\tmp\series -EstimateFragments -RetryLimit 3 -SkipStory
& $solver inventory --levels $levels --runs .\tmp\series --out .\tmp\verified-inventory.json
~~~

`--runs` 指向各求解目录的直接父目录。按发布、地图摘要、关卡、难度核对编队、初战和重放，输出 `summary.native`、逐关 `attempts` 和 `rejectedRecords`。每关按已证实的最高目标标记，失败场次仍单列。仅核对编队的记录不计演习次数。`firstVerified` 按该关卡的时间顺序统计首次通过所用的实机尝试数、已计时方案的求解耗时和演习命令耗时。同一方案多次开局只计一次求解，未计时的方案用 `untimedPlans` 单列。`summary.native.withoutCrates` 是总尝试中去掉障碍物的对照子集，每条记录以 `parentPlanId` 关联原方案。不同限制和种子需按场次另行比较。

## 批量求解与实机续跑

从仓库根目录运行 [batch.py](batch.py)，使用 Python 3.10 以上和 PowerShell 7。批次只读账号快照，按主表完整关卡 ID 区分难度。只对有地图、可以演习、允许自有队伍的普通、突袭和难度 1 变体求解。专表、剧情和其他未开放入口保留在清单中。首次使用 release 产物时执行以下命令。

~~~powershell
. ./scripts/env.ps1
cargo build -p battle-solver --release
$batch = @('tools/battle-solver/batch.py', '--root', 'tmp/battle-round')
python @batch solve --levels $levels --roster $player --jobs 10 --native-trial
python @batch status
python @batch practice --sample --include-trials --preview  # 只写 queue.json，不操作客户端
# 仅在已同步的隔离私服菜单执行，允许改写第 4 队。先按分区、入口、候选原因和装置组合抽样。
python @batch practice --launch $launchPath --team 4 --sample --limit 10 --skip-story
# 继续指定范围，允许试跑候选，优先处理有可用反馈的失败关，每关再允许两次重搜。
python @batch practice --launch $launchPath --team 4 --prefix main_03- --include-trials --retry-failed --retry 2 --skip-story
~~~

- `solve` 复用每个工作进程内的内容包和名单，按关计时，超时后替换该进程。默认使用静态出兵估算，首轮预算 192 次，未达标再用最多 256 次尝试首漏路线补防、延迟开技或一次撤退换位，单关超时 120 秒。分别用 `--budget`、`--refine`、`--timeout` 调整。单关 CLI 用 `--refine-evaluations` 开启追加搜索，默认 0。可重复传 `--history` 指向旧求解目录的直接父目录，等同于给 `inventory` 追加 `--runs`。只跳过同名单、无额外编队约束、满生命零漏且通过独立复验的关卡，去箱对照不计入。批次绑定发布、内容、地图、求解器、名单、预算和候选权限。重复原命令只补未完成项，换输入时新建批次。
- `practice` 串行执行。演习脚本默认允许 18,000 个原生 tick，提前结束不会用满预算。批量默认 32×，先扫预测达标方案，不在单关反复重试。可用 `--speed 16` 降速。高倍速可能错过操作窗口。普通队列跳过已尝试的关卡，`--retry-failed` 从本批末次明确失败重搜。原先因不足 18,000 tick 的预算耗尽而中断的场次，确认返回菜单后可用更大预算重新开局执行原方案。已达标关仍跳过。只有 `--include-trials` 允许执行试跑候选。抽样按预计时长从短到长选取尚未尝试的组，不能代替最终逐关验收。可重复指定 `--prefix`。两个阶段均可用 `--limit` 限定本轮关卡数。`practice --action skill`、`retreat` 或 `stageDeploy` 可筛选动作。创建批次目录中的 `pause` 文件可在下一关开始前暂停实机队列。
- 客户端在计划中断时归还倍率。启用 `-ContinueOnDefeat` 后，脚本遇到确认的动作超窗或 tick 耗尽，只对仍在进行的同场本地演习恢复指定倍率，等待自然结束，不再提交动作。动作超窗时若指定倍率大于 16 且仍有重试预算，另开 16× 演习，原失败照常保留。未知异常和复验评级不符时停下检查。
- `runs` 保存封存方案、失败与重搜记录，`work` 保留中断现场。`status` 重新核验并更新 `inventory.json` 和 `summary.json`，分别查看原始回执索引与按关卡汇总的进度、原因、离线耗时和同方案成败混合记录。单个通过样本计入覆盖，不证明跨种子稳定。索引、摘要或回执异常时停止，先核对现场。不同批次不能同时操作同一客户端。

## 在真实客户端运行现场策略

旧独立战斗进程已移除。原生求解和复验由正在运行的 DTNext 本机私服客户端中的 Lua 执行；求解器不启动游戏，也不自动把账号带入战斗。

~~~powershell
$bridge = 'D:/develop/DoctorateNext/target/release/il2cpp-bridge.exe'
$gamePid = 1234 # 换成已加载 DTNext 客户端桥的实际游戏 PID
$solver = '.\target\release\battle-solver.exe'
$rt = @('realtime', '--bridge', $bridge, '--expected-pid', $gamePid)
& $solver @rt start --stage main_01-07 --difficulty 1
if ($LASTEXITCODE) { throw '现场任务未启动' }
# 在轮询期间手动进入同关的普通演习。等到结算页再请求复验，原生战斗实例可能已经释放。
$battleId = $null
do {
    Start-Sleep -Milliseconds 450
    $state = & $solver @rt status | ConvertFrom-Json
    if ($state.source -ne 'live' -or $state.stage -ne 'main_01-07' -or
        ($battleId -and $state.battleId -ne $battleId)) { throw '现场任务已变化' }
    if ($state.battleId) { $battleId = $state.battleId }
} while ($state.status -in 'armed','running')
$state
if ($state.status -eq 'observed_finish' -and $state.nativeResult -eq 1 -and $state.canVerify) {
    & $solver @rt verify
    # 重放期间保持画面，反复查询直到退出 rechecking。
    do {
        Start-Sleep -Seconds 1
        $result = & $solver @rt status | ConvertFrom-Json
        if ($result.battleId -ne $battleId) { throw '复验场次已变化' }
    } while ($result.status -eq 'rechecking')
    $result
}
# 需要中止时另行执行 & $solver @rt stop
~~~

也可直接运行 `il2cpp-bridge client-solver --expected-pid <PID> ...`。在 `realtime` 的动作前加 `--record-dir <目录>` 可逐次保存回执。现场策略的 `start` 不接收离线计划，不能给其他方案、编队或种子判分。命令成功仅表示已提交动作或读到状态。复验必须等到原生录像结算完成并匹配。没有可用客户端或演习入口时，记为不可评测，不算战败。

## 离线编队与操作候选

离线搜索仍可读取内容包、关卡 JSON 和只读存档。输出的 `predicted` 为轻量模型预测，`candidate` 为几何和规则生成的候选，都未经过原生验证。`not-found` 仅表示当前搜索未找到满足目标的方案。用 `--draft-index` 选择第 N 个候选，从 0 开始；`--draft-feedback` 可读取同题面的旧 `candidate.json` 与 `result.json` 辅助生成候选，不能证明新候选通关。

~~~powershell
.\target\release\battle-solver.exe --stage 1-7 --levels $levels --roster $player --json
.\target\release\battle-solver.exe --stage 1-7 --levels $levels --roster $player --draft-index 0 --json
.\target\release\battle-solver.exe matrix-list --package $pkg --score 25
.\target\release\battle-solver.exe --stage level_recalrune_01-02 --matrix-score 25 --package $pkg --levels $levels --roster $player --draft-index 0
~~~

全息模式可用 `--matrix-selection` 选择另一组同分指标；此入口只产出草案，不代表客户端支持该玩法的自动复验。工具返回码 0 表示找到轻量预测，1 表示轻量搜索未命中，2 表示草案待验证或处理失败；自动化调用时结合 JSON 的 `status` 区分。

## 计划与历史证据导出

- `--export-dir <新目录>` 默认导出文字操作和 MAA 作业，也可用 `--export-format text,maa` 明确指定。文字坐标从左下角起算，MAA 坐标从左上角起算。
- `battle-solver export <求解报告或目录> --out <新目录>` 可以重新导出已有报告，也支持 `-` 从标准输入读取。产品 CLI 的文字、MAA 和 BattleReplay 导出全部使用 Rust，不依赖 Python；格式可用逗号分隔或重复 `--format`，独立导出默认全部格式。
- 历史 `battleReplay.b64` 仍要求匹配的原生通关证据；证据另存时用 `--proof-dir`。导出前核对请求／结果摘要、种子、编队、操作序列、原生结算及 pending/retry 队列；严格复放还须逐条匹配生成阶段的原生 Journal。未验证的报告请用 `--format text,maa`，不会生成冒充原生录像的文件。只验证既有证据，不启动游戏或重放。
- 三种产物仍为 UTF-8 `operations.txt`、MAA `maa.json` 和含 `default_entry` 的 Base64 ZIP `battleReplay.b64`。JSON 键顺序、ZIP 压缩字节可能与旧导出器不同，字段语义不变。外部报告、角色表、关卡及证据 JSON 每文件最多 20 MiB，操作最多 10,000 条；所有格式先验证成功后再发布新目录，不覆盖既有目录。
- 已有完整原生证据时，可用 [mainline_report.py](mainline_report.py) 汇总各关成绩。

`mainline_report.py`、`corpus_problem.py` 及其共用的 `archived_report.py`、`replay_format.py`、`replay_input.py` 等脚本仅保留作历史证据取证和离线资料整理，未接入产品 CLI，不参与当前 Lua 演习求解与复验。它们仍是独立 Python 工具，不代表已迁移或恢复旧独立战斗进程。
