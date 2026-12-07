# 原生离线回放：服务器部署、裁剪与表现配置

2026-11-15 在 checkin 现有服务器的独立目录完成真实回放部署。
生产应用保持 0.26.50，未更改在线账户任务或结算流程。
服务器为 Ubuntu 26.04 x86_64、2 vCPU、1735 MiB 可见 RAM、4 GiB swap。

## 固定支持范围

沿用 global Unity 2021.3.39f1、固定 GameAssembly、V079 index、普通 1-7 和原 fixture 阵容。
实际战斗结果为 4403 ticks、146.7665252685547 秒、41 击杀、HP10、WIN、completeState3、percent100。
每次自然结束，pending/retry 均为 0；未读取账号配置、连接网络或提交结算。
所有下面的接受结果均与 Windows 基线逐项比较战斗统计、分类计数、成员和两条有效 Legacy RNG。
仅排除已有说明的时钟/SDK扩展字段、idList 顺序和未消费的随机数基类状态。

## 实测结果

每行是一轮独立进程及其清理的服务总耗时，不是多轮中位数。cgroup 覆盖整套 Wine/Node/Python/Xvfb，
按 0.5 秒采样并读取内核 peak；RAM 和 swap 的各自峰值不保证同时发生。
MemoryHigh=900M 会主动回收/换出，因此以下数字不能解读为引擎只需要 900 MiB。

| 配置 | 总耗时 | cgroup RAM 峰值 | swap 峰值 | 接受结果 |
| --- | ---: | ---: | ---: | --- |
| 原始完整 DB，裁剪 Wine 前 | 107.768 s | 约 920.7 MiB | 512 MiB | 通过 |
| Wine 裁剪后、完整 DB | 139.780 s | 约 952.7 MiB | 512 MiB | 原生超时，拒绝 |
| battle-lean，跳过16表 | 40.072 s | 901.8 MiB | 493.7 MiB | 通过 |
| battle-lean，最终跳过28表 | 38.572 s | 901.4 MiB | 493.1 MiB | 通过 |
| 上述配置 + ScriptOnly 日志栈 | 37.624 s | 900.5 MiB | 463.2 MiB | 通过 |
| Linux checkin 完整 CLI | 39.073 s | 900.9 MiB | 497.7 MiB | 通过 |
| checkin + minimal 表现配置 | 39.569 s | 900.6 MiB | 511.8 MiB | 通过 |

DB 裁剪对这个 fixture 有明显耗时收益；本轮未证明 minimal 配置进一步降低整体峰值内存。
主动 GC 实验也未显著改善 cgroup 峰值，没有合入默认执行路径。
这些结果不能与 i9 Windows 本机约 12 秒的 benchmark 混为同一环境。

### 当前 minimal 配置的主要开销

在关闭音频、原生预加载关闭、动画延迟读取和不更新网格的实际回放中，再做了一次分段实测。
任务仍通过完整战斗统计与 RNG 基线比较。Stopwatch.Frequency 实际为10000000，
总服务耗时38.067662秒；这是一轮带7个只读打点的样本，不是中位数或纯内核CPU benchmark。

| 阶段 | 秒 | 总服务占比 |
| --- | ---: | ---: |
| Lua开始后的资源管理器、配置与DB初始化 | 15.945 | 41.9% |
| Lua正文以外的完整进程生命周期 | 9.854 | 25.9% |
| StartGame与4403个回放tick | 7.394 | 19.4% |
| 队伍/输入准备 | 0.502 | 1.3% |
| 原始场景加载与等待 | 1.739 | 4.6% |
| 场景对象/回放初始化 | 2.352 | 6.2% |
| RNG、统计、结果校验与序列化 | 0.281 | 0.7% |

生命周期项由总时长减Lua任务区间得到，包括Wine/Python/worker启动、校验、Unity初始化、
退出/清理与监控边界，不应全部称为Unity启动或全部称为I/O。资源/DB项也尚未拆成逐表解析。
tick项包含Lua断言、yield、骨骼事件/变换、表现模式巡检与Unity帧调度，并非纯战斗算法CPU时间。
整组采样CPU约30.648秒；不能把其余墙钟时间全部归因于swap。

托管内存实测：任务开始约1.24 MiB，DB就绪约308.99 MiB，StartGame前约364.05 MiB。
同一采样时刻的cgroup RAM+swap最大为1404.39 MiB，其中匿名驻留约805.03 MiB、
文件页约65.77 MiB、swap约504.75 MiB，另有内核记账。由此可见总内存远不止活跃托管对象；
剩余包括原生分配、GC保留空间、运行时/metadata映射及Wine等，尚未完成原生堆逐类归因。
不能将整个剩余部分算作“动画资源”或“Wine开销”。

单独限制glibc MALLOC_ARENA_MAX=2的对照仍到达900 MiB附近并用满512 MiB swap，
未证明内存改善，已恢复原私有launcher。后续优先定位必要DB的解析/分配与初始化复用边界；
目前数据不支持继续删除语音/网格就能解决主要内存瓶颈。

原始分段数据：tmp/native-worker-deploy-20261115/minimal-profile-breakdown.json；
同目录保留TSV、cgroup完整采样、结果和比较证据。

## DB 的真实依赖

full 默认保留原始61表；battle-lite 跳过10表；battle-lean 当前跳过28表、保留33表。
每个名字都来自真实 tableAssets 的 Type.Name。使用原元素类型构建新数组、复制原表对象，
仍调用官方 DBLoader.LoadTablesSync，检查 inited 与显式 bypass。
输出记录实际 retained/omitted 类型和全部数量，Python 校验精确集合，不接受静默缺表。

早期18表候选错误地省略 EnemyHandBookDB，实际在 Scheduler._CreateEnemyItem 失败。
补回后又在干员出生语音路径发现 CharWordDB 依赖。这两张表均已保留并增加回归；
它们的名字不能作为“只服务菜单”的证据。失败实验没有当作战斗结果接受。

## 语音、动画和网格

stager 新增显式 --disable-audio，要求 --stock-player-settings。只对独立 worker 的
AudioManager.m_DisableAudio 做 false→true 的1字节变换，检查固定 typed schema、
完整往返、其他对象/offset/metadata 和所有无关字节保持不变；重复应用幂等。
原始安装文件和原有本机已验证 stage 不做原位改写。

simulate-replay.py 新增 --presentation-profile minimal；默认 full。
minimal 要求 manifest 中有真实音频禁用证据，并再次读取该字段值；不满足则在启动前拒绝。
它使用原生配置，而不以空实现替换 BattleController 或动画器：

1. 关闭 buff/effect/environment 与 Spine 事件的音频预加载。
2. 启用原生 Spine.SkeletonBinary.useLazyLoad；已使用动画仍会按需解码。
3. 使用原生 EverythingExceptMesh，保留骨骼、时序和事件回调。
4. 对后续产生的骨骼对象补用同一模式，结束时再次校验和报告。

真实 checkin minimal 结果：54 个骨骼对象，54 个均关闭网格更新；10 个 AudioClip
资源对象仍存在，但 Loaded 数量为0，采样示例全部 Unloaded。这表示音频数据未加载，
不表示连资源描述对象也不存在。动画数据也不是全部删除：原生 ON_ATTACK_EVENT /
ON_ATTACK_FINISHED_EVENT 以及部分挂点仍可能参与战斗；不能安全替换成时长0的空动画器。

直接对 PlayAudioAtPos / InitSkeletonAnimation 做 hotfix 的实验在初始化失败，
没有合入；生产模板没有这些空回调。源文件为 lua/worker/presentation.lua。
checkin API 的 presentationProfile 与 CLI 的 --presentation-profile 均显式透传和核对。

## 磁盘与运行时

release 引导器752640 bytes，原 debug 为2422784 bytes。
私有 Wine 的调试段裁剪逐段验证非调试数据、异常展开、重定位、导入导出等，实际1411文件
节省707030682 bytes；随后仅对已知哈希匹配的 prefix 文件去重，1314个hardlink
避免1108287450 bytes重复数据。没有裁剪 GameAssembly 的代码或改变其固定哈希。

按一次 du 联合计算（避免 hardlink 重复计数），运行时连同本轮保留诊断约1.50 GiB：
Wine约490 MiB、prefix额外约156 MiB、stage/Python/fixture约867 MiB，加小型X11和脚本。
原始Ubuntu deb恢复材料另留约201 MiB。已核对本地保留副本的两份远端传输压缩包，
再释放546684781 bytes。必需303个bundle仍保留，未用“缺资源也继续跑”换空间。

## 消费接口和证据

checkin 独立 API 使用 Linux Node准备请求、python-native路径适配、Wine下Windows Python完整执行。
准备器入口修复了 StateDirectory symlink / Windows junction 下退出0却不写请求的问题，
通过 canonical realpath 判断main；普通import保持无副作用，有纯fixture回归。
最终API保留完整stats/未知字段，artifactsRetained=false，不暴露已删除的probeReport。
sessionFieldsReady=false；这些离线输出不是已绑定在线会话的可提交结算包。

部署脚本快照在 worker/deploy-linux；原始采样、proof和每次结果位于：

- D:/develop/DoctorateNext/tmp/native-worker-deploy-20261115/
- 远端 /root/release/ark-native-worker-20261115/
- 最终 minimal 输出 /var/lib/ark-native-worker/drive-d/offline/checkin-minimal-01.json

APK路线的真实ABI/ELF证据见 apk-il2cpp-feasibility-2026-11-15.md。
当前APK无x86_64库；AArch64/Bionic/JNI执行尚未验证，不能声称它已经节省RAM或加速。

本轮相关回归：stager50、音频typed变换10、replay边界27、准备器11、checkin51通过；
strict TypeScript检查通过。它们分别验证原生执行以外的契约；真实结果仍以保留的原生E2E为准。
