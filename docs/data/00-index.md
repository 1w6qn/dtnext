# 数据、状态与协议导航

本目录的常读文档说明当前接口与修改入口；旧版本规模、字段清点和设计预算见[完整快照](../archive/common-docs-2026-11-17/data/00-index.md)。

| 问题 | 入口 | 当前事实来源 |
| --- | --- | --- |
| 内容包怎样生成和查表 | [01-tables](01-tables.md) | `tools/data-package`、`crates/dtnext-data`、实际包的 manifest/schema/index |
| 玩家状态怎样修改和落库 | [02-player-state](02-player-state.md) | `dtnext-state`、`dtnext-shard`、`dtnext-store` |
| 端点和请求／响应怎样维护 | [03-protocol](03-protocol.md) | `contracts/`、`contract-gen`、网络处理分支 |
| 游戏机制、公式或活动规则 | [PRTS 机制知识库](../kb/index.md) | 本地固定修订快照；数值仍以内容包为准 |
| 下载资源、发布与导入 | [资源更新](../resource-updates.md) | `dtnext-data::resources` 及资源工具 |

## 数据流

- 官方 bundle／热更清单 → `data-package build` → 内容包 → `index` 补 schema 与索引 → 规则查表。
- 玩家种子／redb 基线／WAL 尾部 → 分片物化状态 → 业务修改 → 客户端投影与持久化。
- 客户端契约与行为证据 → `contracts/` → 生成协议代码 → 网络分发与规则实现。

内容包、协议和存档的版本分别追踪。发布 ID、内容 hash、客户端版本及资源版本不能互相替代。

## 维护原则

- 数值读当前内容包，协议形状看客户端证据及对应清单，游戏机制查 [PRTS 机制知识库](../kb/index.md) 并核对修订号。Rust 源码说明当前实现，不替代机制依据。
- 分区可缺席，未知字段需保留；服务端内部数据放 `dnExt`。
- 生成文件回到输入清单和生成器修改；游戏规则及跨层提交语义由实现负责。
- 历史表数、路由数、JSON 体积与内存估算只用于追溯，不在各文档重复维护。

## 深入资料

- [真实存档形状样本](02b-save-shape.md)：特定存档的字段参考，不是所有玩家的完整必选字段。
- [资源格式调研](04-assets.md)、[运行时结构设计](05-runtime-structures.md)：早期清单，涉及现状时回到源码。
- [业务审计](../audit/README.md)：按域查规则依据与已知缺口。

只读取本轮涉及的主题；构建、生成和专项核验按 [AGENTS.md](../../AGENTS.md) 执行。
