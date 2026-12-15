# 战斗求解器

[最终能力验收标准](acceptance.md)涵盖全关卡、自动编队、极限练度、求解效率和实机复现。[能力差距与分阶段实现计划](roadmap.md)列出当前限制、实现顺序和各阶段完成条件。运行前先按[客户端演习说明](../il2cpp-bridge/docs/client-solver.md)准备隔离环境。

## 在真实客户端运行

旧独立战斗进程已移除。原生求解和复验由正在运行的 DTNext 本机私服客户端中的 Lua 执行；求解器不启动游戏，也不自动把账号带入战斗。

~~~powershell
$bridge = 'D:/develop/DoctorateNext/target/release/il2cpp-bridge.exe'
$gamePid = 1234 # 换成已加载 DTNext 客户端桥的实际游戏 PID
.\target\release\battle-solver.exe realtime --bridge $bridge --expected-pid $gamePid start --stage main_01-07 --difficulty 1
# 手动在游戏中进入同一关卡的演习，不能是正式作战。
.\target\release\battle-solver.exe realtime --bridge $bridge --expected-pid $gamePid status
# 结束后用本场的实际原生录像复验，不需要手动重进。
.\target\release\battle-solver.exe realtime --bridge $bridge --expected-pid $gamePid verify
.\target\release\battle-solver.exe realtime --bridge $bridge --expected-pid $gamePid status
# 随时停止求解探针。
.\target\release\battle-solver.exe realtime --bridge $bridge --expected-pid $gamePid stop
~~~

也可直接运行 `il2cpp-bridge client-solver --expected-pid <PID> ...`。Lua 会拒绝不支持的战斗环境；命令成功仅表示已提交动作或读到状态，不能据此判通关。复验必须等到原生录像结算完成并匹配。客户端模式不接受离线候选 JSON，不能用它给离线计划、其他编队或其他种子判分。没有可用客户端或演习入口时，记为不可评测，不算战败。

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
