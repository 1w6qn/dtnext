# 文档导航

按当前任务选一篇入口即可。日常约定见 [AGENTS.md](../AGENTS.md)，启动命令见[项目首页](../README.md)。

| 要做的事 | 先读 | 再按需定位 |
| --- | --- | --- |
| 改架构、请求执行或持久化 | [架构约束](design.md) | `crates/dtnext-shard`、`dtnext-state`、`dtnext-store` |
| 生成内容包或查表 | [内容包](data/01-tables.md) | [资源格式](data/04-assets.md)、`tools/data-package` |
| 修改玩家状态或落库 | [玩家状态](data/02-player-state.md) | [存档样本](data/02b-save-shape.md)、[持久化设计](design.md#8-持久化日志即事实) |
| 维护端点与请求／响应 | [协议](data/03-protocol.md) | `contracts/`、`contract-gen` |
| 改管理 API 或控制台 | [管理面约束](gui-design.md) | `crates/dtnext-manage`、`crates/dtnext-bin/src/manage_backend.rs` |
| 配置离线基建排班、比较产出 | [基建规划使用手册](../tools/dtnext-base-plan/usage.md) | `config/base-plan.*.example.json` |
| 查游戏业务依据和缺口 | [审计导航](audit/README.md) | [PRTS Wiki](https://prts.wiki/)、对应域的报告及 [research/](research/) 专题 |
| 查机制、公式或活动规则 | [PRTS 机制知识库](kb/index.md) | [同步与检索](kb/README.md) |
| 查集成战略与卫戍协议的社群实测 | [路标档案馆调研](research/lubiao-wiki.md) | 藏品池、地图构造与出怪预览 |
| 用户要求审计或客户端联调 | [按需审计流程](audit/workflow.md) | 对应工具与既有证据 |
| 启动本机私服、选择存档 | [客户端接入](client-service-2026-11-16.md) | [官服／私服切换](client-server-switching.md) |
| 更新和发布游戏资源 | [资源更新](resource-updates.md) | `tools/data-package`、`dtnext-data::resources` |
| 改 APK 或操作运行时桥 | [APK 流程](apk-workflow.md) | [元数据工具](../tools/il2cpp-metadata/README.md)、[运行时桥](../tools/il2cpp-bridge/README.md) |

## 资料的用途

- 常读入口记录当前约束、源码位置和常用操作；细节以对应实现、配置和契约清单为准。
- `research/` 保存特定问题的行为依据，`audit/` 保存对应日期与范围的结论；只读目标主题。
- `kb/` 是 PRTS 页面的固定修订快照与索引，用于离线查机制；数值以内容包为准。
- [性能记录](perf/) 中的数字只适用于对应日期和环境。
- 表数、路由数、存档体积随版本变化，从实际内容包、`contracts/` 和存档读取。

## 历史资料

- [《明日方舟》官方 PC 与 Android 客户端链接存档（2026-11-27）](archive/official-client-downloads-2026-11-27.md)
- [本轮改写前的完整文档](archive/common-docs-2026-11-17/index.md)
- [原 README 实施流水](archive/readme-2026-11-16.md)
- [第一版架构设计](archive/design-v1.md)

历史版本用于追溯旧章节号、方案和实验，不作为当前实施步骤。
