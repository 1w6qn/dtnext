---
name: dtnext-migration
description: 用于 DoctorateNext 的 Windows GPUI 桌面功能迁移、替代入口清理，以及切换桌面入口后旧存档和历史活动槽的续接验证。
---

# DoctorateNext 桌面迁移

先定位用户要保留的操作，例如从「历史活动」打开已有槽。记下它从哪个入口进入、使用哪个发布与存档、结束时用户应看到什么。旧 WinForms 界面已经移除。需要还原旧行为时查相关提交和仍在使用的共享脚本；当前功能边界见[原生桌面控制台](../../../docs/gui-design.md#windows-原生桌面控制台)。

## 接入现有入口

- 日常入口是 `start-gui.vbs`，无控制台启动 GPUI；开发参数和构建日志仍使用 `start-gui.cmd`。独立历史入口是 `pwsh -NoProfile -File scripts/start-client.ps1 -Mode History`。两者共用历史页面，入口决定默认槽目录。
- 在 `tools/dtnext-gpui/src/pages/` 找对应页面，沿页面操作查到 `scripts/gpui/`、共享启动脚本或管理 API。复用已有操作及回执；后台任务接入 `tools/dtnext-gpui/src/tasks.rs`，让用户切页后仍能查看结果。玩家写入沿管理接口进入分片与 WAL。
- 删除替代实现前，按原命令、脚本名或参数查直接调用、启动脚本分派、构建清单和文档示例。将仍在使用的入口接到新路径，同时移除只供旧路径使用的代码、依赖和说明。旧界面的名字也可能是现存数据目录名，先核对调用方再改路径。

## 涉及存档时

- **普通档与满配档**按发布 ID 和 `normal` / `maxed` 分开。沿用 [profile-copy.ps1](../../../scripts/gpui/profile-copy.ps1) 显式复制旧桌面档：停服后保留源目录，仅在对应 GPUI 目标目录尚不存在时复制 `state`、`accounts`，跳过管理令牌。需要验证续档时，在隔离副本中重启对应发布和档型，核对同一 UID 的既有值。
- **历史活动槽**由 [history.rs](../../../tools/dtnext-gpui/src/pages/history.rs) 选择默认根目录。桌面侧栏沿用 `run/native-gui/history`，独立历史入口沿用 `run/activity-history`。修改槽选择时，从受影响入口打开已有槽的隔离副本，核对期次和续接时间。修改实际漫游退出流程时，核对停服、恢复原连接以及保留外部配置改动的行为。参数和资源要求见[漫游历史活动](../../../docs/client-service-2026-11-16.md#漫游历史活动)。

## 选择验证方式

文档或入口清理通常只需核对差异及调用方。GPUI 使用独立 MSVC 工作区，需确认编译时从仓库根目录运行 `pwsh -NoProfile -File scripts/start-gpui.ps1 -Check`，使用本地依赖缓存时可加 `-Offline`。主工作区的 MinGW 构建只覆盖服务端等成员。只有用户要求或结论依赖实机行为时，才运行相关客户端操作；交付时区分已完成的离线预检与实际进出客户端的结果。
