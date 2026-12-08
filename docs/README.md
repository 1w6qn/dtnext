# 文档导航

如何在本机启动见[项目首页](../README.md#快速开始)；修改代码前先看[开发约定](../AGENTS.md)。

## 使用与运维

| 任务 | 入口 |
| --- | --- |
| 配置或部署服务 | [主配置字段](configuration.md) · [生产构建与启动](operations/production.md) · [可选的外部支付](operations/external-pay.md) |
| 启动 PC 客户端、选存档或进入历史活动 | [客户端接入](client-service-2026-11-16.md) · [官服／私服切换](client-server-switching.md) |
| 更新和发布游戏资源 | [资源更新、校验与回退](resource-updates.md) |
| 构建并发布服务器与工具 | [GitHub Actions 自动构建和标签发布](operations/github-release.md) |
| 调整集成战略 | 同一份[配置手册](operations/rlv2.md)覆盖[地图生成](operations/rlv2.md#地图生成)与[随机池](operations/rlv2.md#随机池)。 |
| 查看或关闭卫戍协议协作房间 | [卫戍协议管理员 CLI](operations/stronghold-admin-cli.md) |
| 配置离线基建排班、比较产出 | [基建规划使用手册](../tools/dtnext-base-plan/usage.md)，内含 `base-plan.json` 示例。 |

## 开发与查证

| 任务 | 入口 |
| --- | --- |
| 确定下一阶段先做什么 | [长期目标、实施顺序与完成条件](roadmap.md) |
| 改架构、请求执行或持久化 | [分层架构](design.md#2-分层架构) · [持久化设计](design.md#8-持久化日志即事实) |
| 生成内容包或查表 | [内容包](data/01-tables.md) · [资源格式](data/04-assets.md) · [数据包工具](../tools/data-package/) |
| 修改玩家状态或协议 | [玩家状态](data/02-player-state.md) · [存档样本](data/02b-save-shape.md) · [协议清单](data/03-protocol.md) · [契约源](../contracts/) |
| 改管理 API、控制台或客户端工具 | [管理面与控制台](gui-design.md) · [APK 工具说明](apk-workflow.md) · [元数据工具](../tools/il2cpp-metadata/README.md) · [运行时桥](../tools/il2cpp-bridge/README.md) |
| 查游戏机制或专题依据 | [PRTS 固定修订索引](kb/index.md)与[同步说明](kb/README.md)；集成战略与卫戍协议的社群实测见[路标档案馆调研](research/lubiao-wiki.md)。 |
| 确认某版本实测过什么 | [审计目录](audit/README.md)按域索引报告；需要复核时选用[审计流程](audit/workflow.md)。性能数字只适用于[性能记录](perf/)各自的环境。 |

## 新文件放在哪里

- **代码按职责和所属域放置。** 服务端代码放 `crates/<crate>/src/`；独立运行或有自己构建入口的程序放 `tools/<工具名>/`；跨工具编排放 `scripts/`。一个域需要多个 Rust 源文件时，用普通 `mod` 和同名子目录承接，文件用 `snake_case.rs`，避免用长前缀和多个 `#[path]` 在父目录模拟层级。目录整理不改协议名、CLI 名或存档格式。
- **配置与产物分开。** 随仓运行配置放 `config/`，契约源放 `contracts/`。`data/` 内的规则数据与本地生成的包、缓存按[数据清单](data/01-tables.md)区分。运行中的账号、存档和日志留在 `run/`；`target/` 是构建产物，`tmp/` 也可能含本机工具链，都不放正式源码或手册。
- **操作手册按任务合并。** 跨组件的操作步骤放 `operations/`，仅属于某个工具的命令与参数放其工具目录。同一主题只维护一份正文，其余入口链接到相应章节。新手册用不带日期的小写连字符名；已被脚本或配置引用的稳定入口不因统一外观而改名。
- **证据按用途留存。** `docs/data/` 说明数据格式和协议；[research/](research/) 记录某个机制的依据；[audit/](audit/) 记录检查的版本、日期和范围；[kb/](kb/) 收录知识库索引。一次性审计或实验在文件名注明日期 `YYYY-MM-DD`，被取代且需要追溯的整份材料放 `archive/`，不当作当前操作说明。

## 常用代码定位

- 活动：规则按 Side Story、限时事件、独立活动、签到回流及共用能力归入 [rules/activities](../crates/dtnext-rules/src/activities/)；分片和 HTTP 适配分别在 [shard/activities](../crates/dtnext-shard/src/activities/) 和 [net/server/activities](../crates/dtnext-net/src/server/activities/)。按活动 ID 搜索，不按客户端版本猜文件名。
- 管理面：可序列化的[命令和回执](../crates/dtnext-core/src/operations/)与启动层的[管理装配](../crates/dtnext-bin/src/management/)分开；[插件签名与仓库协议](../crates/dtnext-core/src/plugins/)不混在管理命令中。
- 桌面内部脚本放 [scripts/gpui](../scripts/gpui/)，保留根目录启动入口。压测请求配比位于 [config/bench](../config/bench/)，不混入正式服务配置。

## 历史资料

- [《明日方舟》官方 PC 与 Android 客户端链接存档（2026-11-27）](archive/official-client-downloads-2026-11-27.md)
- [2026-11-17 常用文档快照](archive/common-docs-2026-11-17/index.md)
- [原 README 实施流水](archive/readme-2026-11-16.md)
- [第一版架构设计](archive/design-v1.md)
