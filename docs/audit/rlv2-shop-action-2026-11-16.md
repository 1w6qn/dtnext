# rlv2 商店主闭环语义审计（2026-11-16）

## 结论

本次补通 BATTLE_SHOP 的消费闭环。2.7.71 客户端入口 `/rlv2/shopAction` 与
2.7.91 兼容入口 `/rlv2/buyGoods`、`/rlv2/leaveShop` 共用同一规则入口；
`/rlv2/refreshShop` 也已接线。此前契约将 `buyGoods`/`leaveShop` 标为
implemented、网络层却直接返回 404 的状态已消除。

| 路由 | 请求 | 响应 | 状态 |
| --- | --- | --- | --- |
| `/rlv2/shopAction` | `{buy:[],recycle:[],leave}` | `playerDataDelta` | 已实现 |
| `/rlv2/buyGoods` | `{select:[],leave}` | `playerDataDelta` | 已实现，适配到 shopAction |
| `/rlv2/leaveShop` | `{}` | `playerDataDelta` | 已实现，适配到 shopAction |
| `/rlv2/refreshShop` | `{}` | `playerDataDelta` | 已实现 |

## 已对齐语义

- 购买按 `select`/`buy` 中的 index 顺序处理；支付成功后 `goods[index].count`
  从 1 置 0，商品条目不删除。
- 金币不足、商品已售罄、index 不存在、没有 BATTLE_SHOP pending 时静默 no-op；
  no-op 不写 WAL。
- 招募券购买后写入 `inventory.recruit`，复用 activeRecruitTicket 的候选生成，
  ticket state=1，并在 pending 头部插入 RECRUIT，同时保留 BATTLE_SHOP。
- 藏品购买写入 `inventory.relic`；ACTIVE_TOOL 写入抓包确认的 `inventory.trap`
  单对象；r4 FRAGMENT 写入 `module.fragment.fragments` 的 f_N 槽位；
  VISION 继续走 `module.vision`。
- r4 `recycle` 从 `recycleGoods` 按 `f_*` 定位，金币入账、报价条目移除、
  `recycleCount--`；无效 index no-op。
- 离店移除 BATTLE_SHOP；非层末回 `WAIT_MOVE`，层末推进下一层并复用
  selectChoice 的入口事件规则：rogue_2 zone>=1 DICE、rogue_3 PREDICT、其余 WAIT_MOVE。
- `finishBattleReward` 复用同一层末 helper：非层末回 WAIT_MOVE，层末 2/51 官方
  DICE/PREDICT 分支不再被固定成 WAIT_MOVE。
- r2 刷新先扣 1 个 `module.dice.count`，goods 本轮不变，前插 DICE；
  `diceChoice LEAVE` 后才换货并把 `refreshCnt` 置 0。
- r3/r4 direct 刷新立即换货并把 `refreshCnt` 置 0；刷新后 `showRefresh` 保持 true。
- BATTLE_SHOP 生成补齐 r4 `recycleCount=5`、`showRefresh=true`，并按店铺 id
  将 r4 商品数补到 9/10、r3 半价店补到 9（类型分布仍是拟合）。

## 状态与 WAL

- `OP_RLV2_SHOP_ACTION=251`：payload `{buy,recycle,leave}`。
- `OP_RLV2_REFRESH_SHOP=252`：payload 空，重放使用 WAL `record.ts` 复算随机。
- 232-250 在历史版本中已被旧 rlv2 商店/任务实现占用，因此新版不重用这些号，
  避免旧 WAL 重放时把 leaveShop 等记录误解释成 shopAction。
- r2 延迟换货标记写入 `dnExt.rlv2.shopRefresh`，不下发客户端；DICE LEAVE 消费后删除。
- 重放复用同一规则函数，已售罄商品和已消耗 refreshCnt 均为幂等 no-op。

## 验证

- `cargo check -p dtnext-contract -p dtnext-rules -p dtnext-shard -p dtnext-net`
- `cargo test -p dtnext-rules --test rlv2_shop`：12 项通过，覆盖购买扣费/售罄、
  余额不足 no-op、招募券激活、回收报价、非层末/层末离店、direct 刷新、
  r2 骰子刷新及延迟换货、finishBattleReward 的普通/层末分支、
  ACTIVE_TOOL 与 r4 FRAGMENT 的发货分区。
- `cargo test -p dtnext-contract --test rlv2_shop_contract`：验证四条商店路由均为
  implemented 且绑定到正确 Handler。
- `scripts/contract.ps1 -Check` 与 `scripts/type-map.ps1 -Check` 作为生成物门禁。

## 剩余 WEAK

- EXPLORE_TOOL 的 e_N 槽位命名无官方商店样本；r4 构想 weight/value 分布仍是确定性拟合。
- r5 的 divinationkit 刷新成本、r6 gold 刷新成本只按 `shopRefreshCostId` 吞 1 次，
  缺少对应官方抓包。
- 商品类型分布、r2 0.4/1.5 折扣触发、r3/r4 半价店触发仍为抓包拟合。
- 商店打劫仍未实现；银行存取与 traderReturn 已在
  `docs/audit/rlv2-bank-trader-2026-11-16.md` 中单独接续。
