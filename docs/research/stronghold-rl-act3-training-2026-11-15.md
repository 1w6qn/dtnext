# 面向《卫戍协议：规程》的强化学习路线核验

日期：2026-11-15（Asia/Shanghai）。目标：用户希望训练适用于《卫戍协议：规程》的 AI，并提供 GitHub 的 stronghold rl 仓库搜索链接。

初次调研完成公开仓库文档、指定源码及活动数据的只读核对。用户随后选择本机训练并要求继续，现已完成本机环境准备和一次旧版短程 GPU 训练；实际执行证据见第 9 节。以下区分直接观察、上游自报和工程建议。首个目标按单人策略研究设计，多人协作为后续扩展；《规程》完整环境仍未实现。

## 1. 结论

- **目标版本已确认**：公开解包数据将 act3autochess 命名为卫戍协议:规程；autoChessData.versionInfoDict.V3_1 的 activityId 为 act3autochess、seasonName 为规程。[S1]
- **Stronghold-RL 可作为训练管线基线**：包含环境、行为克隆、PPO、评估、部署推理和公开模型。其发布模型要求 dataId 为 act2autochess-75d38e72a6cf，对应《盟约》，不能直接证明适用于《规程》。[S2][S3]
- **迁移前置工作是环境与数据契约**：需要核对规程的经营规则、角色技能、羁绊、敌人、关卡及终局规则。只扩展观测维度或替换 JSON 不构成机制支持。[S1][S3][S4]
- **建议分工**：快速环境用于大批量训练；原生执行用于抽样核对、差异定位和评估。当前原生 worker 仅有普通 1-7 回放的限定成功记录，尚不是 act3 整局训练环境。[L1]

## 2. 仓库选择与已核实边界

| 项目 | 已核实内容 | 与本目标的关系 |
| --- | --- | --- |
| Stardust-minus/Stronghold-RL | 完整训练管线；模型控制经济和选择，普通与 Boss 站位由独立 picker 完成，部分配队、装备和 Ready 仍由规则逻辑处理 | 优先用于复现训练和评估流程；需要 act3 环境适配 |
| ArkStrongholdRL/ArkGuardRL-Core | Gymnasium 接口；README 标注上游 0.3.3、盟约、单人绝境模式；Rust/PyO3 运行时 | 可参考动态候选动作、合法动作掩码及并行环境实现；尚无本次核实到的 act3 支持声明 |
| ArkStrongholdRL/ArkGuardRL-Viewer | 轨迹、站位、商店、盟约与战斗帧查看器 | 诊断工具；不是训练器或独立游戏环境 |

来源：[S2][S4][S5][S6]。本次读取的 Core README 指向 HarcoChen/ArkGuardRL 策略研究仓库，其 main/README.md 返回 404；这不证明整个仓库不存在，也不应据此假设其训练代码可获取。

Stronghold-RL 与 ArkGuardRL-Core 的观测和动作协议不同。前者的最终策略使用固定槽位动作，后者让策略选择当前候选行索引；不能把前者权重直接接到后者空间。复用训练代码时应明确重写的编码器、动作头和 checkpoint 迁移边界。[S4][S5][S7]

## 3. 已发现的版本差异证据

1. 最新已固定活动数据：act3autochess / V3_1 / 规程。[S1]
2. 发布模型明确检查 act2autochess 的 dataId，并要求匹配其固定游戏提交。[S3]
3. Stronghold-RL 的 rl/spec.mjs 声明 BANDS = 40；本次读取的 act3 数据快照中 bandDataDict 有 61 个条目、bondInfoDict 有 27 个条目。[S1][S7]
4. 这些是整个目录的条目数，**不等于当前模式全部可选内容数量**。需要进一步按版本、模式和解锁条件筛选。它们已经说明旧动作编码的容量和语义必须核对，不能悄悄截断。
5. 本机 DoctorateTs/data/excel/activity_table.json 的 basicInfo 本次仅检出 act1/act2autochess 和 act1vautochess，没有 act3。该本机文件不能作为本次规程训练的数据基线；这里没有覆盖检查其他数据目录。

尚未完成 act2 与 act3 的逐机制差异清单，也未核实两个开源模拟器在新版本角色、羁绊、驻守、关卡和结算上的完整覆盖率。

## 4. 建议的实现边界

训练工程保持独立，通过版本化环境适配器接入模拟器或原生执行器。建议接口包含：

- reset(seed, scenario)：初始化指定模式和内容版本，返回首个可决策观测。
- step(action)：执行一个语义动作，推进到下个决策点，返回 observation、reward、terminated、truncated、info。
- legal_actions / action_mask：只列当前可执行动作，非法动作应有明确失败信息。
- trajectory：记录版本、seed、观测、候选动作及其稳定语义、所选动作、回报、终止原因与原始战斗反馈。
- manifest：固定游戏数据、环境、规则、观测/动作 schema 和模型版本。

观测范围以客户端正常可见的信息为准。引擎状态可以用于调试、教师标注和奖励核对；应将未来商店结果、未公开抽样及实时随机流与部署策略输入隔离。这是本项目建议；Stronghold-RL 也专门记录了可见信息规则及检查工具。[S4]

首版策略拆成经济运营、选择奖励、站位三部分。先让明确的规则基线完成其他动作，再训练一个模块并做配对评估，逐步减少规则依赖。不要把旧版国家路线、固定回合数或层数奖励未经复核带入规程。

## 5. 可执行里程碑及验收

| 阶段 | 工作 | 通过条件 |
| --- | --- | --- |
| A：旧版基线 | 在新建的隔离目录复现 Stronghold-RL 固定提交；检查模型发布清单、dataId、编码和推理一致性 | 随机策略与发布模型均可完整结束旧版对局，保存 seed、动作、结果和异常；只作为管线验收 |
| B：规程契约 | 固定 act3 数据，建立内容映射、动作映射和规则覆盖表 | reset/step 可完整完成规程目标模式；预算耗尽与自然终局可区分；不存在静默丢字段或候选截断 |
| C：差异核对 | 以相同初始局面和语义操作核对经济变化、羁绊触发、战斗结果及终局 | 每项差异可定位到数据、机制、随机数或操作时序；不以内部自洽代替原生一致性 |
| D：小规模训练 | 规则或人工示范做行为克隆，再训练带合法动作掩码的 PPO 基线 | 在独立评估种子上优于规则基线，同时报告非法动作率、截断率和场景分布 |
| E：扩大与部署 | 评估站位模块，增加核心/地图覆盖，再扩展协作与客户端适配 | 冻结最终测试集；客户端动作和可见观测语义一致；性能和内存实测达标 |

评价以目标模式的真实终局结果为主，另记存活、漏怪、经济、输出及决策耗时。稠密奖励必须与终局指标一起检查，防止策略通过刷辅助分偏离目标。具体权重须依据 act3 机制重定，本文不提供未经验证的旧版照搬值。

## 6. 计算资源与成本边界

上游 README 自报：完整训练参考资源为单张 24 GB GPU、32 个 CPU 线程、约 40 GB RAM；其环境采样主要使用 CPU，学习器使用 GPU。作者给出的训练耗时与胜率属于固定旧版环境和硬件下的记录，不是本机实测，也不是规程迁移的预算或效果保证。[S2]

先完成 A/B 阶段的吞吐量量测，再按 CPU 环境速度、单决策候选数、GPU 显存与预算决定并行数。当前没有启动任何长时间训练或云资源。

### 6.1 用户选择本机训练后的硬件核对

用户已明确选择本机训练。2026-11-15 执行本机只读诊断，并以一个短生命周期 Python 进程验证 GPU 运算，结果如下。可用容量是检查时快照，后续会随其他程序变化。

| 项目 | 观测结果 |
| --- | --- |
| CPU | Intel Core i9-14900HX，32 个逻辑处理器；未在本次单独测物理核心数 |
| 内存 | 总计 31.6 GiB，检查时可用 11.5 GiB |
| GPU | NVIDIA GeForce RTX 5070 Laptop GPU |
| 显存 | 总计 8151 MiB，首次检查时空闲 5160 MiB |
| NVIDIA 驱动 | 617.42 |
| 存储空闲 | D 盘约 143.1 GiB；C 盘约 10.2 GiB |
| 默认 Python / Node | Python 3.14.7 / Node v24.21.0 |
| 已安装 PyTorch | 2.14.1+cu132，包内 CUDA runtime 为 13.2 |
| GPU 可用性 | torch.cuda.is_available() 为 true；compute capability 为 12.0，已编译架构含 sm_120 |
| 实际计算 | cuda:0 上 256×256 全 1 矩阵乘法完成，所有输出均为 256 |

本机 nvcc 另报 toolkit 13.4；该编译器版本与 PyTorch 自报的 CUDA runtime 分别记录，未将二者视为同一版本。上述 CUDA 小运算本身只证明 GPU 调用成功；后续依赖、训练器与模型验证见第 9 节。

### 6.2 本机首轮建议参数（待环境实测）

以下是资源试测的起点，不是已验证可运行的 act3 训练配置，也不是上游命令行参数清单：

- 模型先选约 1–2 M 参数的小 MLP；首轮用 FP32 跑通正确性。
- 采样从 2 个环境进程、每进程 8 局开始，共 16 局并发。量测后再试 4×16，共 64 局；根据峰值内存和吞吐决定是否增加。
- PPO 聚合 rollout 从 4096 个 transition、minibatch 256 起步；这两个数是全局批量，不是每环境批量。
- 初始资源预算：训练进程合计内存先控制在约 6 GiB 内，GPU 峰值占用争取控制在 2–3 GiB 内；超过预算就降低环境并发或批量。预算是否能实现须实际量测。
- 数据、虚拟环境、包缓存、轨迹和 checkpoint 优先放 D 盘项目目录内；不更改系统默认 Python，不依赖尚未确认可用的 WSL。
- 先完成环境完整对局、采样与一次参数更新，再试约 10 万步，检查学习曲线和独立种子评估；通过后扩展到百万步级基线。实际耗时须从本机环境吞吐推算。

本机适合开展小模型基线和环境开发，当前最明显的容量约束是剩余系统内存。开始大批量训练前仍须完成 act3 环境适配，旧版模型结果不能充当规程结果。

## 7. 原生 worker / AIRL 的位置

工作区 worker/README.md 当前已记录普通 1-7 的真实无渲染原生回放与新 BattleStats，限明确构建、关卡和输入范围。此前仅有 bootstrap 的旧结论已不能代表当前普通战斗进展。[L1]

这条能力可以作为原生验证的技术基础；仍需独立证明 act3 的 AutoChess 初始化、经营阶段推进、站位快照、资源加载、战斗接续和反复 reset。AIRL 名称、ManualFrameTick 的存在以及普通关卡回放成功，都没有完成这些验证。[L1][L2]

## 8. 来源与固定版本

- [S1] Kengxxiao/ArknightsGameData，活动数据提交 6f63c14e27b847ef74b53b00fe51fc322b3cd7ff：[activity_table.json](https://github.com/Kengxxiao/ArknightsGameData/blob/6f63c14e27b847ef74b53b00fe51fc322b3cd7ff/zh_CN/gamedata/excel/activity_table.json)。核对 basicInfo.act3autochess、autoChessData.versionInfoDict.V3_1 及目录条目数。该来源是公开解包数据仓库，不是游戏厂商公开的接口支持承诺。
- [S2] Stronghold-RL，提交 340c047647d612a45a7f520f87f6c9ed085b7de1：[README](https://github.com/Stardust-minus/Stronghold-RL/blob/340c047647d612a45a7f520f87f6c9ed085b7de1/README.md)。
- [S3] 同提交：[RELEASE.md](https://github.com/Stardust-minus/Stronghold-RL/blob/340c047647d612a45a7f520f87f6c9ed085b7de1/RELEASE.md)。另以 GitHub releases API 核对 v1.0.0 的模型包及 manifest 资产确实发布，未下载模型。
- [S4] 同提交：[DESIGN.md](https://github.com/Stardust-minus/Stronghold-RL/blob/340c047647d612a45a7f520f87f6c9ed085b7de1/docs/DESIGN.md)、[env.mjs](https://github.com/Stardust-minus/Stronghold-RL/blob/340c047647d612a45a7f520f87f6c9ed085b7de1/rl/env.mjs)。源码核对 SPEnv、VirtualScheduler、reset 和 step；算法和部署分工来自设计文档。
- [S5] ArkGuardRL-Core，提交 6746e7c28a38e955e9a27b300818e4697e6fd060：[README](https://github.com/ArkStrongholdRL/ArkGuardRL-Core/blob/6746e7c28a38e955e9a27b300818e4697e6fd060/README.md)、[gym_env.py](https://github.com/ArkStrongholdRL/ArkGuardRL-Core/blob/6746e7c28a38e955e9a27b300818e4697e6fd060/src/arkguardrl_core/gym_env.py)。源码核对候选空间、action_mask、reset/step 与终止字段。
- [S6] ArkGuardRL-Viewer，提交 120c09ec35be0357efe3846fa80a07d188576264：[README](https://github.com/ArkStrongholdRL/ArkGuardRL-Viewer/blob/120c09ec35be0357efe3846fa80a07d188576264/README.md)。
- [S7] Stronghold-RL 同 S2 提交：[spec.mjs](https://github.com/Stardust-minus/Stronghold-RL/blob/340c047647d612a45a7f520f87f6c9ed085b7de1/rl/spec.mjs)，特别是槽位常量、BANDS、动作编号及数据摘要生成。
- [L1] 本文的离线 Worker 结果是历史证据；现役通用战斗入口为[原生客户端 Lua](../../tools/il2cpp-bridge/docs/client-solver.md)。
- [L2] 本地输入边界：[AIRL 输入契约](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/tools/il2cpp-bridge/docs/worker-advanced-squad-contract.md)。

## 9. 本机实际执行记录

已新增 [本机运行工具](../../tools/stronghold-rl/README.md)，所有下载输入、准备后的独立游戏副本、venv、日志与模型保存在持久工作目录 tools/stronghold-rl/.work，由工具内独立 .gitignore 排除。未改动 DoctorateNext 的服务端规则或原游戏安装。

### 9.1 源码与环境准备

- 实际下载 S2 的训练仓库、其要求的游戏提交 9d6a1b4e75daf3f77fd00336a5d305d015efec12，以及 S1 的活动表。URL、大小和 SHA-256 写入 inputs.json。
- 原始源码保留在 sources；在独立 game 副本应用上游四个补丁。没有执行上游 setup.sh。
- 实现 Windows 管道异步读取、真实 CPU affinity 读取、评估子进程启动及结束环境注销的兼容处理。prepared.json 记录补丁和修改文件摘要，runtimePatchVersion 为 2。
- 项目内 venv 只读复用现有 Torch 2.14.1+cu132 / NumPy 2.5.3；TensorBoard 2.21.0 及新增依赖安装在 venv。因官方文件 CDN 下载停滞，wheel 改经清华镜像下载，并与官方 PyPI 元数据中的 SHA-256 和大小逐个核对，再由 pip 离线安装。实际来源记录在 wheelhouse/provenance.json。

### 9.2 真实检查结果

| 检查 | 结果与范围 |
| --- | --- |
| 上游观测规格 | act2autochess-75d38e72a6cf，2358 维观测、100 个动作 |
| 完整对局 | 随机、legacy、teacher 各 2 局；环境错误、拒绝和违规均为 0 |
| 同种子对照 | teacher 与 legacy 的存活轮次、LP、胜负在 2/2 局一致 |
| Windows 管道 | 恢复后检查收到 18 批回复，覆盖两进程、同步控制消息穿插和正常退出 |
| 本机工具测试 | 14 项通过，含读线程异常、注销、重复发送、归档路径、源版本拒绝、act3 误启动拒绝、源码重建摘要一致性，以及 act3 确定性目录编译与无损字段保留 |

环境检查结果：[result.json](../../tools/stronghold-rl/.work/runs/act2-environment-smoke-20261115T134448Z/result.json)。

### 9.3 GPU 训练与末尾评估

实际运行随机初始化的 1,507,627 参数 MLP，配置为 2 个 Node 进程各 8 局、solo:HARD、FP32、rollout 4096、minibatch 256、每批 1 个 PPO epoch。

| 项目 | 实测值 |
| --- | --- |
| 采集步数 | 8192 |
| 完成的 PPO 更新 | 1 次，使用 4096 条样本 |
| 策略权重最大绝对变化 | 0.0015482939779758453 |
| 训练更新的环境错误 / 拒绝 / 违规 | 0 / 0 / 0 |
| 子进程用时 | 恢复后重跑 83.74 秒，含训练器初始化与末尾评估，不含下载、安装和父进程准备 |
| CUDA allocator 峰值 allocated / reserved | 585.4 / 822.0 MiB |
| 自有训练 Node 退出码 | 0、0 |
| 末尾独立评估 | solo:HARD 两局完整结束，错误 / 拒绝为 0；两局胜率为 0 |

CUDA allocator 指标不含驱动、上下文及其他进程占用。本次没有量测完整系统内存峰值，也不将短程吞吐外推为长期训练耗时。随机初始化短程检查仅证明训练管线可运行，不证明策略强度。

实际产物：[训练验收结果](../../tools/stronghold-rl/.work/runs/act2-ppo-20261115T134109Z/result.json)、[运行 manifest](../../tools/stronghold-rl/.work/runs/act2-ppo-20261115T134109Z/manifest.json)、同目录的训练日志、TensorBoard 记录和训练前后 checkpoint。初次 Windows 评估注销问题已修复。此前 tmp/stronghold-rl-local 在后续工作中被移除，原因未确认；已迁至上述持久目录，重新获取固定输入并完成整条训练链验证。旧临时目录产物不再作为可跳转证据。

### 9.4 act3 实际差异与剩余门槛

[兼容性报告](../../tools/stronghold-rl/.work/reports/act3-compatibility.json) 对比固定官方解包表与实际准备的引擎：

- 策略目录：旧版 40、目标 61；按 ID 比较为新增 44、旧版 23 个 ID 不再出现在目标目录。目录计数不能替代可选性与机制分析。
- 羁绊目录：旧版 23、目标 27；新增 docShip、iberiaShip、lethaniaShip、ursusShip。旧 ID 的同名机制是否改变尚未核实。
- 引擎版本注册表没有 act3autochess。完整的 act3 经济、效果、关卡、观测/动作和原生对照尚未实现。
- train --activity act3autochess 会在创建运行目录或 checkpoint 之前明确失败；相应负向检查已通过。

### 9.5 act3 版本化输入目录编译

已实现 compile-act3 命令，从真实的新布局 activity.AUTOCHESS.act3autochess.V3_1 提取赛季数据，
保存共享元数据及策略、羁绊、效果的连接结果，并产生固定排序的模型词表候选。
词表只是目录索引，尚不是已实现的训练观测/动作编码。

- 固定输入来源和 SHA-256 通过检查，已验证 2090 项明确的源数据引用。
- 目录有 61 个策略、26 个赛季羁绊、310 个角色实例配置（155 个商店干员）、116 个道具实例、
  335 个驻守、465 个效果、26 个模式和 10 张场地定义。
- 共享羁绊元数据有 27 项；lateranoShip 在共享元数据中，但不在本次读取的常规赛季羁绊定义中。
  训练模式覆盖表和具体模式可选性仍须单独核实，不能由全局元数据直接推断。
- 保留完整赛季源对象、重复黑板项、数值/字符串双通道和 null，不使用旧版缺省值补齐未知语义。
- 产物由内容与来源共同寻址，重复构建字节一致；悬空效果引用和旧版布局被负向测试拒绝。
- manifest 明确区分 inputCatalogueReady=true、targetEnvironmentReady=false、trainingAllowed=false。

当前编译结果：[目录索引](../../tools/stronghold-rl/.work/reports/act3-catalogue.json)、
[manifest](../../tools/stronghold-rl/.work/data/act3/compiled/act3autochess@V3_1-91b02dbfeb9bb6d0/manifest.json)。
该阶段完成了可复用的 Windows 本机训练基础链、目标版本差异定位及输入目录编译。
后续战斗体属性编译与载入结果见下节；目前没有可交付的《规程》AI 模型。

### 9.6 act3 实际干员战斗体编译

新增 fetch-act3-runtime、compile-act3-roster 命令。获取与 S1 相同固定提交的六张表：
character_table、skill_table、range_table、uniequip_table、battle_equip_table、char_patch_table。
额外输入共 36,836,397 字节，保存每文件 URL、大小、SHA-256 及独立收据，离线编译前再次交叉检查。

编译器只复用固定 game 原始源码的 officialUnitBuilder 与 composeUnitRecord，
未注册可玩 act3 版本、未构造 GameData、未调用含旧版假定经济/库存表的 buildConfig。
所有导入依赖与固定来源归档逐字节验证，派生 JSON、输入和编译器摘要共同决定内容地址。

| 实际派生结果 | 数量或范围 |
| --- | --- |
| 赛季棋子实例 | 310 |
| 具名干员形态 | 286，143 个有效角色身份 |
| DIY 形态 | 24，保留 stats=null，不编造角色 |
| 显式潜能 | rank 0–5，即潜能 1–6 |
| 干员战斗体 | 1,716 |
| 技能记录 | 4,308，含各档潜能和解锁的技能 |
| 已应用默认模组 | 828 个潜能/形态组合 |
| 编译警告 | 0 |

逐项验证精英阶段、等级、技能等级、模组等级与引用，先检查范围再交给旧 helper，
避免其静默夹取到可用等级。当前全部实例的 favorPoint=0；非零或缺失信赖值会被拒绝。
补位、自选选人、账号持有、召唤物战斗体及完整规则仍未实现。

实际发现并处理两个结构差异：

- 医疗阿米娅的商店字段是 charId=char_002_amiya、tmplId=char_1037_amiya3。
  通过 char_patch.infos 验证归属、patchChars 选择医疗体，并按模板查询技能和模组。
  两个形态均已生成，输出保留 sourceCharId、templateId；有效 charId 是医疗模板。
- 新共享表的 skillTriggerDataList 使用 skillTriggerTypes 数组；旧 helper 读取 skillTriggerType。
  4,308 个旧候选中，1,908 个缺少旧单值规则，360 个派生 rule 与 rawRule 不同。
  后一数量包含旧引擎的映射/重写，不能等同于 360 个已确认 bug。
  所有自动释放 trigger 从派生技能中移除，原始匹配行及旧候选仅保存为诊断证据；
  不将单条件旧接口套在新数组上。

产物：[当前名册索引](../../tools/stronghold-rl/.work/reports/act3-roster.json)、
[内容与来源 manifest](../../tools/stronghold-rl/.work/data/act3/runtime/act3autochess@V3_1-fbe6ffd135e64c6a/manifest.json)。
derivedRosterReady=true，triggerReadiness/tokenRuntimeReady/targetEnvironmentReady/trainingAllowed=false。

### 9.7 全量战斗体的隔离引擎执行检查

probe-act3-bodies 使用固定上游 Battle，在显式合成的 19×21 地图上，
对全部 1,716 个干员战斗体各运行两次、每次 30 tick，合计 3,432 次运行、102,960 tick。

- 实际部署、基础属性精确核对、当前属性有限数值、零技能激活、零引擎错误均通过。
- 同种子两次完整证据摘要一致，输入名册未被改写。
- 显式 DataSource(null fallback)，覆盖 rawEffect 的全局缓存后备路径；
  全局默认数据源读取直接报错，防止悄悄使用旧版相同棋子 ID。
- 通过投影副本禁用技能/天赋/特性文本/模组机制/召唤物/羁绊/驻守/策略/道具；
  保留已合成模组数值及上游职业 profile。24 个潜能/形态组合的有效属性受职业 profile 影响，
  基础属性仍精确对应名册，差异单独报告。
- 执行前核对固定归档中 2,530 个 JS/MJS/package 源文件，报告保存源文件摘要及名册 manifest 摘要。

完整证据摘要 e34bd51bb359e74ee0da2c666d14c3b2b0dd3ef7e35b2601d6e510a34269dc89。
报告：[索引](../../tools/stronghold-rl/.work/reports/act3-body-probe.json)、
[完整内容寻址报告](../../tools/stronghold-rl/.work/reports/act3-body-probe-272a571cafc36390.json)。

本测试没有敌人、真实场地波次、技能效果或经营阶段，只证明目标来源的战斗体可以载入并步进。
它不是《规程》完整战斗，也没有完成原生一致性对照。报告始终保持 nativeParityVerified=false、
targetEnvironmentReady=false、trainingAllowed=false，act3 训练入口继续拒绝。

本阶段检查结果：原有 Python 14 项、新增输入/来源/不可变产物 Python 9 项、
名册与引擎隔离 Node 23 项，共 46 项通过。测试包含职业模板归属错误、越界练度、缺表/技能/模组、
错误来源、改写传递依赖、全局旧数据后备读取、伪造 DIY 战斗体和 NaN 属性等负向样本。

下一阶段应实现并核对新版多条件技能触发，再逐项增加效果、补位/自选/召唤物、
目标敌人与波次、经济/轮次和原生对照。具名干员属性产物不能单独构成可训练的 act3 环境。

### 9.8 新触发数组的证据边界与实验实现

新增 compile-act3-triggers，从真实共享表的 51 行规则为 718 条技能生成来源可追溯的计划。
每项保留原始 skillTriggerTypes 顺序、源行索引、全部候选来源、最终选用来源、技能/自定义范围、
尚缺范围的条件以及阻止执行的原因。没有向原有名册添加可自动执行的 trigger。

| 单档潜能下的计划 | 数量 |
| --- | --- |
| 全部技能 | 718 |
| MANUAL 手动技能 | 504 |
| 可进入实验的通用条件计划 | 308 |
| 阻止执行的手动计划 | 196 |
| 其中：客户端默认列表未恢复 | 186 |
| 其中：MLYSS_S / COMBAT_OR_ATTACK 未实现 | 6 / 4 |
| AUTO / PASSIVE，不由该控制器手动释放 | 214 |
| 有自定义范围的计划 | 20 |
| 含不可用 null 技能范围条件的计划 | 252 |

12 种源条件名全部保留。MARCIL_S2、其他特殊条件和未来未知值亦不会退回旧 DEFAULT。
缺少自定义范围覆盖或范围条目直接失败；null 技能范围对应条件保持 false，没有替换成攻击范围。
多个候选来源、同层重叠规则和所有不可执行原因均可检查，不能把覆盖率计数理解成原生语义完成度。

实际能够证明的客户端结构，与不能证明的执行语义分别记录如下：

- 本机既有新客户端文本 D:/develop/DoctorateTs/reference/com.hypergryph.arknights_2.7.91.cs
  第 48,860 行给出枚举，第 50,037 行给出 List<AutoChessSkillTriggerType> 字段，
  第 175,639 行附近给出 AutoChessBattleTrigger 的 DEFAULT_TRIGGERS 列表、逐单位缓存、特殊处理字典及方法签名。
  这些是类型/字段证据，没有目标方法正文；不能证明 AND/OR、先后顺序、默认内容或事件保持方式。
  文本 SHA-256：b9a5d1255ea96581d6376742aa3616b14a3facabf3a87a5cfc3ce3c01aee6b04。
- 既有旧反编译文件 D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp/Torappu.Battle.AutoChess/AutoChessBattleTrigger.cs
  第 621 行附近只清楚还原了旧全局敌人计数叶子；第 390/461/490 行附近选择/门禁/分派代码不完整，
  第 614–652 行多处为 AnalysisFailedException。旧 0.2 秒轮询与 10 tick 屏蔽常量不能当作目标时序。
  文本 SHA-256：8778d87df302557a5f8e728f2a82a3e3584f61b826ca965114f56b14d739c101。
- 已检查当前仓库、相邻既有客户端解包文本、热更 Lua、缓存说明和活动表；
  在此搜索范围内未找到足以证明新组合逻辑的正文或帮助文案。没有将静态字段查询写成原生执行证据。

因此当前只实现显式 experimental-guarded-any 策略：

- [ASSUMED] 角色 > 分支 > 职业；职业/分支的 skillIndex=0 表示该类技能，而不是只取一技能。
- [ASSUMED] INVALID_IN_SKILL 为限制项，与正向候选项 OR 的结果相与。
- [ASSUMED] 范围筛选使用固定上游查询，友方条件要求可治疗的受伤友军；全局条件使用可选敌人。
- [ASSUMED] 受击只在已有引擎 onDamaged 通知后检查一次，不跨操作冷却保存；
  上游 SP、自动操作冷却与逐 tick 判定属于接线模型，没有完成目标时序对照。

运行时为独立子类，未改写固定上游源文件；旧自动释放路径为 NEVER。
控制器显式检查充能、行动、沉默、持续技能、待攻击与冷却，避免直接调用 activate 时漏过门禁。
它目前只接受 probeOnly 的无真实效果技能定义，未把实验计划写进完整对局或训练。
probe-act3-triggers 命令必须带 --experimental；无标记时在任何产物读写之前退出。

当前计划索引：[act3-triggers.json](../../tools/stronghold-rl/.work/reports/act3-triggers.json)。
executionEnabled/nativeParityVerified/targetEnvironmentReady/trainingAllowed 均为 false。

### 9.9 全量实验技能状态机检查

实际执行 probe-act3-triggers --experimental，使用固定上游 Battle/SkillRuntime 实例及已封存的真实名册，
将选中的源技能接到无伤害/治疗/增益的持续技能测试定义。
条件布尔值、时钟推进和补充 SP/充能由脚本显式提供，没有敌人、真实技能效果或真实战斗帧。

| 检查结果 | 实测值 |
| --- | --- |
| 可实验手动计划 | 308 |
| 潜能档位 | 6 |
| 技能/潜能组合 | 1,848 |
| 每组合独立重复次数 | 2 |
| 完成的独立运行 | 3,696 |
| 控制器状态检查 | 29,568，每次运行 8 项 |
| 无效果测试释放 | 7,392，每次运行 2 次 |
| 适用受击不跨冷却保留检查的组合 | 408 |
| 引擎错误 | 0 |
| 真实战斗帧 | 0 |

每次的八项检查依次为：SP 不足拒绝、沉默拒绝、正向条件首次释放、持续中不重复释放、
持续结束仍受操作冷却限制、冷却期间受击不释放、冷却结束没有新受击时不保存旧事件
（ALWAYS 计划仍按自身条件释放）、新正向条件在冷却后成功释放。
所有场景验证旧自动路径为 NEVER、输入未修改、同输入重复证据一致。

编译计划：[manifest](../../tools/stronghold-rl/.work/data/act3/triggers/act3autochess@V3_1-f67d7db4888b9180/manifest.json)。
实验输出：[报告索引](../../tools/stronghold-rl/.work/reports/act3-trigger-probe.json)、
[完整报告](../../tools/stronghold-rl/.work/reports/act3-trigger-probe-1e653ecf92f7ef66.json)。
证据摘要：aef185f5951d7cc5421637ff5b7423e1d2eae2bb8b6abfde34395d89a6e276de。
再次执行编译和全量探针，内容地址及证据摘要不变。

报告明确保留 scope=scripted-controller-state-fixture、syntheticFacts=true、
actualSkillEffectsExecuted=false、nativeParityVerified=false、trainingAllowed=false、targetEnvironmentReady=false。
这些计数证明实验控制器能够接到真实数据派生的技能状态机，不能证明客户端数组组合、
目标过滤、时序、真实技能效果或完整《规程》对局已经一致。

本阶段新增 51 项检查，连同原有 46 项，合计 97 项通过（Python 31、Node 66，无跳过）。
新增检查覆盖源选择歧义、全部 13 个自定义范围覆盖、null 范围、未知条件、显式实验开关、
SP/沉默/冷却/事件保留、非法时钟、禁止测试规格携带战斗效果、跨版本身份和旧数据隐式读取。
仍未解除 act3 训练阻止；后续需要原生语义证据、默认与特殊规则，以及真实技能效果/敌人/轮次/经营流程。

### 9.10 真实原生客户端接入

用户要求接入原生客户端后，已实际连接当前运行的官方 Windows 客户端进程。
先读取桥 ping、info、Lua 健康及主线程 game_state/battle_state，再执行固定只读 Lua 探针。
实际客户端为 2.7.91，Unity 2021.3.39f1，产品 Arknights，isBatchMode=false，进程 51576；
采集前后均为 home，没有活动 BattleController。不是独立 worker 或 JS 模拟器冒充原生连接。

新增 native_transport.py/native_client.py/native_snapshot.lua 及 native-status/native-capture 命令。
传输使用现有本地 stdio MCP，完整执行 initialize、notifications/initialized、tools/list；
工具目录以运行中 CLI 返回为准。调用有截止时间、取消、UTF-8/行长/队列/stderr 预算，
关闭时只回收自有 MCP 辅助进程。没有启动、注入、重启或终止游戏，也未修改全局客户端配置。

探针只走已存在的游戏主线程 Lua 队列，不使用跨线程 --now，不增加 hook，不调用战斗、
UI 操作、网络请求或账号/玩家数据接口。分包结果按唯一 requestId 和最终九节清单完整重组，
单包不超过 3000 UTF-8 字节；不会把 queued=true、事件流全局 lastSeq 或不完整分包当作完成。

| 原生实测项 | 结果 |
| --- | --- |
| 实际加载的 skillTriggerDataList | 51 行，与固定源数组及顺序逐项一致 |
| 实际加载的 skillRangeDict | 13 项，与固定源逐项一致 |
| 客户端版本记录 | act3autochess / V3_1 |
| DEFAULT_TRIGGERS 私有静态列表 | COMBAT_OR_ATTACK（8）、SKILL_RANGE_ENEMY（3） |
| BLOCK_SKILL_TICK 原生常量 | 10 |
| AUTO_TRIGGER_INTERVAL 原生 Single 常量 | 0.20000000298023 |
| 相关热更槽位 | 读取的 11 个字段均存在且为空；不据此推断全部原生代码未改动 |
| 主线程完成快照 | 九节完整，失败节为 0 |
| 活动《规程》战斗上下文 | 未验证；当前无战斗控制器，探测范围明确为 battle-only |

读取常量不等于已经验证实际轮询间隔、门禁或数组组合。主页缺少战斗上下文也不代表不存在
准备阶段或进行中的会话。最初尝试主页 instanceOrNull getter 得到受控异常后，
探针已改为先检查现有战斗控制器；无上下文时不调用单例 getter、不创建管理器，正常返回明确原因。

正式快照：[报告索引](../../tools/stronghold-rl/.work/reports/native-client.json)、
[原生观察](../../tools/stronghold-rl/.work/native/capture-20261115T152603Z-7fe3ba44/observation.json)、
[来源 manifest](../../tools/stronghold-rl/.work/native/capture-20261115T152603Z-7fe3ba44/manifest.json)。
同时保存实际执行的 Lua、原始分包，以及安装目录的 GameAssembly.dll、元数据和 EXE 文件摘要；
这些是文件来源记录，没有声称完整运行内存的字节与安装文件相等。

新增 compile-act3-triggers --native-defaults，将封存快照再次验哈希、核对原生规则与固定源之后，
把真实默认列表接入计划编译。186 条手动计划现在具备原生默认列表来源，缺默认列表数量降为 0；
由于 COMBAT_OR_ATTACK 的执行语义仍未实现/对照，190 条相关计划与 6 条 MLYSS_S 计划继续阻止执行，
可实验计划仍为 308。未把 nativeDefaultObserved 误当作 nativeTriggerSemanticsVerified。

原生来源计划：[manifest](../../tools/stronghold-rl/.work/data/act3/triggers/act3autochess@V3_1-419b406740003fb3/manifest.json)。
该计划下重新完成 1,848 个组合、3,696 次无效果控制器运行、29,568 项检查，错误为 0；
[结果](../../tools/stronghold-rl/.work/reports/act3-trigger-probe-2fac89ca5ac12ccb.json)。
该项仍是上游 SkillRuntime 实验，不是原生客户端战斗执行；证据摘要与先前状态机检查一致。

本阶段完整回归共 132 项通过：Python 63、Node 69，无跳过。新增测试覆盖 MCP 握手/取消/EOF/容量、
原生分包重组/截断/跨请求/完整性、全局事件序号不能代替分页游标、安装文件与 worker 身份区分、
原生来源不匹配、已封存快照改写、以及默认列表不能解除未知条件的执行阻止。
成功采集时 nativeClientConnected=true；nativeActionExecutionImplemented/nativeTrainingReady/
nativeTriggerSemanticsVerified/trainingAllowed=false。下一步为实际《规程》战斗中的只读上下文验收与动作接口。

上述 nativeClientConnected=true 是成功快照时的实测状态。全量回归结束复核时，
进程 51576 已不存在，新的实时连接返回管道连接错误；未将原因归咎于探针或手动退出，
也未自动重启客户端。native-status/native-capture 的连接失败现返回 structured disconnected、
nativeClientConnected=false 与退出码 2，不覆盖上一次成功快照。报告索引是历史观察，不能当作实时在线信号。

完整回归发现过一次超大响应错误：无缓冲 stdout.readline 在并发时先耗尽截止时间。
已保留有截止时间的无缓冲 stdin，并为 stdout 单独增加 64 KiB 读取缓冲；
4 MiB 超限负向样本及完整 Python 63 项随后通过。没有降低响应上限或放宽超时断言来掩盖问题。
