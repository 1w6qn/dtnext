# rlv2 银行与交易者返回审计（2026-11-16）

## 结论

本轮接通 BATTLE_SHOP 内三条可选交互：

| 路由 | 请求 | 响应 | 状态 |
| --- | --- | --- | --- |
| `/rlv2/bankPut` | `{}` | `playerDataDelta` | 已实现（WEAK） |
| `/rlv2/bankWithdraw` | `{}` / 旧版 `{count}` | `playerDataDelta` | 已实现（WEAK） |
| `/rlv2/confirmTraderReturn` | `{}` | `playerDataDelta` | 已实现（WEAK，无抓包） |

## 银行投入

- 需要 BATTLE_SHOP pending 且 `bank.open/canPut=true`；`MONTH_TEAM` 模式 no-op。
- 每次投入扣 1 源石锭；`status.bankPut+1`。
- `outer.<theme>.bank`：
  - `current+1`
  - `totalPut+1`
  - `record=max(record,current)`
  - `show=true`
- 按内容包 `BankRewards[].unlockGoldCnt` 与历史累计 `totalPut` 解锁：
  - `reward[rewardId]=1`
  - `UNLOCK_WITHDRAW` 更新当前商店 `bank.canWithdraw`
  - `UNLOCK_SHOP_BATTLE` 更新当前商店 `canBattle`
  - `UNLOCK_ITEM` 从 desc 的【名称】匹配 Items 并发放藏品
  - `ADD_SHOP_POS` 通过 reward key 供后续商店生成追加货位
- 抓包 r3：gold `2→1→0`、`status.bankPut 1→2→3`、outer `current/totalPut/record`
  同步 `39→40→41`；`bank_reward_1` 在累计 25 时写入。

## 银行取款

- `fee_add` 主题（r4 等）：
  - 每次请求默认取 1 锭；旧版 `count` 可请求多次。
  - 每次扣除当前费率对应的银行余额并增加 1 源石锭。
  - r4 抓包费率序列 `1,2,3,4,5,6,7,7...`；`bank.cost` 写下一次费用。
  - 当前商店 `bank.withdraw` 累计取款次数，`withdrawLimit` 到达后 `canWithdraw=false`。
- `exchange` 主题（r2）：
  - 按 `count` 一换一；抓包 `count=8` 对应 gold `+8`、银行余额 `-8`、
    `bank.withdraw=8`、`bank.cost=8`。
  - 单次 exchange 请求消耗 1 个 `gameConst.bankCostId`（r2 为
    `inventory.consumable.rogue_2_key`），抓包 key `4→3`；不是按提取单位逐个消耗。
- `withdraw >= withdrawLimit` 后官方仍保持 `canWithdraw=true`，是否禁用由客户端按
  `withdraw/withdrawLimit` 判断；服务端不主动改 false。
- 不修改 `status.bankPut`；抓包 r4 始终为 0。
- `MONTH_TEAM` 模式 no-op。

## 交易者返回

- `player.status.traderReturn` 是 `dict<string, List<ZoneRewardItem>>`；实现会展开
  每个 key 下的列表，并兼容旧的单对象形状。
- 每项按 `{id,count}` 走统一奖励分发表。
- 确认后把 `status.traderReturn` 置 null（当前 state delta 层没有 deleted 投影，
  空对象无法清除客户端已有 key），玩家状态回 `WAIT_MOVE`。
- 当前没有官方抓包；`leaveShop` 也尚未生成 traderReturn，因此该路由目前是
  可消费但暂无生产者的兼容闭环。

## WAL

- `OP_RLV2_BANK_PUT=253`，payload 空。
- `OP_RLV2_BANK_WITHDRAW=254`，payload `{count}`。
- `OP_RLV2_CONFIRM_TRADER_RETURN=255`，payload 空。
- 重放复用规则函数；余额不足、达到上限、重复确认均为幂等 no-op。

## 验证

- `cargo test -p dtnext-rules --test rlv2_shop`：17 项通过，新增覆盖
  bankPut 门槛解锁、r4 fee_add 费率序列、r2 exchange 一换一与钥匙消耗、
  withdrawLimit 边界、traderReturn 列表发奖清理。
- `cargo test -p dtnext-contract --test rlv2_shop_contract`：7 条商店族路由
  implemented 且绑定正确 Handler。
- `scripts/contract.ps1 -Check`、`scripts/type-map.ps1 -Check` 通过。

## 剩余 WEAK

- `bankPut` 的 `ADD_SHOP_POS` 只写解锁状态，未在同一响应内追加商品位。
- `UNLOCK_ITEM` 依赖 desc 中文名匹配，缺更稳定 rewardId→itemId 映射。
- r1 取款的指数费率来自参考实现与机制文档，未有本仓官方抓包。
- traderReturn 的礼物池、pending 交互和推送字段未取证。
- state delta 层尚无通用 deleted 投影；traderReturn 用 null 清提示，逐字节 deleted
  形状仍需后续扩展。
- type-map 已补 manual override：三条路径均映射到客户端 Bank/Trader 请求响应类，
  response envelope 为 delta。
