---
name: dtnext-migration
description: Migrate DoctorateNext desktop features and retire superseded implementations. Use for GPUI parity, legacy code removal, and local Windows cutover checks; not for unrelated game mechanic changes.
---

# DoctorateNext 迁移与清理

- 在 `D:/develop/DoctorateNext` 工作。构建、缓存、日志、临时目录和测试副本保持在 D 盘。不写 C 盘、不推送或部署，除非用户另行要求。按功能分批提交，不纳入他人的改动。
- 迁移以旧入口的实际操作能力为清单，复用业务脚本/API，不复刻旧 UI。桌面入口和验收条件维护在 [GUI 约定](../../../docs/gui-design.md)。旧 UI 有两个入口：`start-gui.cmd` 和 `start-history.cmd`。默认迁齐并通过 Windows 回归再切换入口；若用户明确要求先移除旧界面，单独提交切换、保留数据，并记录仍未验收的实机路径。
- 历史活动从旧桌面与独立入口分别读取旧默认槽。验收不能只开空档：用隔离副本检查已有槽和普通/满配档，核对选中发布、UID 与已有值在停服重启后仍一致，验证历史模式退出后还原连接。不要把真实安装或当前用户存档当测试夹具。
- 清理前查两种引用：直接调用，以及按约定发现的入口（Cargo 功能、构建/打包、Lua manifest、路由和脚本）。删除已替代且没有必要调用方的实现及其说明。仅仅叫 legacy 不是删除依据；读旧存档、WAL 或目标客户端协议所需的兼容要按实际输入验证。
- 战斗验收只用原生客户端或离线原生 Worker。缺同版本资源、Worker 未运行或预算耗尽应单独报告，不用自写模拟替代，也不把没找到方案说成无解。
