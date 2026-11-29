# 本机 Stronghold RL 基线与《规程》适配检查

DoctorateNext 自研的休整期训练入口另见 [stronghold-lab](../stronghold-lab/README.md)；两套环境、训练器和权重互不依赖。

本工具固定下载 Stronghold-RL、它要求的游戏提交和 act3 活动数据，建立可追溯的本机运行目录。
目前可执行的训练基线是 act2autochess《盟约》；act3autochess《规程》已实现版本化源数据目录、
干员战斗体属性编译及隔离载入步进检查，尚未实现完整环境。train 明确拒绝 act3，避免把旧版训练误标成规程。

## 本机环境

已核对 Windows x64、Python 3.14、Node 24、RTX 5070 Laptop 8 GB。
虚拟环境通过 system-site-packages 只读复用已有 PyTorch / NumPy，新增依赖安装到项目内 venv，
不是完全隔离环境。实际 Python、Torch、NumPy、GPU 及源代码摘要写入每次训练的 manifest。
环境准备里的 gRPC wheel 当前只适配 Windows x64 与所运行 Python 的 CPython ABI。

所有命令从 DoctorateNext 根目录执行。源码、wheel、数据、日志和模型保存在工具目录内、
由独立 .gitignore 排除的 tools/stronghold-rl/.work。它是需要保留的训练工作区，不是临时缓存。
不更改全局 Python、原游戏安装或业务服务。

## 准备

    python -B tools/stronghold-rl/bootstrap.py fetch
    python -B tools/stronghold-rl/bootstrap.py prepare
    python -B tools/stronghold-rl/bootstrap.py environment

versions.json 固定上游提交。fetch 保存下载 URL、大小与 SHA-256；prepare 保留原始源码，
在独立 game 副本应用上游四个补丁和 Windows 兼容改动，记录修改文件摘要。
不执行上游 setup.sh，不对已有检出执行 reset 或清理。已有目录与收据不符时停止供人工检查。

environment 为日志依赖准备固定版本 wheel。元数据和预期 SHA-256 来自官方 PyPI；
文件经清华镜像下载并逐个校验，之后 pip 只从本地 wheelhouse 安装。
wheelhouse/provenance.json 同时保存官方 URL、实际下载 URL 和摘要。

## 验证和差异审计

    tools/stronghold-rl/.work/venv/Scripts/python.exe -B tools/stronghold-rl/local.py smoke
    tools/stronghold-rl/.work/venv/Scripts/python.exe -B tools/stronghold-rl/local.py audit
    python -B tools/stronghold-rl/local.py compile-act3
    python -B tools/stronghold-rl/test_local.py -v

smoke 检查随机策略完整对局、同种子 teacher/legacy 对照、多进程异步收包、
同步控制消息穿插、错误计数及自有 Node 子进程退出。
audit 生成 reports/act3-compatibility.json，列出策略、羁绊 ID 差异和模式回合差异。
目录存在只表示数据条目存在，不表示对应机制已实现或在当前模式可选。

compile-act3 读取新结构 activity.AUTOCHESS.act3autochess.V3_1，而非旧构建器的
AUTOCHESS_SEASON。它验证固定来源和 2090 项明确的源数据引用，输出 season/shared 原始数据、
策略/羁绊/效果连接结果及固定排序词表。重复黑板项、valueStr 和 null 保持原样，
未将目录编译冒充属性计算或规则执行。当前赛季定义有 26 个羁绊，全局元数据有 27 个，
两者分别保留。产物采用内容和来源共同寻址，重复构建字节一致；已有产物漂移时停止。
入口索引为 .work/reports/act3-catalogue.json，manifest 的 trainingAllowed 始终为 false。

## 《规程》战斗体编译与引擎载入检查

    python -B tools/stronghold-rl/local.py fetch-act3-runtime
    python -B tools/stronghold-rl/local.py compile-act3-roster
    python -B tools/stronghold-rl/local.py probe-act3-bodies
    python -B tools/stronghold-rl/test_act3_runtime.py -v
    node --test tools/stronghold-rl/test_roster_act3.mjs tools/stronghold-rl/test_probe_act3.mjs

fetch-act3-runtime 额外获取同一固定数据提交的 character、skill、range、uniequip、battle_equip、
char_patch 六张表，合计 36,836,397 字节。各文件同时保存来源、大小和 SHA-256，之后的编译完全离线。
char_patch 用于验证并选择医疗阿米娅模板，不能将基础 char_002_amiya 误当作术师战斗体。

compile-act3-roster 复用固定原始源码的纯属性构建器，不调用旧版 GameData 或经济配置构建。
310 个实例中，286 个具名干员形态生成实际属性、技能、天赋和默认模组加成；24 个 DIY 形态明确保留为空缺。
分别计算潜能 rank 0–5（玩家潜能 1–6），共 1,716 个干员战斗体，未隐式假定玩家满潜或全干员持有。
这仍不含补位、自选选人和召唤物运行时。

目标的 skillTriggerDataList 使用新的 skillTriggerTypes 数组；旧构建器读取的是单一 skillTriggerType，
还含维护者自定释放规则。所有旧 trigger 均从可交付战斗体中剔除，候选结果和原始来源行单独保存为诊断，
不会冒充已实现的 act3 自动释放机制。战斗分类及属性的原生一致性也尚未验证。

产物位于 .work/data/act3/runtime/<内容地址>/，每档潜能一个 chess-potN.json；
.work/reports/act3-roster.json 指向当前 manifest。输入、编译器及其上游导入依赖均有摘要，
与固定归档逐字节校验；内容相同的重复构建可复用，已有产物漂移会报错。

probe-act3-bodies 在合成地图上对全部 1,716 个战斗体各重复运行两次、每次 30 tick。
实测 3,432 次运行、102,960 tick，部署、基础属性核对、有限数值和同种子确定性检查均通过，错误为 0。
检查显式禁止读取旧版默认数据，并禁用技能、天赋、模组机制、羁绊、驻守等；
保留已合成的数值及上游职业 profile。24 个潜能/形态组合的有效属性受职业 profile 影响，差异单独记录。
没有敌人、真实关卡波次或完整对局，因此结果只证明战斗体可载入并步进。
入口索引为 .work/reports/act3-body-probe.json，targetEnvironmentReady、trainingAllowed、nativeParityVerified 均为 false。

## 新版技能触发的实验层

    python -B tools/stronghold-rl/local.py compile-act3-triggers
    python -B tools/stronghold-rl/local.py probe-act3-triggers --experimental
    python -B tools/stronghold-rl/test_act3_trigger_pipeline.py -v
    node --test tools/stronghold-rl/test_act3_trigger_plans.mjs tools/stronghold-rl/test_act3_skill_runtime.mjs tools/stronghold-rl/test_act3_trigger_probe.mjs

compile-act3-triggers 将 51 条源规则的数组、选择条件、源行序号和范围连接到 718 条技能记录。
其中 504 条是手动技能：308 条可以进入明确选择的实验控制器，196 条继续阻止执行
（186 条缺少客户端默认列表，6 条需要 MLYSS_S 特殊机制，4 条需要 COMBAT_OR_ATTACK 状态判定）。
214 条 AUTO/PASSIVE 技能不会被当成手动操作自动释放。

当前实验假定：角色规则优先于分支、分支优先于职业；INVALID_IN_SKILL 是限制条件，
其余正向条件按 OR 组合。这些选择并未由目标客户端方法正文或原生运行对照证实。
现有新客户端文本只有列表字段/方法签名，旧版反编译又缺少关键方法正文，不能据此宣布新语义已还原。
默认列表、特殊状态机和未知条件保留为 blocked，不套旧 DEFAULT；技能范围为 null 时该条件不成立，
不会用普通攻击范围补齐。13 个自定义范围覆盖均核对实际范围表。

实验运行时通过独立子类复用固定上游的 SP、充能、持续时间和操作冷却，禁止旧触发路径，
另行检查沉默、不可行动、技能进行中、待攻击和冷却，受击在已有引擎通知后立即检查而不跨冷却保存。
筛选条件、受击保留方式及判定时机也属于待核实的实验行为。
当前只接受 probeOnly 技能定义，未执行真实技能伤害/治疗/增益或开启战斗环境。

编译产物由 .work/reports/act3-triggers.json 索引；实验报告由
.work/reports/act3-trigger-probe.json 索引。未加 --experimental 时，探针在任何产物读写之前退出。
脚本化条件和无效果技能只验证控制器/充能/冷却接线，不证明原生 AI 释放时机。
所有训练、完整环境与原生一致性标志继续为 false。

本机全量实验已通过：308 条计划 × 六档潜能 = 1,848 个技能/潜能组合，分别独立重复两次，
共 3,696 次运行、29,568 项控制器检查、7,392 次无效果测试释放，错误为 0。
每次覆盖充能不足、沉默、首次释放、持续中禁止重放、持续结束后的冷却、冷却期间受击、
冷却结束且无新受击、随后出现新正向条件。408 个组合适用受击事件不跨冷却保留检查。
条件、时钟和补充 SP 均为测试脚本输入；真实战斗帧数是 0，不将状态机测试计为完整战斗。
重复编译和重复全量探针得到相同内容地址/证据摘要。
当前相关回归测试 97 项通过：Python 31 项、Node 66 项，无跳过。

## 接入运行中的原生客户端

    python -B tools/stronghold-rl/local.py native-status
    python -B tools/stronghold-rl/local.py native-capture
    python -B tools/stronghold-rl/local.py compile-act3-triggers --native-defaults

当前已实际连接本机正常运行的 Windows 官方客户端 2.7.91（Unity 2021.3.39f1）。
复用已有 il2cpp-bridge 与主线程 Lua 队列；不启动/重启/注入游戏、不增加 hook、不修改全局 MCP 配置、
不点击界面、不发游戏请求、不读取账号/玩家记录，也不开始或结算战斗。
必须已有加载桥的游戏进程；不能连接时明确报错，不用模拟器数据代替连接。

native-status 返回实际场景、战斗状态、桥与 Lua 健康状态；native-capture 读取九节原生快照，
包括实际加载的 51 条触发规则、13 个自定义范围映射、版本、默认列表、常量及相关热更槽位状态。
本机实测规则数组与范围映射逐项匹配固定活动表，客户端版本记录指向 act3autochess/V3_1。
原生私有静态字段实际返回：

- DEFAULT_TRIGGERS：COMBAT_OR_ATTACK（8）、SKILL_RANGE_ENEMY（3）。
- BLOCK_SKILL_TICK：10。
- AUTO_TRIGGER_INTERVAL：0.20000000298023，为读取的 Single 常量值，尚未验证实际轮询时序。

桥事件文本有 4000 字节限制，采集按不超过 3000 字节的小包传输，以唯一 requestId、节名、
行序号、总数和最终清单验收；排队确认不算完成，缺包、冲突、截断、超时或来源漂移均拒绝成功。
结果保存在 .work/native/capture-<时间>-<标识>/，包含 observation.json、原始事件、
实际执行的 probe.lua 和 manifest。manifest 记录安装文件、桥程序、适配器及输出摘要。
最近一次成功采集报告为 .work/reports/native-client.json，它是历史快照索引；
当前是否在线应以 native-status 为准。离线/连接失败返回结构化 disconnected、非零退出码，
不覆盖成功快照，不把旧结果当作当前连接。

--native-defaults 只读取已经封存并再次校验的最近快照，再次匹配固定数据后，
将观察到的默认列表及其来源摘要接入计划编译。因此 186 条手动技能不再缺默认列表；
这些列表含 COMBAT_OR_ATTACK，其实际行为未验证，仍被阻止执行。
目前可实验计划仍为 308，阻止执行仍为 196；原生数据读取不等于触发执行语义已还原。
不传此参数时保留原来的无原生证据构建路径。

本次客户端位于 home，没有活动战斗控制器。activeAutoChess 明确限定为 battle-only 探测，
不把无战斗上下文解释为不存在准备阶段或会话。战斗中的状态读取仍须单独验收。
当前只读连接已完成，reset/step、实际原生动作执行及原生训练未实现，训练入口继续关闭。
全量回归结束复核时客户端进程已退出；没有自动重启，后续连接要求重新打开已有带桥客户端。
加入原生连接后完整回归 132 项通过（Python 63、Node 69，无跳过）。

## 短程 GPU 训练验证

    tools/stronghold-rl/.work/venv/Scripts/python.exe -B tools/stronghold-rl/local.py train --activity act2autochess --max-steps 8192

这是随机初始化模型的训练管线验证，不是发布模型复现、行为克隆或强度评估。
配置为小 MLP、2 个 Node 进程各 8 局、solo:HARD、rollout 4096、minibatch 256、FP32、
每批一个 PPO epoch、GPU allocator 预算为总显存的 40%。默认训练上限 8192 步，
命令最多接受 10 万步，实际 trainer 另有 0.15 小时时间上限。
结束时执行两局独立评估，只验收评估链路，样本数不足以说明胜率。

训练通过要求存在 PPO 更新与正常结束事件、有限权重且策略权重确实改变、
环境错误/非法动作/违规为零、完整评估产物，以及自有训练环境正常退出。
进程失败或验收失败保留日志并返回非零，不写通过结果。

每次运行使用新目录，主要产物包括：

- manifest.json：源版本、实际环境 spec、参数量、运行时与代码/数据文件摘要。
- command.json：精确命令。
- trainer.log、upstream/train.jsonl、upstream/tb：过程日志和 TensorBoard 指标。
- random-init.pt、upstream/model-last.pt：训练前后权重。
- runtime.json：训练进程的 CUDA allocator 峰值、自有 Node 退出码。
- result.json：仅在完成真实训练和检查后写入。

CUDA allocator 峰值不包括显卡驱动、CUDA 上下文或其他进程占用，也不是系统内存峰值。
本工具不承诺固定吞吐或训练效果。

## Windows 兼容范围

windows_pool.py 每个环境只在 reset/step 已发出时读取一次回复，空闲时允许原协议的
set_configs、stats、describe 同步消息独占管道。错误由读线程传到调用方。
runtime_compat.py 通过 Windows API 读取真实进程 CPU affinity。
Windows 评估子进程不使用 POSIX preexec_fn；本机配置不设置 Linux CPU 绑核选项。
完成的评估环境经独立 unregister 接口退出读线程。
游戏机制、观测、动作与 PPO 算法未通过这些兼容改动改变。

## 《规程》后续工作

已完成版本化输入目录、具名干员战斗体、实验触发控制器和原生客户端只读连接。
后续需要验收原生《规程》战斗上下文，验证并补全技能触发语义、效果执行映射、
补位/自选/召唤物、目标敌人与波次，并核对新模式的轮次、经济、奖励和终局规则；
随后实现观测与动作映射，并用原生快照和相同语义操作逐项核对。
新增条目数和兼容性报告不能替代这些验证。详细路线见
../../docs/research/stronghold-rl-act3-training-2026-11-15.md。
