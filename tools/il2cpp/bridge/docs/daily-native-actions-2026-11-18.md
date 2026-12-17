# 日常原生命令（任务奖励、邮件与签到）

日期：2026-11-18。对应客户端反编译快照 2.7.71。两项都只调用原生入口，不截图、不识别像素、
不模拟坐标点击。

玩家 MCP 不直接提交这些命令。使用 `task_catalog` → `task_propose`，再回游戏工具箱 → 日常 → 任务队列核对并确认。批量删除邮件不在目录内。

## `mission_claim`

本地 automation 命令：`mission_claim`
参数：`kind` = `daily`｜`weekly`｜`main`

调用链：

```text
CS.Torappu.UI.Mission.MissionState.SendAutoConfirmMissionsRequest(
    CS.Torappu.MissionType.DAILY | WEEKLY | MAIN)
```

`DailyMissionConfirmAllTask.ApplyAllReward()` 与 `MainMissionConfirmAllTask.ApplyAllReward()`
最终也走这个静态方法。因此命令不要求任务界面打开，也不依赖某个按钮是否可见；
它只提交原生请求，奖励到账以服务端响应和客户端刷新为准。

返回：`{accepted=true, kind, note}`。原生方法缺失时明确报错；不自动重试，也不在失败后
改写本地任务状态。

## `mail_action`

本地 automation 命令：`mail_action`
参数：`action` = `receive_all`｜`remove_all`

前置条件：邮件界面（`Torappu.UI.Home.HomeMailState`）已打开且处于活动状态。
命令查找活动中的状态对象，调用：

- `receive_all` → `EventOnReceiveAllClick()`：领取全部可领取邮件；
- `remove_all` → `EventOnRemoveAllClick()`：删除全部已领取邮件。

两个原生方法内部有 `FastActionDetector.IsFastAction()` 快速点击保护；如果刚刚打开界面就调用，
客户端可能忽略本次操作。命令返回 `accepted=true` 只表示已调用入口，不保证请求已发出；
请在游戏内或再次读取邮件状态核实。

返回：`{accepted=true, action, note}`。邮件界面未打开、状态对象不活动或原生入口缺失时明确失败。

## `checkin_claim`

本地 automation 命令：`checkin_claim`
前置条件：签到界面（`Torappu.UI.Home.HomeCheckInState`）已打开且处于活动状态。

客户端只在 `HomeCheckInState` 内提供私有的 `_SendCheckInRequest()`，本次通过
`privateAccess` 让该实例方法可调用；若 xLua 没有生成直接入口，则用 `BindingFlags` 反射
查找同名方法并 `Invoke`。两条路径都只调用客户端已有方法，不自行构造请求体，
也不依赖签到按钮的坐标。

返回：`{accepted=true, note}`。签到界面未打开、状态对象不活动或私有入口不可用时明确失败。

**风险**：这是本轮唯一使用私有方法的入口。客户端版本更新可能改名、移除或改变前置条件；
失败时不会降级为反射构造网络请求。首次使用应在测试账号上确认奖励到账且不重复扣减。
「每日签到」按钮与账户页的签到状态使用同一数据源。

## 边界

- 不打开邮件/任务界面，不跨界面导航，不滚动列表，不选择单封邮件。
- 不实现信用商店、访问好友、基建换班；这些仍需要各自的导航和状态模型。
- 不自动轮询领取；每次命令只提交一次。
- 本轮未启动真实客户端，以上调用链来自 2.7.71 反编译；首次使用应在测试账号上确认
  奖励/邮件变化，并观察服务端对应的正常请求。
