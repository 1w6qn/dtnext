# 文档导航

如何在本机启动见[项目首页](../README.md#快速开始)；修改代码前先看[开发约定](../AGENTS.md)。

## 使用与运维

| 任务 | 入口 |
| --- | --- |
| 配置或部署服务 | [主配置字段](configuration.md) · [生产构建与启动](operations/production.md) · [可选的外部支付](operations/external-pay.md) |
| 启动 PC 客户端、选存档或进入历史活动 | [客户端接入](client-service-2026-11-16.md) · [官服／私服切换](client-server-switching.md) |
| 查找工具、固定常用入口、切换游戏和存档 | [桌面快速开始](../README.md#windows-桌面与-pc-客户端) · [桌面操作与限制](gui-design.md#windows-原生桌面控制台) |
| 规划一关、调整部署、复核结果 | [本机离线规划](../tools/battle-plan/README.md) · [客户端独立演习](../tools/il2cpp/bridge/docs/client-solver.md) |
| 更新和发布游戏资源 | [资源更新、校验与回退](resource-updates.md) |
| 构建并发布服务器与工具 | [GitHub Actions 自动构建和标签发布](operations/github-release.md) |
| 调整集成战略 | [配置手册](operations/rlv2.md) · [地图生成](operations/rlv2.md#地图生成) · [随机池](operations/rlv2.md#随机池) |
| 查看或关闭卫戍协议协作房间 | [卫戍协议管理员 CLI](operations/stronghold-admin-cli.md) |
| 配置离线基建排班、比较产出 | [基建规划使用手册](../tools/base-plan/usage.md)，内含 `base-plan.json` 示例。 |

## 开发与查证

| 任务 | 入口 |
| --- | --- |
| 规划官服还原、选择下一批实现与验收场景 | [实施路线图](roadmap.md) |
| 核对文档中的未接、部分或过时标记 | [文档未接项复核](roadmap.md#文档未接项复核) |
| 改架构、请求执行或持久化 | [分层架构](design.md#2-分层架构) · [持久化设计](design.md#8-持久化日志即事实) |
| 生成内容包或查表 | [内容包](data/01-tables.md) · [资源格式](data/04-assets.md) · [数据包工具](../tools/data-package/) |
| 修改玩家状态或协议 | [玩家状态](data/02-player-state.md) · [存档样本](data/02b-save-shape.md) · [协议清单](data/03-protocol.md) · [契约源](../contracts/) |
| 改管理 API、控制台或客户端工具 | [管理面与控制台](gui-design.md) · [APK 工具说明](apk-workflow.md) · [元数据工具](../tools/il2cpp/metadata/README.md) · [运行时桥](../tools/il2cpp/bridge/README.md) |
| 查游戏机制或专题依据 | [PRTS 固定修订索引](kb/index.md)与[同步说明](kb/README.md)；集成战略与卫戍协议的社群实测见[路标档案馆调研](research/lubiao-wiki.md)。 |
| 确认某版本实测过什么 | [审计目录](audit/README.md)按域索引报告；需要复核时选用[审计流程](audit/workflow.md)。 |

## 常用代码定位

- 在 [crates/](../crates/) 按活动 ID 查找[网络路由](../crates/dtnext-net/src/server/activities/)、[分片执行](../crates/dtnext-shard/src/activities/)和[玩法规则](../crates/dtnext-rules/src/activities/)。
- 管理面分为[命令和回执](../crates/dtnext-ops/src/)、[启动装配](../crates/dtnext-bin/src/management/)和[插件协议](../crates/dtnext-plugins/src/)。
- 桌面入口在 [tools/gpui/](../tools/gpui/)，[桌面后台任务](../tools/gpui/src/native/)随 EXE 构建。[压测配置](../config/bench/)与服务配置分开。

## 新文件放在哪里

- Rust 模块按职责分目录，用 `mod`、同名子目录和 `snake_case.rs`，避免长前缀和多处 `#[path]`。开发命令放 [tools/xtask/](../tools/xtask/)，[scripts/](../scripts/) 只放[审计](../scripts/audit/)和[发布](../scripts/release/)脚本。
- 随仓配置放 [config/](../config/)，契约放 [contracts/](../contracts/)，[data/](../data/) 按[数据清单](data/01-tables.md)区分规则与生成物。`run/`、`target/`、`tmp/` 分别存放运行数据、构建产物和临时文件或本机工具链。
- 跨组件手册放 [operations/](operations/)，工具用法放对应工具目录。同一主题只维护一份正文。新手册用小写连字符命名，不带日期，保留已有稳定入口。
- [data/](data/) 记录格式与协议，[research/](research/) 记录机制依据，[audit/](audit/) 标明版本、日期与范围，[kb/](kb/) 存放知识库索引。一次性审计或实验文件名注明 `YYYY-MM-DD`。
