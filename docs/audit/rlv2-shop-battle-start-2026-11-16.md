# rlv2 /shopBattleStart 语义审计（2026-11-16）

## 结论

`/rlv2/shopBattleStart` 已从 `implemented:false` 接通为完整 delta 路由。实现按
2023-07-19 官服响应样本还原商店打劫的开战状态机：在 pending 队首插入
`BATTLE { state: 0, addExcludeList }`，保留原 `BATTLE_SHOP`，并把商店冻结为
战后零价拾取状态。判定 **WEAK**：核心 wire/状态转换有官方样本，但缺少一条连续的
`shopBattleStart → battleFinish → chooseBattleReward → finishBattleReward → 零价购买`
抓包，`addExcludeList` 的客户端消费方也未在 2.7.71 C# 中找到。

## Wire 与权威依据

| 项 | 结论 | 依据 |
| --- | --- | --- |
| 路由 | `POST /rlv2/shopBattleStart` | `Torappu.Network/ServiceCode.cs` |
| 请求 | `RoguelikeShopBattleRequest`，空对象 `{}` | `Torappu/RoguelikeShopBattleRequest.cs` |
| 响应 | `RoguelikeShopBattleResponse : PlayerDeltaResponse`，仅 `playerDataDelta` | `Torappu/RoguelikeShopBattleResponse.cs`；官方样本顶层无 `battleId/items/result` |
| BATTLE | `state=0`，只带 `addExcludeList` | `reference/tmp/rlv2_shopBattleStart.json` |
| pending 顺序 | 新 BATTLE 前插，旧 BATTLE_SHOP 原位保留 | 样本 `e_55` 在 `e_50` 前 |
| `addExcludeList` | 当前 goods 的全部 `itemId`，含 `count=0`，保持货架顺序 | 样本六件商品与六项排除列表逐项一致 |
| 商店冻结 | 商品价格清零、`canBattle/hasBoss=false`、`refreshCnt=0`、银行关闭 | 样本；`ro2_ev_4/5` 描述“胜利后可洗劫坎诺特商店” |
| 关卡 | rogue_2 zone1-3 用 `ro2_ev_4`，zone4+ 用 `ro2_ev_5` | zone3 样本节点 `stage=ro2_ev_4`；内容包两关描述及 PRTS 死箱/活木分层 |

## 实现落点

- 规则：`crates/dtnext-rules/src/rlv2.rs:2367` `shop_battle_start`。
- 商店战未结算门禁：`crates/dtnext-rules/src/rlv2.rs:1743`，由
  `shopAction`、`refreshShop`、`bankPut`、`bankWithdraw` 共用；存在
  `BATTLE`/`BATTLE_REWARD` 时静默 no-op，防止提前零价拿货。
- 战后回到商店：`finish_battle_reward` 移除奖励后若仍剩 `BATTLE_SHOP`，state
  保持 `PENDING` 而不是错误进入 `WAIT_MOVE`。
- 商店关卡由 [map.rs](../../crates/dtnext-rules/src/rlv2/map.rs) 的 `shop_stages` 和 `shop_stage` 分配。国服内容包 `690cf020` 中水月、萨米、萨卡兹、界园按第 4 层切换关卡。四主题胜利后原店保留免费货架，本局后续普通商店按 `run.wonStages` 关闭服务。
- shard：`Rlv2ShopBattleStart`、WAL `op=256`、worker 与 replay 分支
  （`crates/dtnext-shard/src/lib.rs:14212`、`:15129`；常量在
  `crates/dtnext-shard/src/persist.rs:1277`）。
- net：`Handler::Rlv2ShopBattleStart`（`crates/dtnext-net/src/server.rs:5728`）。
- 契约：`contracts/endpoints.json` 新增端点；`type-overrides.json` 固定
  `RoguelikeShopBattleRequest/Response + delta`；生成物
  `rlv2_shop_battle_start_body` 只包 `playerDataDelta`。

## 状态转换

成功请求必须同时满足：

1. 当前有进行中对局且 `player.state="PENDING"`；
2. pending 中存在 `BATTLE_SHOP`，且不存在已有 `BATTLE`/`BATTLE_REWARD`；
3. `battleShop.canBattle=true`；
4. cursor 对应节点是 `BATTLE_SHOP`/旧 `SHOP` 且已有非空 `stage`。

成功后的规则层写入：

- `goods[*].count/origCost/priceId` 保留；
- `goods[*].priceCount=0`、`_retainDiscount=0`、`displayPriceChg=false`；
- `canBattle=false`、`hasBoss=false`、`refreshCnt=0`、`showRefresh=true`；
- `bank.open=false`、`bank.canPut=false`，`canWithdraw` 等其它字段按原状态保留；
- `dnExt.rlv2.battle={battleId,stage,zone,position,node,ts}`，供后续
  `battleFinish` 使用；
- cursor/trace 不变，player 仍为 `PENDING`。

无商店、`canBattle=false`、节点不是商店、无 stage、状态不符或重复调用均返回
`Ok(false)`，不写 WAL、不改 eventSeq/pending/dnExt。

## 验证

- `cargo test -p dtnext-rules --test rlv2_shop --test rlv2_map_shop_stage`
  ：22/22 + 1/1 通过。
- `cargo test -p dtnext-contract --test rlv2_shop_contract`：1/1 通过。
- `cargo check -p dtnext-shard -p dtnext-net --all-targets`：通过。
- `scripts/contract.ps1 -Check`：335 endpoints / 348 service codes / 328 covered。
- `scripts/type-map.ps1 -Check`：348 paths / 45 manual overrides / up to date。

## 剩余 WEAK

1. 唯一官方样本没有对应 request 抓包；请求空体由客户端类确定。
2. `addExcludeList` 的消费方与精确奖励池语义未知，本实现只忠实保存。
3. 缺少商店战胜利后的连续官方样本；当前沿用通用 `battleFinish`/奖励链，商店战
   是否跳过普通 BATTLE_REWARD 仍需实测。
4. 地图生成、揭雾或节点刷新时补齐商店关卡。已有地图缺少 `stage` 时，开战入口仍不受理。
