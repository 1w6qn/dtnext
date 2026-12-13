# rlv2 银行与交易者返回审计（2026-11-16）

## 结论

银行操作属于商店事件，驮兽离队确认属于萨卡兹进层后的展示交互。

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
- 按内容包 `690cf020` 的 `BankRewards[].unlockGoldCnt` 解锁。傀影和[水月](https://prts.wiki/w/水月与深蓝之树)各档，以及萨米、萨卡兹、黑流的投资藏品使用历史最高余额 `record`，其余使用累计投资 `totalPut`（含界园的坎诺特印记）。
  - `reward[rewardId]=1`
  - `UNLOCK_WITHDRAW` 更新当前商店 `bank.canWithdraw`
  - `UNLOCK_SHOP_BATTLE` 更新当前商店 `canBattle`
  - `UNLOCK_ITEM` 从 desc 的【名称】匹配 Items，解锁局外收藏记录，保留已取得状态，不向当前对局发放藏品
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
  - 按 `count` 一换一，单次范围为 1 至 `GameConst.BankDrawCount`（690cf020 为 8），越界不扣钥匙。抓包 `count=8` 对应 gold `+8`、银行余额 `-8`、
    `bank.withdraw=8`、`bank.cost=8`。
  - 单次 exchange 请求消耗 1 个 `gameConst.bankCostId`（r2 为
    `inventory.consumable.rogue_2_key`），抓包 key `4→3`；不是按提取单位逐个消耗。
- `withdraw >= withdrawLimit` 后官方仍保持 `canWithdraw=true`，是否禁用由客户端按
  `withdraw/withdrawLimit` 判断；服务端不主动改 false。
- 不修改 `status.bankPut`；抓包 r4 始终为 0。
- `MONTH_TEAM` 模式 no-op。

## 交易者返回

2026-12-13 复核。本机 PC 元数据（SHA-256 前缀 `b441c2bcee7b8fd3`）的 138 个 `UIPushMsgPath` 值中，只有 `rlv2TraderReturn` 未出现在 `stringLiteral` 表。`RL04TraderReturnDialogPlugin` 提供 `_CheckTraderReturnFlag`、`_GetTraderRewardList` 和 `_ShowTraderReturnDialog`。`PlayerStatus.traderReturn` 和 `zoneReward` 同属 `current.player`，两者字段类型索引均为 10137，`status` 是另一个字段。据此走玩家状态展示，不另发同名推送。静态证据无法排除 Lua 或热更新另有处理。

- [牧驮人的摇铃（PRTS r434553）](https://prts.wiki/index.php?title=牧驮人的摇铃&oldid=434553) 记载了第五层离队和途中死亡两种结果。本地内容包 `690cf020` 和 `7b477ef3` 的 `rogue_4_relic_explore_5` 配置了带 `trader_return` 的 `zone_into_reward` 和 `zone_into_cost`。持有未使用的摇铃进入 `zone_5` 时保留藏品并标为已使用，按表发放构想、集会、熔炉各一份。
- [进层规则](../../crates/dtnext-rules/src/rlv2/sarkaz/relics.rs) 将入包实例写入 `player.traderReturn.FRAGMENT`，仅这些实例跳过通用思绪提示。[/rlv2/confirmTraderReturn](../../crates/dtnext-rules/src/rlv2/trader.rs) 只删除展示字段，保留其他待处理事件与行动状态。重复确认不发奖。
- 驮兽途中死亡按角色表的 `trap_764_skzshp` 和同主题 SIMPLE 事件格式判断。有效结算中 `SIMPLE,trap_764_skzshp,killed` 计数为正时移除仍在生效的摇铃。死亡事件键、入包与展示的先后、`FRAGMENT` 分组和清除方式均缺同分支官服样本，尚未实机验证。

## 持久化

进层奖励、藏品状态和确认操作由分片提交实际状态差异。恢复时不重复发奖或生成提示。

## 原银行实现验证（2026-11-16）

- `cargo test -p dtnext-rules --test rlv2_shop`：17 项通过，新增覆盖
  bankPut 门槛解锁、r4 fee_add 费率序列、r2 exchange 一换一与钥匙消耗、
  withdrawLimit 边界。原交易者返回分支已替换，旧验证不覆盖当前逻辑。
- `cargo test -p dtnext-contract --test rlv2_shop_contract`：7 条商店族路由
  implemented 且绑定正确 Handler。
- `scripts/contract.ps1 -Check`、`scripts/type-map.ps1 -Check` 通过。

## 剩余 WEAK

- `bankPut` 的 `ADD_SHOP_POS` 只写解锁状态，未在同一响应内追加商品位。
- `UNLOCK_ITEM` 依赖 desc 中文名匹配，缺更稳定 rewardId→itemId 映射。
- r1 取款的指数费率来自参考实现与机制文档，未有本仓官方抓包。
- type-map 已补 manual override：三条路径均映射到客户端 Bank/Trader 请求响应类，
  response envelope 为 delta。
