# AGENTS.md

DoctorateNext 是 Rust 明日方舟私服服务端。沟通与文档默认使用中文。

## 按任务读取

- 架构或持久化变更：读 [设计约束](docs/design.md) 的相关章节。
- 协议或业务行为：读 [协议清单](docs/data/03-protocol.md)、对应的 [调研](docs/research/) 和 [审计](docs/audit/README.md)。客户端契约、官方内容包与实测抓包是依据；第三方服务端只作行为线索。
- 玩家状态或数据包：读 [状态结构](docs/data/02-player-state.md) 与 [数据表](docs/data/01-tables.md)。
- 管理面或控制台：读 [GUI 约束](docs/gui-design.md)。
- PC 客户端联调：读 [接入说明](docs/client-service-2026-11-16.md)；桥与元数据工具各自的 README 位于对应工具目录。

设计与归档含历史阶段记录，当前实现和可用参数以源码、配置及 CLI 为准。README 保留简介、启动步骤与导航；行为证据写入对应主题文档，实施流水放入归档。

## 执行效率

- 同一会话已读且未变化的材料直接复用；先用 `rg -n` 定位，再读取有关函数／段落。常规工具输出约 1000–2000 tokens，完整证据落盘，只回传结论、失败项和路径。
- 独立读取可批处理；依赖操作、写入及恢复按顺序执行。子任务传最小必要上下文，独立任务优先 `fork_turns="none"`；委派后复用结论，主代理集中集成与验证。
- 一批相关修复汇总后统一生成、构建和部署；源码及依赖未变化的构建、检查不重复执行。新失败或新改动只重跑受影响范围。
- 逐域审计、隔离请求及真实客户端验证遵循 [审计执行流程](docs/audit/workflow.md)，复用 `scripts/lib/ClientAudit.psm1` 的连接和认证会话。该模块是手工操作工具，不是自动化测试套件，结束时保留。
- 发现异常先查看当前状态与最小差异，再修复／继续；已经成功或可能已生效的写请求不整段重放。阶段进展记录在本轮证据摘要，最终回复只写结果、主要修复、验证范围与报告链接。

## Git 提交

- 完成本轮修改并通过相应验证后，自动创建本地 Git 提交，无需再次确认；用户明确要求暂不提交时遵从。
- 仅暂存并提交本轮任务的改动，保留其他未提交内容及暂存状态；提交信息简明描述实际变更。
- 提交后核对提交内容，并在最终回复中提供提交哈希。推送到远端仅在用户明确要求时执行。

## 实现约束

- 替换或重构实现时，同步清理已被替代的旧代码、废弃入口、无用兼容分支及仅服务于旧路径的依赖和配置，并更新相关引用与文档。仍有真实调用或存档／WAL 兼容需求的代码，保留并注明原因与移除条件。
- 玩家状态由所属分片独占。网络层负责协议与投递，规则放在 `dtnext-rules`，日志和持久化由分片层协调。
- 规则层显式接收内容包、状态和业务时间，不做 IO、不直接取系统时钟。随机结果或种子须可从 WAL 恢复；影响状态的遍历保持确定顺序。
- 状态写操作同时维护实时执行与 WAL 重放分支，新增 op 使用未占用编号。先完成业务校验再扣费、发奖或推进状态，失败不能留下部分变更。
- 通过 `dtnext-state` 的状态接口修改分区，维护 delta、缓存失效与持久化脏位。服务端扩展放在隐藏分区 `dnExt`，不得出现在客户端全量或 delta 中。
- 游戏数值优先读取内容包；未确认的行为标明证据与缺口，避免把参考实现的简化逻辑当作官方规则。
- 管理面使用独立监听与凭据；玩家读写通过分片控制通道，写命令进入 WAL。控制台沿用 SSR 与原生 JS/CSS。

## 构建与验证

在仓库根目录执行 PowerShell 命令。脚本通过 `scripts/env.ps1` 使用 `tmp/rust` 下的本地 Rust 工具链；本机 MinGW 链接器路径在 `.cargo/config.toml`，换机器时先核对路径。

```powershell
pwsh -NoProfile -File scripts/build.ps1          # debug workspace 构建
pwsh -NoProfile -File scripts/build.ps1 -Release # 需要 release 产物时
```

直接调用 Cargo 前先执行 `. ./scripts/env.ps1`。按改动范围选择构建目标，避免无关的全仓格式化。

**本项目不新增自动化测试**（约定见 `docs/design.md` 开头）。通过构建、契约检查、手工请求、真实客户端核验及按需 bench / WAL 重放对拍验证；记录实际结果和未验证范围。仅修改文档时核对命令、路径和链接即可。

## 契约生成

修改端点时编辑 `contracts/` 中对应清单，并更新处理分支；`crates/dtnext-contract/src/generated.rs` 由生成器维护。

```powershell
pwsh -NoProfile -File scripts/contract.ps1         # 重新生成
pwsh -NoProfile -File scripts/contract.ps1 -Check  # 核对生成文件
pwsh -NoProfile -File scripts/contract.ps1 -Report # 查看覆盖情况
```

客户端类型映射来自外部反编译树；修改该映射时使用 `scripts/type-map.ps1 -Reference <目录>`（或设置 `ARKNIGHTS_REF`），并核对 `contracts/type-overrides.json` 中的人工覆盖。

## Subagent routing

When a task has a focused, independent coding or code exploration subtask that benefits from delegation, use a subagent with the default model configured in `config.toml`. Keep the main agent responsible for planning, integration, and final verification. Do not delegate work solely to create parallel activity. Follow any explicit user choice of agent or model instead.
