---
name: dtnext-migration
description: 将 DoctorateNext 的既有桌面操作迁入 Windows GPUI、清理被替代的入口，或在切换入口后续接本机存档和历史活动槽。
---

# DoctorateNext 桌面迁移

从要保留的操作追踪调用链，例如从「历史活动」打开已有槽。记下原入口、选中的期次和槽，以及玩家回来时应看到的进度。旧 WinForms 行为可查相关提交，当前页面与共享脚本见[原生桌面控制台](../../../docs/gui-design.md#windows-原生桌面控制台)。

## 替换入口

沿 GPUI 页面找到现有脚本或管理 API，复用操作和回执。修改玩家状态经管理 API 交给所属分片并记录 WAL。删除旧入口前，用旧命令名、脚本名和参数查找调用方，同时更新启动分派、构建清单和使用示例。遇到带旧界面名称的数据目录，先核对它是否仍是新入口的读取路径。

## 续接已有数据

- **本机存档**　[存档槽](../../../tools/dtnext-gpui/src/save_profiles.rs)按固定 ID 保存在 `run/native-gpui/service/shared/<槽 ID>`，切换资源发布或改名都应指向原槽。内建 `normal`、`maxed` 槽首次建立时，[旧档复制脚本](../../../scripts/gpui/profile-copy.ps1)按档型查找旧发布目录。无候选时初始化，有一个时停服复制，有多个时按来源与发布 ID 显式选择。复制时保留源档及已有目标，跳过管理令牌。普通档取 `state`，满配档另取对应旧发布的账号目录。需要验证续档时，用隔离副本核对同一 UID 的一项既有进度。
- **历史活动槽**　[历史页](../../../tools/dtnext-gpui/src/features/history/mod.rs)根据入口选择默认根目录。桌面入口沿用 `run/native-gui/history`，独立入口 `pwsh -NoProfile -File scripts/start-client.ps1 -Mode History` 沿用 `run/activity-history`。需要验证续接时，从受影响的入口打开已有槽的隔离副本，核对期次和上次停留时间。涉及漫游退出时，再核对停服、恢复原连接和保留外部配置改动的行为。见[漫游历史活动](../../../docs/client-service-2026-11-16.md#漫游历史活动)。

文档或入口清理可从差异和剩余调用方核对。若需确认 GPUI 编译，在仓库根目录运行 `pwsh -NoProfile -File scripts/start-gpui.ps1 -Check`，它使用独立的 MSVC 工作区。实机核对改过的 Rust 界面时，先将同一命令的 `-Check` 换成 `-BuildOnly` 生成新程序，再从实际入口打开。日常启动器 `start-gui.vbs` 会复用已有程序。
