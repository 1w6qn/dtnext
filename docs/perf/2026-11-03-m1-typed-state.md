# M1：类型化状态（惰性分区 + 槽树）（2026-11-03）

> 证据等级：【实测】本轮本机跑出；单次采样，后续随 bench 多玩家/混合端点补中位与 p99。

## 环境

- 机器：Windows 开发机，同机；release（lto=thin, codegen-units=1, panic=abort, opt-level=3）
- 样本：真实存档 D:\develop\DoctorateTs\data\user\databases\1.json，1,319,799 B，52 个顶层分区
- 命令：cargo run --release -p dtnext-state --example state_bench

## 结果【实测】

| 操作 | 耗时 |
| --- | --- |
| from_save_json（serde 解析 + 规范化 + 拆分区） | 20.85 ms |
| from_save_shared（扫描顶层 + 区间共享，零拷贝） | 3.88 ms |
| user_bytes 重建（改 1 个分区后，1.32MB） | 476 µs（约 2.8 GB/s） |
| user_bytes 缓存命中 | 0（无编码，直接返回缓存） |
| set_i64 + take_delta_json（1 条脏路径） | 0.8 µs |
| 槽树已解析后的 read+write | 0.2 µs |
| 初始分区状态 | 52 total / 52 raw-shared / 0 parsed |

## 口径与限制

1. from_save_shared 的 3.88ms 是"首个玩家物化"里唯一的一次性成本；同一分片内后续玩家只增量解析自己碰到的分区。
2. user_bytes 476µs 是缓存失效后重建全量的成本（memcpy 1.32MB + 重编码走 type 过的分区）；缓存命中时 0 成本。
3. 这是状态层微基准，不含 HTTP/分片调度/gzip；"500 活跃 / syncData 缓存命中 p99 ≤20ms"仍以 dtnext-bench 端到端为准（M1 三门槛待补）。
4. M0 JSON 桥接路径（from_save_json，20.85ms）保留给启动校验与冷存储/快照回读，不在请求热路径上。
