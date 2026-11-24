# 管理面与控制台约束

管理面承载服务端运维接口，控制台负责展示和操作入口。本文区分当前实现与后续约束；历史进度和验收流水见[归档](archive/common-docs-2026-11-17/gui-design.md)。

## 当前实现

- `dtnext-manage` 嵌入主进程，使用独立 OS 线程、运行时、监听地址与凭据。
- 提供健康、概览、分片、玩家与分区读取、指标、配置，以及抓包环的查询、导出与清空。
- 在玩家面板提供[官服存档导入](data/02-player-state.md#官服存档导入)。由目标分片执行，确认前预览账号和覆盖范围。
- 登录支持 Bearer 和会话 Cookie；会话、Origin、CSRF 与请求体上限由管理面处理。
- `/console` 使用内置 HTML 与原生 JS/CSS，不引入 Node 构建链或 CDN。运行概览、玩家管理和请求抓包各有独立导航入口。桌面和平板使用侧栏，手机使用底部导航。抓包页打开时自动轮询，也可暂停或手动刷新。
- 管理面读取玩家通过有界分片控制通道；读请求可能触发玩家物化、LRU 更新或迁移，并非完全无状态操作。

## 修改边界

- 游戏端口与管理端口分离；管理 token 与游戏 `dev_secret` 分离，认证值不写入公开日志。
- 管理线程不直接持有玩家状态引用，也不直接改玩家 redb、WAL 或存档字节。
- 新增运营写命令时，经分片执行并记录 WAL，同时定义恢复语义。
- 管理面使用自己的信封和错误语义，不复用游戏 `playerDataDelta`。
- 控制台复用已有管理 API，业务判定留在服务端；涉及真实玩家资产的操作需明确预览、授权和审计语义。
- 绑定或认证初始化失败应有明确日志，避免把管理面不可用误报为游戏面不可用。

## 配置与定位

| 要改什么 | 源码／配置入口 |
| --- | --- |
| 监听、只读、token、会话与 Origin | `crates/dtnext-core/src/config.rs` 的 `ManageConfig` |
| API、会话、抓包展示与控制台 | `crates/dtnext-manage/src/` |
| 连接分片读模型 | `crates/dtnext-bin/src/manage_backend.rs`；`dtnext-shard::ControlRouter` 统一 UID 路由 |
| 控制队列与玩家物化 | `crates/dtnext-shard/src/lib.rs` 的 `ControlRequest`、`handle_control` |
| 游戏请求抓包环 | `crates/dtnext-net/src/capture.rs` |

未配置管理监听时默认关闭；[开发样例](../config/dtnext.toml) 则显式启用本机监听。实际端口、token 路径和控制台开关从所用配置读取。

## 后续能力

其他运营写命令、控制面持久化、审计／幂等和桌面启动器按具体任务实现。桌面入口保持薄客户端，不复制业务逻辑或直接修改玩家存档。

日常修改遵循 [AGENTS.md](../AGENTS.md) 的按需检查方式，不把历史手工验收列表作为固定流程。
