# Linux 合成存档恢复验收

这是手动存储层演练，不是游戏或发行验收。示例对应已经云端验过的提交 `35a83f6d2f83142c8fa7cb697063d4fe08d9ef2e`。需要非 root 的 Linux x86-64、项目固定 Rust 1.99.1、Bash、Python 3.11+、Git、C 编译器和空闲临时空间。不从日常存档、配置文件、账户或运行中的客户端取数据；不启动服务。只从明确的 Git 提交提取源码及锁文件，创建独立最小工作区，依赖保持原锁定版本。

```bash
# 第三个参数是自己选择的可写临时目录，无需在源码根目录写入。
DTNEXT_QA_CARGO_HOME=/path/to/locked-cargo-cache bash run.sh \
  --snapshots /path/to/dtnext 35a83f6d2f83142c8fa7cb697063d4fe08d9ef2e /path/to/scratch

# 私有故障盘只在显式选 --faults 时开启。
DTNEXT_QA_CARGO_HOME=/path/to/locked-cargo-cache bash run.sh \
  --faults /path/to/dtnext 35a83f6d2f83142c8fa7cb697063d4fe08d9ef2e /path/to/scratch
```

默认只做快照演练，完全离线，**不会挂载、杀写入进程或设置写入限额**。没有锁定依赖缓存时，先填正确的缓存路径，或显式加 `--fetch` 获取原锁中 crates.io 的公共依赖。提交路径不含系统配置和用户数据。每次保留独立的证据文件及其 SHA-256。

`--snapshots` 通过编译自仓库的 `desktop_recovery.rs` 等价命令路径，测试已提交普通/满配隔离、冷备份、新槽还原、真实 Redb aux 中的旧备份、错包/摘要/同名及占用拦截。aux 数据是合成的，不代表已实测服务在线备份导出。

`--faults` 仅使用可确认不传播的独立用户与挂载命名空间，原 UID 不变、无 root 运行；挂载限额为 24 MiB，在实际写程序前清空子进程的能力集合。若工具缺失或命名空间、权限边界无法确认，返回 77（跳过，不能算通过），不换用真实分区。仅对工具自己启动的子进程发送信号或施加文件长度限制，实际测 Redb/DTL3 的重放、半帧裁剪、错误写入不能确认和没有重放重复。故障目录退出时随私有挂载消失，外层证据仍保留。

附带的独立验证代码用合成操作验证存储层。不能据此声称已通过真实 Windows 回退、在线服务导出、客户端存档、生产确认时序或物理断电验收。
