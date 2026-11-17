# 独立 Linux 离线 worker 部署快照

这些脚本对应 2026-11-15 的 private Wine 10 / Ubuntu x86_64 部署，路径和版本有意固定。
它们不会安装全局 Wine，不修改生产 checkin，也不会自动发现游戏或账户文件。
不是通用安装器。真实结果、失败实验和性能边界见 ../../docs/native-battle-server-2026-11-15.md。

## 文件职责

- wine-run：私有 Wine、HOME、cache、prefix、DLL 搜索和字体配置；启动仅 Unix socket 的 Xvfb；
  退出仅处理本 prefix 的 wineserver 与自己保存的 Xvfb PID。
- run-limited：flock 单并发，systemd transient unit，固定用户身份的 DynamicUser、
  独立 StateDirectory、无网络、只读系统和资源限额。服务输出写独立日志文件。
- python-native：Linux Node 的 shell:false 单可执行入口，将明确传入的 POSIX 参数映射到 D: 或 Z:，
  运行 Windows Python 下的完整 orchestrator。只包装 worker.exe 不足以保证 Windows 路径契约。
- server-job.py：每 0.5 秒采样本次 cgroup 的 RAM、swap、CPU、pressure 与事件；
  超时仅停止自己指定的 transient unit。输出报告必须是新文件。
- fontconfig.xml：私有字体路径。
- package-offline.py：固定 fixture 与原始完整 stage 的一次性传输配方；输出必须全新，
  不是已经部署并做过后续 release/audio 变换的精简运行时镜像。嵌入 Python 的 _pth
  必须包含受信任的 worker 模块目录，以便 isolated Python 导入 replay_input。

## 已部署路径

- 可执行与脚本：/opt/ark-native-worker/20261115
- 私有状态：/var/lib/ark-native-worker（systemd 映射到 /var/lib/private）
- Wine prefix：/var/lib/ark-native-worker/prefix-v2
- D: 映射：/var/lib/ark-native-worker/drive-d
- 原生 stage：D:/develop/DoctorateNext/tmp/unity-worker-global-user-20261115-15-native-grading-options
- 记录与恢复材料：/root/release/ark-native-worker-20261115

manifest 中原 source gameDir 在服务器仅是明确记录的空存在性边界目录；未复制安装游戏或账号数据。
canonical path、隔离身份、GameAssembly 和资源哈希校验均继续执行。
标准库、bootstrap、303 个真实必需 bundle 不在每次任务之间重复导出。

## 运行边界

CPUQuota=100%、CPUWeight=20、Nice=10、IOWeight=10；
MemoryHigh=900M、MemoryMax=1200M、MemorySwapMax=512M；TasksMax=128。
RuntimeMaxSec=150，外层监控最大 175 秒。生产 2 vCPU / 1735 MiB 主机当前只允许一个任务。
现有实验不能支持多 worker 并发、任意关卡、在线结算或长期常驻引擎的性能结论。

修改 prefix / Wine 二进制前先确认本组 transient unit 均已结束。
压缩包、deb、调试段、prefix 副本和最终执行镜像是不同的空间类别，
不要将传输压缩大小冒充运行磁盘占用，或将 hardlink 的两个路径重复计入。
保留原始 Ubuntu deb 作为 Wine 恢复源；只清理有精确路径和哈希的自有传输缓存。
