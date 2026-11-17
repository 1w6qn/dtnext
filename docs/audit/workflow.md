# 按需审计与客户端联调

仅在用户要求审计、联调，或当前问题必须运行才能确定时使用。默认检查方式和自动提交约定见 [AGENTS.md](../../AGENTS.md)，本页不增加固定验收清单。

## 最短执行流程

1. 定位目标契约、实现和最近报告，复用已有事实；只展开仍不确定的部分。
2. 集中处理同批相关修改。需要确认编译时只检查或构建受影响部分一次；契约变更才生成相关产物。
3. 确需运行时，选择能回答当前问题的最少请求或一次操作。实机、bench、WAL 重放各自按需使用，取得结论即停止，不默认串联、逐路由或全域回归。
4. 清理本轮临时代码，保留共用工具。按任务需要更新结论，提交本轮改动并简要回报。

恢复问题才针对对应恢复机制取证；普通玩家写操作不自动触发重放、检查点和多次重启。已有可用产物及证据直接复用。

## 需要操作时复用工具

| 工作 | 共用模块与入口 |
| --- | --- |
| 本地 HTTP、游戏／管理认证 | `scripts/lib/ClientAudit.psm1`：`New-ClientAuditSession`、`Invoke-ClientAuditRequest`、`Close-ClientAuditSession` |
| 桥、Lua、所属服务停服 | `scripts/lib/ClientRuntimeAudit.psm1`：`Invoke-ClientBridge`、`Invoke-ClientAuditLua`、`Stop-ClientAuditServer` |
| 原生业务回调 | `scripts/lib/ClientNativeAudit.psm1`：`New-ClientNativeAudit`、`Invoke-ClientNativeAuditRequest`、`Close-ClientNativeAudit` |

同一批请求放在同一 PowerShell 进程中，保留连接和登录会话；Game 与 Admin 凭据分离。结果按契约解释，不以 HTTP 200 代替业务结果。

```powershell
Import-Module ./scripts/lib/ClientAudit.psm1
$session = New-ClientAuditSession -LaunchPath ./run/client-service/launch.state.json
try {
    Invoke-ClientAuditRequest -SessionId $session -Plane Game -Path /general/v1/server_time -Method GET -NoAuth
} finally {
    Close-ClientAuditSession -SessionId $session
}
```

## 续跑与共享环境

- 请求可能已扣费、发奖或生效时，先读回对应状态，不整批重发。原生调用沿用已有 CaseId 读回结果，避免重发；结束时还原 callback。
- 原生回调在可操作的主页／同步就绪状态使用；优先结构化状态，视觉问题才截图。
- 仅操作本轮确认归属的进程与端口；共享环境有占用时改用隔离端口。运行前核对路径、配置和所属状态，结束后恢复本轮改过的连接。
- 中断续跑只记录必要的请求标识、当前状态及证据位置；凭据留在内存，输出前脱敏。

这些模块提供手工操作原语，不枚举或判定用例；保持可复用，任务结束后保留。旧完整流程与性能实验见[归档](../archive/common-docs-2026-11-17/audit/workflow.md)。
