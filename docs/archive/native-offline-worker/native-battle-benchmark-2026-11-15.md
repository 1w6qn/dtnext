# 原生无渲染回放 benchmark — 2026-11-15

本次对已验证的普通 1-7 录像实际执行了 15 次原生回放。原生 Python 完整调用的中位耗时为 **10.958 秒**，checkin 开发态 CLI 为 **11.990 秒**；对应 146.766525 秒游戏内时间，分别约为实时的 **13.39 倍**、**12.24 倍**。

## 环境与范围

- Intel Core i9-14900HX，24 核 / 32 逻辑处理器，约 31.62 GiB 可见内存。
- Windows 11 10.0.26300，平衡电源方案；没有锁定 CPU 频率或清空操作系统文件缓存。
- Python 3.14、Node v24.21.0、psutil 7.2.2。
- 当前独立引导 worker 来自 `target/debug/worker.exe`，不是 release 性能结论。
- global Unity 2021.3.39f1、已验证 GameAssembly、V079 资源、303 个所需 bundle、Null graphics。
- 录像、阵容与资源均使用此前验证的 1-7 fixture，不代表其他关卡、阵容、活动模式或未来版本。

原始数据、每次命令、输入与实现哈希、每次结果、进程采样摘要保存在：

`D:/develop/DoctorateNext/tmp/native-battle-benchmark-20261115/benchmark.json`

## 测量方法

两种调用方式各预热 1 次，然后各测量 5 次。以 Python、checkin 交替顺序运行，每次新建原生进程、新建输出目录，默认每 120 个 tick yield。所有调用串行，共享 stage 不做并发吞吐实验。这是“文件缓存已预热的新进程启动”，不是冷磁盘启动，也不是常驻引擎复用。

外侧 `perf_counter` 包含子进程启动、完整执行和正常清理。Python 路径直接消费已准备请求；checkin CLI 还包含 ts-node 启动、Node 录像准备器、临时目录创建、结果验证与清理。两者的差值不能等同于纯 API 调用开销。

每 25 ms 采样本次启动进程及其子进程。下面的内存是同时存在的进程工作集之和的采样峰值：共享页面可能被重复计入，不是独占物理内存；短暂峰值也可能漏采。benchmark 父进程自身不计入。

## 完整调用结果

下表均排除预热，中位数基于每种方式的 5 次实测。

| 调用方式 | 最小耗时 | 中位耗时 | 最大耗时 | 相对游戏实时 | 进程树工作集峰值中位数 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 原生 Python runner | 10.872 s | **10.958 s** | 11.149 s | **13.39×** | 1167.89 MiB（1.14 GiB） |
| checkin 完整 CLI | 11.660 s | **11.990 s** | 12.320 s | **12.24×** | 1347.61 MiB（1.32 GiB） |

两者耗时中位数相差约 1.033 秒。原生 worker 自身工作集采样峰值的中位数约为 1116 MiB；checkin 的额外进程提高了聚合工作集。

## 独立分段计时

另测 3 次带分段计时的回放，不混入上表。仅在本次生成的 Lua 副本中插入 `System.Diagnostics.Stopwatch` 只读打点，未修改生产 Lua 模板、原生 runner、游戏安装或资源。每次结果仍经过原始 runner 的完整接受条件和 benchmark 一致性检查。

| 阶段 | 最小耗时 | 中位耗时 | 最大耗时 |
| --- | ---: | ---: | ---: |
| Lua 内场景加载前的资源、DB、输入与实例准备 | 4.590 s | **4.611 s** | 5.821 s |
| 原始战斗场景加载与等待 | 0.269 s | **0.273 s** | 0.294 s |
| 场景对象校验、回放初始化与启动前准备 | 0.242 s | **0.246 s** | 0.252 s |
| StartGame 与 4403 ticks 回放推进 | 1.597 s | **1.776 s** | 1.950 s |
| 结束校验、RNG 读取、统计与序列化 | 0.034 s | **0.035 s** | 0.044 s |

回放推进阶段约为游戏实时的 **82.62 倍**。这个阶段包含 Lua 每 tick 校验、coroutine yield 和 Unity 帧调度，不能称为纯原生战斗内核 CPU 耗时。

Lua 计时从任务正文开始，到完整结果序列化结束，停在最终结果写盘之前。其计时区间之外的 worker 生命周期中位数约 4.289 秒，涵盖引导、关键文件校验、Unity 初始化、正文前后工作、退出及父进程诊断解析等，不能全部归因于单独一个初始化步骤。各行中位数来自不同样本，不能直接相加还原某次总耗时。

分段结果显示，目前主要成本在每次启动与初始化；统计序列化占比很小。当前数据没有测量常驻进程、release 引导器、更大 batch 或多 worker 并行带来的收益。

## 结果与进程验证

- **15/15 次通过**原生完成条件及 benchmark 一致性检查，包含 2 次预热、10 次正式完整调用、3 次分段调用。
- 每次自然完成 4403 ticks、146.7665252685547 秒，41 击杀、剩余生命 10，`completeState=3`、`percent=100`。
- 主要战斗统计、分类计数、胜负和两条有效 Legacy RNG 开始/结束状态均与此前真实结果一致。
- 一致性比较明确排除已知波动的 `endTs`、SDK `extraInfo`、鲜活 outcome 的 `saveTime`；`idList` 比较成员，实际结果保留原始顺序。未消费的继承 System.Random 基类状态不作为跨进程相同的要求。
- 无采样访问错误；结束后无本次启动的 staged worker 留存。
- 输出仍为离线空账号上下文，`sessionFieldsReady=false`，不扩大此前的线上结算或账号快照支持范围。

## 复跑

依赖当前 Python 环境中的 `psutil`。脚本只运行显式路径，不发现账号、配置或已安装游戏。输出目录必须全新：

```powershell
python tools/il2cpp-bridge/worker/benchmark-replay.py `
  --stage D:/develop/DoctorateNext/tmp/unity-worker-global-user-20261115-15-native-grading-options `
  --request D:/develop/DoctorateNext/tmp/worker-request-main-01-07-current.json `
  --replay D:/develop/checkin/.cache/replay-pull/1w6qn/main_01-07.b64 `
  --checkin D:/develop/checkin `
  --expected D:/develop/DoctorateNext/tmp/checkin-native-battle-main-01-07-verified-20261115.json `
  --output D:/develop/DoctorateNext/tmp/new-native-battle-benchmark `
  --runs 5 --profile-runs 3
```

benchmark 不含导出、拷贝和准备 stage 的一次性耗时。样本较少，仅报告本机 min/median/max，不作 p95、长期稳定性或并发容量结论。
