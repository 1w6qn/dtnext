# 账户总览（player_state）

日期：2026-11-18。对应客户端反编译快照 2.7.71。只读，不发送网络请求，不修改玩家数据。

## 数据来源

客户端 `Torappu.PlayerData : Singleton<PlayerData>` 持有 `PlayerDataModel`：

- `status`：昵称、服务器、等级、经验、理智/上限、龙门币、合成玉、招聘许可、社交点。
- `inventory: Dictionary<string, int>`：仓库物品 ID → 数量。
- `troop`：当前干员数、编队数、干员上限。
- `recruit.normal.slots`：公招槽位（LOCK / IDLE / BUSY / FAST_FINISH）。
- `building.roomSlots`：基建房间数。
- `checkIn.canCheckIn`：今日是否可签到。

命令通过 xLua 读取这些公开字段，不依赖截图或元数据偏移；`PlayerData` 尚未初始化时明确返回错误。

`alert_state` 是同一数据源的轻量只读命令，只返回理智是否已满、是否可签到和公招槽位计数，
供首页「提醒」行每秒刷新；它不扫描仓库。

## 命令

MCP 工具／automation 命令：`player_state`

参数：

| 参数 | 默认 | 范围 | 说明 |
| --- | --- | --- | --- |
| `limit` | 8 | 0～24 | 返回仓库中数量最多的前 N 种物品；0 只返回汇总 |

返回：

```json
{
  "available": true,
  "status": {"nickName":"...","serverName":"...","level":120,"exp":0,"ap":106,"maxAp":210,
    "gold":5227049,"diamondShard":4150,"diamond":24,"recruitLicense":373,
    "gachaTicket":12,"tenGachaTicket":1,"instantFinishTicket":5,"practiceTicket":30,
    "hggShard":120,"lggShard":800,"classicShard":60,"socialPoint":58},
  "inventory": {"unique":123,"total":45678,"top":[{"id":"4001","name":"龙门币","count":5227049}]},
  "troop": {"characters":250,"squads":4,"capacity":300,"sixStars":42},
  "recruit": {"slots":4,"locked":0,"idle":2,"busy":1,"ready":1},
  "building": {"rooms":9,"assigned":18,"manufacture":4,"trading":2,"power":2,"dorm":1},
  "skins": {"count":120},
  "dungeon": {"stages":800,"passed":650,"completed":600},
  "checkIn": {"canCheckIn":true,"rewardIndex":3}
}
```

## F8 面板

侧栏「首页」分类新增「账户总览」：

- 左列：博士昵称/服务器、等级/经验、理智、龙门币、合成玉、至纯源石、招聘许可/加急、
  寻访凭证/十连、采购凭证、社交点/演习券、签到状态。
- 右列：仓库种类/总件数、干员/上限/六星数、编队/皮肤、基建房间/驻员与制造/贸易/发电/宿舍、
  关卡通关/三星/记录、公招槽位状态、数量最多的前 8 种物品。
- `刷新账户状态` 立即重读；`复制账户摘要` 把当前两列文本写入剪贴板。
- 页面每 2 秒刷新一次；离开页面停止查询。进入时若 `PlayerData` 未就绪，显示原因和等待主界面的提示。
- 首页导航中的账户入口保持「首页」分类选中，不跳去系统分类。

## 限制

- 数值是客户端内存快照，可能与服务端最新响应存在短暂延迟；只用于本地查看，不作为结算依据。
- 仓库最多扫描 4096 条记录；超过时 `unique/total` 只覆盖已扫描部分，`top` 只对已扫描且数量大于 0 的物品排序。正常存档远低于该上限。
- 物品名优先调用 `Torappu.UI.ItemUtil.GetItemName`；接口不可用时回退显示物品 ID。
- 不提供购物、基建排班等写操作。签到由 `checkin_claim` 单独处理：只在签到界面打开时调用私有
  `_SendCheckInRequest()`，失败不降级为反射构造请求；详见[日常原生命令](daily-native-actions-2026-11-18.md)。
- 本轮未在真实客户端打开账户页，字段名与可见性来自 2.7.71 反编译；需在 2.7.91 客户端核对昵称、理智、仓库数量和签到状态。
