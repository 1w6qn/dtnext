# 官服存档全分区对拍：首同步偏差定位与修正（切片 152）

> 方法：把用户授权的 checkin 云端账号抓到的官服存档作为 `seed_save` 导入，`frozen_time` 设为抓档时刻，跑一次 `/account/syncData`，再与官服文件逐分区深度对比。
> 目的：把「本仓首同步是否忠实还原官服存档」从抽查升级为全量验证，并用差异反查实现缺陷。

## 一、物料与方法

| 项 | 值 |
| --- | --- |
| 官服存档 | `tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`（971,594B、60 分区、medal 1204 枚 / 48 枚 `fts>0`） |
| 抓取时刻 | `2026-11-11T17:52:58Z`（`frozen_time=1794419578`） |
| 账号 | zhu1w6qn / uid 230847132（用户授权，m53008） |
| 内容包 | `data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793` |
| 对拍脚本 | `tmp/s152/probe.mjs`（全分区 diff → `tmp/s152/diff-report.json`）、`tmp/s152/verify.mjs`、`tmp/s152/verify-tower.mjs` |

关键工程细节（踩过的坑）：

- **配置必须用 `--config` 传**：`dtnext-bin` 不会自动读 cwd 的 `dtnext.toml`，漏传会静默用默认值（`shards=32`、`auth_mode=Single`），探针表现为连不上/鉴权失败。
- `seed_save` 必须是裸 user 对象（存档顶层是 `inventory/dexNav/...`，无 `.user` 包裹）。
- `package` 与 `log_dir` 用绝对路径；`snapshot_interval_ms=0` 便于 kill -9 后只靠 WAL 复现。
- release exe 的 sha 每次链接都变（GNU ld 写 PE 时间戳），不要拿 sha 当源码指纹，用 size + mtime + 探针结果。

## 二、结果：55 → 4

修复前（HEAD 9c422a8）：60 个分区里 5 个有差异、共 55 条路径。

| 分区 | 差异条数 | 性质 |
| --- | --- | --- |
| shop | 47 | **实现缺陷**：`HS.info` 31 条被首同步清空 |
| tower | 4 | **实现缺陷**：`outer.squad=[]` 预建、`period.items` 预置 60/24、`period.cur` 少 1 |
| medal | 1 | 时间驱动（`medal_player_joingame_08`，JoinGameDays） |
| pushFlags | 1 | 时间驱动（`status` 刷新时刻差 8 秒） |
| status | 2 | 时间驱动（`lastRefreshTs` / `lastOnlineTs`） |

其余 **55 个分区逐字节一致**——包含 mission（全部任务/成就）、building、troop、inventory、rlv2、sandboxPerm 等。这既验证了这些域的既有实现，也把问题精确压到两处可以逐条根因分析的差异上。

修复后：**总差异 4 条，全部是纯时间驱动**；shop 与 tower 分区首同步与官服逐字节一致，二次同步完全幂等。

## 三、根因 A：商店首同步洗掉购买记录

### 3.1 现象

`refresh_monthly_shop` 在存档没有 `dnExt.shop.lsResetMonth` 时，会从 `shop.LS.curShopId` 反推「存档月份」：`N=(year-2019)*12+month-4`。官服档 `lggShdShopnumber90` ⇒ 2026-10；而当前时刻是 2026-11 ⇒ 判「跨月」⇒ 清 `shop.HS.info`（31 条）与 `progressInfo`。`tmp/s152/verify.mjs` 的 E 用例同时证明真实档（无 `dnExt`）首同步会丢 LS 14 / HS 34 / ES 22 / CLASSIC 8 条记录中的可清部分。

### 3.2 证据：编号不是存档月份

| 证据 | 内容 |
| --- | --- |
| 官方 `getLowGoodList` 抓包（2026-11-08） | `groups=lggShdShopnumber91_Group_1..3`、`shopEndTime=1796068799`（2026-12-01 03:59:59+08）、37 件 `LS_lggShdShopnumber91_*` ⇒ 2026-11 当期=91 |
| 官服存档（2026-11-11） | `LS.curShopId=lggShdShopnumber90` ⇒ 账号 11-01 后没打开过资质凭证区，属**落后一期** |
| 真实档（`lastRefreshTs=2025-10`） | `curShopId=69` ⇒ 公式给 2025-01，比存档时间早 9 个月 ⇒ 编号更不能反推月份 |
| 参考实现 | `DoctoratePy/server/shop.py:216-320`：服务端在列表请求时按当前时间算编号，发现不同则写 `curShopId/curGroupId`、清 `info` 并返回 delta |

结论：`syncData`/登录**不推进**编号，编号在列表请求时生成；因此「首见存档」没有可信的「上次重置月份」。

### 3.3 修法

1. 删除 `ls_shop_month` 反推函数；首见存档一律只写 `dnExt.shop.lsResetMonth=当月`、**不清档**（player-safe：最多少刷新一次限购）。
2. 轮转从 `syncData`（live + WAL 重放）移到 `shop_list`（Low/High/Classic/Extra）与 `buy_store_good`；`syncData` 保持只读（与官服行为一致）。
3. 重置范围改「商品粒度」：HS/CLASSIC **不整块清数组**——官服档 HS.info 31 = 30 条 `count=0` 常驻皮肤结构项（`HS_31xxx`，`goodEndTime=-1`）+ `HS_2086 count=1`；CLASSIC.info 30 条 `KS_6xxx` 皮肤；官方新号模板 `defaultSyncData.json` 就带 HS/CLASSIC 各 29 条 count=0，说明这些是客户端结构项而非购买记录。改为只把 `progressInfo` 中「key 数字后缀 = 当月商品编号」（`12*(year-2019)-5+month`，2026-11=90，官方抓包 `HS_3091.progressGoodId=AAA90`）的条目归零，旧月 key（`AAA17/AAA39/AAA55/OLD1..4`）保留；LS 仍清 `info`；ES 仍只清 `ES_xShdShopMonth*`。
4. 信用商店同一类问题：首见存档按 `shop.SOCIAL.curShopId=SOCIALYYYYMMDD`（可信当日锚点）判同日，同日只补 `dnExt.shop.socialDay`、不清 `SOCIAL.info`（官服档 3 条当日记录保留）。

### 3.4 证据文档

完整证据链、编号公式的三个锚点、各分区官方档现状、LS 列表当期化建议见 [shop-monthly-rotation-notes.md](docs/research/shop-monthly-rotation-notes.md)（144 行，含 7 条未验证风险）。

## 四、根因 B：tower 奖励周期语义

### 4.1 官方结构

`tower.season.period = {termTs, items, cur, len}`：

- `termTs`：当前奖励周期结束时刻（含）= 下一个「16 日 04:00(+08)」边界 − 1；
- `items`：`token → 本周期已入库累计数`（稀疏，缺键=0；`mod_update_token_1` 上限 60、`_2` 上限 24），只在结算（`settleGame`）与代理指挥扫荡（`sweepGame`）时累加，周期刷新清空；周期清理记录（`layerReward`）不计入；
- `cur`：当前奖励周期在派驻周期内的 **0 基**下标（0..3），赛季中=已开放周期数−1；
- `len`：固定 4。

### 4.2 与本仓旧实现的三处差异

| 项 | 官服 | 本仓旧实现 |
| --- | --- | --- |
| `items` | 已入库累计（缺键 0，官服档 `{}`） | 剩余额度（周期开始预置 60/24） |
| `cur` | 0 基，锚点=赛季内第一个 16 日 04:00 边界 | `cycles_since(season_start)` 且 +1 |
| `outer.squad` | 无编队时**省略**字段 | 预建 `[]` |

`cur` 的锚点差异只在中途开赛的赛季暴露：season1（2022-12-15 12:00）与 season7（2024-12-05 10:00）不是 16 日 04:00，官服两档 `cur=1`，旧公式算 2。

### 4.3 修法

- `items`：掉落 `reward = min(reward+gain, limit-used)`；结算/扫荡 `take = min(pending, limit-used)`、写 `used+take`；周期刷新 `items={}`（不预置）；永不减法。
- `cur`：`anchor = period_start(start)==start ? start : period_start(period_start(start)+32d)`，`cur = clamp(cycles_since(anchor,now), 0, 3)`。
- `outer.squad`：删除预建，只在 `/tower/initCard` 写。

### 4.4 证据文档

[tower-period-semantics.md](docs/research/tower-period-semantics.md)（195 行）：客户端类 `TowerSeason.cs`/`TowerOuter.cs`/`ZoneHomeClimbTowerToDoModel.cs`、4 份官方样本统计、PRTS 保全派驻、内容包 12 季起止与 `detailConst`、参考实现 `tower.py` 逐行、anchor 公式对照表、7 条未验证风险。

## 五、验证与残留

- `tmp/s152/probe.mjs`：全分区 diff **55 → 4**（仅 4 条时间驱动），shop/tower 逐字节一致，二次同步 identical。
- `tmp/s152/verify.mjs`（40 断言）：首同步 shop 逐字节（HS.info 31 / SOCIAL.info 3 / progressInfo 保留）、SIGKILL 重启保持、跨月列表轮转（LS.info 清空、当月 AAA90 归零、旧 AAA17/OLD1 保留、syncData 只读、ES 无月度条目不动、首次列表响应 200 且 delta 带 LS.info=[] 与 HS 当月阶梯归零）、同月幂等、真实档 1.json 保留 LS 14/HS 34/ES 22/CLASSIC 8、列表端点轮转后 SIGKILL 由 WAL op=212（`OP_SHOP_REFRESH_MONTHLY`）重放补回且二次同步幂等。
- `tmp/s152/verify-tower.mjs`（18 断言）：官方 period 逐字节不变、无 squad、跨期 items 清空且 cur/termTs 对齐、扫荡累计（inventory 增量 ≥ 已入库数，含不计额度的周期清理记录）、剩余 5 时补到 60 封顶、满额 items 不变。

残留（记 WEAK，不发明语义）：

1. HS 寻访/加急/模组数据块的 `info.count` 归零缺商品级数据（目前只按 progress key 月份后缀）；CLASSIC 中坚凭证 ladder key 无当月编号规律。
2. tower 旧档若带本仓旧「剩余额度」形状的 `items`（60/24）会被读成已入库满额，至多等到下一个奖励周期（每月 16 日 04:00）；官服/真实档导入不受影响。
3. 赛季结束后的 `termTs/cur` 行为、`items` 中间值、mid-cycle 开头窗口无官服样本。
## 六、同步会话语义（第一百五十七切片）

官服观察（checkin 云端 zhu1w6qn / uid 230847132，`/root/probe/observe.cjs`，10s 间隔 × 36 次成功）与跨会话抓档得出：

| 字段 | 官服行为 | 本仓修前 | 证据 |
| --- | --- | --- | --- |
| `status.lastOnlineTs` | 只在登录/新会话时推进，等于本次登录时刻 | 每次同步都写 now | 36 次连续同步 `avgChangedLeaves=0`；两份抓档 1794419570→1794444213 |
| `pushFlags.status` | 与 `lastOnlineTs` 恒相等，一起在登录时写 | 每次同步都写 now（旧注释称「客户端战斗加密 key」） | 同上两份抓档两值逐份相等 |
| `status.lastRefreshTs` | 只在「跨天后首次登录」推进（游戏日 04:00 边界） | 每次同步都写 now | 1794344437（11-11 05:00 档）→1794430811（11-12 05:00 档） |

参考实现 `DoctoratePy/server/account.py:142-143`（syncData）与 `:194-195`（syncStatus）每个请求写两个时间戳，`LocalArknights account.java:259/358` 在登录处写 `lastOnlineTs`——前者是参考实现口径，后者与官服一致。本仓第一百一十四切片跟了参考实现。

修法见 `docs/audit/mission.md` 细节 28：`reset_periodic` 只在 `day_due` 推 `lastRefreshTs`；`lastOnlineTs`/`pushFlags.status` 只在 `lastOnlineTs<=0 || now-lastOnlineTs>=60` 时写（`SESSION_GAP_SECONDS`）。60s 是推断（官服证据区间 10s~15h），服务端没有登录事件可挂。

验证：本机真实档 476 样本逐次 3 叶子不重复、修后同会话 5 次用户对象与除顶层 `ts` 外响应体逐字节相同；官服档冻结导入首同步全分区 diff **4→1**（仅 `medal_player_joingame` 已知口径差）、dirty 分区 **3→1**；`tmp/s157probe/probe.mjs` 38 断言。
