# AGENTS.md

DoctorateNext 是 Rust 明日方舟私服服务端。沟通与文档默认使用中文。

## 按任务读取

- 架构或持久化变更：读 [设计约束](docs/design.md) 的相关章节。
- 协议或业务行为：读 [协议清单](docs/data/03-protocol.md)、对应的 [调研](docs/research/) 和 [审计](docs/audit/README.md)。客户端契约、官方内容包、实测抓包与 [PRTS 机制知识库](docs/kb/index.md) 都是重要信源；第三方服务端只作行为线索。
- 查机制、公式或活动规则：先读 [PRTS 机制知识库](docs/kb/index.md)，本地快照索引按 [知识库说明](docs/kb/README.md) 离线重建；只有确需在线更新时才同步快照。数值仍以内容包为准。
- 玩家状态或数据包：读 [状态结构](docs/data/02-player-state.md) 与 [数据表](docs/data/01-tables.md)。
- 管理面或控制台：读 [GUI 约束](docs/gui-design.md)。改 Windows GPUI 交互、布局或信息架构时，使用 [dtnext-gui-design Skill](.agents/skills/dtnext-gui-design/SKILL.md)。
- PC 客户端联调：读 [接入说明](docs/client-service-2026-11-16.md)；桥与元数据工具各自的 README 位于对应工具目录。

同一主题只在一处维护。修改时合并分散说明，删除重复文档、已被实现取代的草图和失效清单，链接指向现行专题。只有需要长期维护且没有合适归处的内容才新建文档。README 只放简介、启动步骤与导航；行为证据注明版本与范围，确需保留的历史材料放入 `docs/archive/`。实现与参数以源码、配置及 CLI 为准。

## 执行效率

- 目标明确时直接动手，不先复述需求或罗列计划。只有答案会改变做法时才追问；进度只说实际发现、阻碍或需要用户决定的事。
- 额外检查只回答具体问题：除用户明确要求外，若检查结果不会改变修改或交付结论，就跳过。任务完成即停，不自行扩成审计或验收流程。
- 同一会话已读且未变化的材料直接复用；先用 `rg -n` 定位，再读取有关函数／段落。常规工具输出约 1000–2000 tokens，完整证据落盘，只回传结论、失败项和路径。
- 独立读取可批处理；依赖操作、写入及恢复按顺序执行。子任务传最小必要上下文，独立任务优先 `fork_turns="none"`；委派后复用结论，主代理负责集成。
- 一批相关修复集中处理；生成、构建和部署仅在需要对应产物时执行，已有结果直接复用。出现新失败或改动时，只补查受影响部分。
- 用户明确要求审计或客户端联调时，按需查阅 [审计执行流程](docs/audit/workflow.md)；其中的检查按本轮目标裁剪，不默认逐路由或整域回归。操作复用 `scripts/audit/ClientAudit.psm1` 的连接和认证会话，该共用工具结束时保留。
- 发现异常先查看当前状态与最小差异，再修复／继续；已经成功或可能已生效的写请求不整段重放。最终回复只写结果、提交哈希和必要限制，报告仅在任务要求时整理。

## Git 提交

- 完成本轮修改后，自动创建本地 Git 提交，无需额外验证流程或再次确认；用户明确要求暂不提交时遵从。
- 仅暂存并提交本轮任务的改动，保留其他未提交内容及暂存状态；提交信息简明描述实际变更。
- 提交后核对提交内容，并在最终回复中提供提交哈希。推送到远端仅在用户明确要求时执行。

## 实现约束

- 集成战略、基建、卫戍协议等大型活动或机制，先梳理整体生命周期、领域边界、状态与数据流、当前持久化模型、模块职责和扩展点，据此确定架构与接口后再分阶段实现；长期有效的设计并入现有设计文档。
- 用命名和代码结构表达意图；修改代码时，删掉附近已过时或只复述实现的注释，保留从代码看不出的原因、约束与兼容背景。
- 替换或重构实现时，自动删除前代实现、废弃入口、仅用于旧 WAL 格式的解码／重放／迁移分支，以及只服务旧路径的依赖和配置；不为旧版本兼容保留代码，尤其不保留旧 WAL 兼容。同步更新引用与现行文档。
- 玩家状态由所属分片独占。网络层负责协议与投递，规则放在 `dtnext-rules`，日志和持久化由分片层协调。
- 规则层显式接收内容包、状态和业务时间，不做 IO、不直接取系统时钟。随机结果或种子须可从 WAL 恢复；影响状态的遍历保持确定顺序。
- 状态写操作先在候选态完成校验和计算，再按所需耐久级别提交 DTL3 实际变更；恢复只应用快照或变更分区，不新增业务重放分支，也不重读种子、内容或重新掷随机数。失败不能留下部分变更。
- 通过 `dtnext-state` 的状态接口修改分区，维护 delta、缓存失效与持久化脏位。服务端扩展放在隐藏分区 `dnExt`，不得出现在客户端全量或 delta 中。
- 游戏数值优先读取内容包；实现或核对机制、条件、周期、奖励／消耗与概率时，主动查阅 PRTS Wiki 对应页面并注明适用版本。信源冲突时核对版本与已有证据，注明分歧及未确认处，避免把参考实现的简化逻辑当作官方规则。
- 管理面使用独立监听与凭据；玩家读写通过分片控制通道，写命令进入 WAL。控制台沿用 SSR 与原生 JS/CSS。

## 按需构建与检查

在仓库根目录运行 [cargo xtask](tools/xtask/src/main.rs)。`cargo xtask help` 列出任务和工具。入口由系统 Cargo 编译，Windows 主工作区优先使用 `tmp/rust` 下的 GNU 工具链，GPUI 使用 MSVC。换机器时先核对 `.cargo/config.toml` 的 MinGW 链接器路径。

```powershell
cargo xtask check --plan                  # 预览相对 HEAD 的改动及未跟踪文件涉及的检查
cargo xtask check dtnext-rules server    # 仅检查指定包或工具，也可传源码文件路径
cargo xtask build --server-only            # 只构建服务端，去掉 --server-only 构建主工作区
cargo xtask build --release               # release 工作区构建
cargo xtask run data-package --help      # 按工具目录构建并运行，后续参数交给工具
```

`check` 未指定目标时读取本地改动，合并同一工作区的 Cargo 包，分别处理独立工具、GPUI、契约一致性、验收目录和 PowerShell 语法。根 Cargo 清单、锁文件或链接配置变更会选中主工作区。参数 `--offline` 禁用 Cargo 联网。工作树含其他任务的改动时显式指定本轮目标。检查不启动客户端，按路由查手工验收步骤见[审计流程](docs/audit/workflow.md#pc-隔离回归先落检查点再人工操作)。

专项审计和发布使用 `cargo xtask audit` 和 `cargo xtask release`，需要 PowerShell。开发构建仅保留工作区代码的调试行号，需要查看局部变量时在构建前设置 `$env:CARGO_PROFILE_DEV_DEBUG = '2'`。避免无关的全仓格式化。

**本项目不新增自动化测试**（约定见 `docs/design.md` 开头）。默认只审阅本轮差异；文档、注释和格式调整不触发构建。确需确认编译时，仅对受影响 crate 做一次检查或构建，已有成功结果直接复用。

契约检查、手工请求、真实客户端回归、bench 和 WAL 重放均为专项手段，仅在用户明确要求或当前问题必须借此确定时按需选择。得到所需结论即结束，不串联整套验证，不扩展到全量或无关回归。

## 契约生成

修改端点时编辑 `contracts/` 中对应清单，并更新处理分支；`crates/dtnext-contract/src/generated.rs` 由生成器维护。

```powershell
cargo xtask contract         # 重新生成
cargo xtask contract --check  # 按需核对生成文件
cargo xtask contract --report # 按需查看覆盖情况
```

客户端类型映射来自外部反编译树；修改该映射时使用 `cargo xtask contract type-map --reference <目录>`（或设置 `ARKNIGHTS_REF`），并核对 `contracts/type-overrides.json` 中的人工覆盖。

## Subagent routing

When a task has a focused, independent coding or code exploration subtask that benefits from delegation, use a subagent with the default model configured in `config.toml`. Keep the main agent responsible for planning, integration, and final verification. Do not delegate work solely to create parallel activity. Follow any explicit user choice of agent or model instead.
