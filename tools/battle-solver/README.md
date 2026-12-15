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

`inventory` 不传 `--levels` 时只读元数据。主表分组与[能力评估](roadmap.md#当前发布能进入哪些路径)一致。常驻回顾、集成战略、保全派驻和全息矩阵另列在 `supplemental`，可能与主表重合。地图 `parsed` 只表示能读取关卡结构。玩法目标、原生入口和通关仍须单独核实。

求解默认从名单自动选人选技。可用 `--constraints 文件.json` 限制选择，字段均可省略。例如要求带黑角、禁用夜刀、至多一名术师，并指定银灰入队时携带一技能。

~~~json
{"required":["char_500_noirc"],"banned":["char_502_nblade"],"professionLimits":{"CASTER":1},"lockedSkills":{"char_172_svrash":0},"allowSupport":false}
~~~

`lockedSquad` 可指定完整有序名单，`required` 只锁定部分人选，无须全部部署。`lockedSkills` 从 0 起算。`lockedForms`、`lockedModules` 按干员 ID 检查当前形态和模组，本体写干员 ID，无战斗模组写 JSON 的 `null`。不会自动切形态、切模组、升级或借助战。约束与名单冲突、缺失干员、几何草案或简化名单均拒绝带约束求解。

默认保留动态出兵限制。示例中的 `--estimate-fragments` 仅对带 `blockFragment` 的普通出兵启用静态排程估计，可能影响开技和部署时机。遇到需要精确动态时序的关卡请去掉此选项。关卡 JSON 支持行数组或 `rowSize/columnSize/matrixData` 扁平矩阵，导出时须保留真实路线索引。

**只有 `solution.json` 含 `planId` 时才能继续。** 先在已同步的隔离本机私服打开目标普通演习的可编辑编队页，移除助战并关闭冲突插件。核对 `plan.json` 后指定允许改写的队伍。下面的命令会写入第 4 队，游戏可在开战时保存队伍。加 `--check-only` 只核对当前选中队伍，不写入、不布置演习。

~~~powershell
$gamePid = 1234 # 换成已加载配套桥的实际游戏 PID
& $solver practice --run-dir $run --bridge $bridge --expected-pid $gamePid --team 4
~~~

看到已布置提示后在 90 秒内手动进入同关演习。程序按封存时刻部署与开技，默认容许延迟 30 tick（求解时可用 `--window-ticks` 设置）。保持结算画面，程序自动请求原生录像复验。中止用下节的 `stop`。每次执行在 `attempt-*` 单独保存编队、初战、复验和最终结果，失败时查看 `result.json` 与 `firstDivergence`。重复执行同一份方案会新增场次。

求解记录包含参数、输入摘要、报告及计时，不复制整份账号。Windows 的 `solverProcess` 只计求解器进程 CPU 时间与峰值工作集。方案仅支持同发布的普通自有队伍、部署和无目标开技，最多 128 步。执行前核对本地发布、内容包和方案摘要，入场核对应用版本、关卡与实际队伍。客户端实际载入的热更资源版本尚不能独立读取，回执标记 `clientResVersionChecked=false`。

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
