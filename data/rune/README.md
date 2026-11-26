# 初代危机合约（TYPE_ACT5D1）

在服务配置顶层设置 `rune_archive_day` 和 `log_dir`。第 1 日对应 2019-11-19，第 14 日对应 12-02。第 15～21 日仅开放机密圣所，未配置时关闭活动。重启服务可选择另一归档日。归档日只控制本活动，三张地图及奖励的客户端日程投影到服务端时钟。玩家需要通关主线 1-10。

```toml
rune_archive_day = 1
log_dir = "run/logs"
```

## 客户端协议与进度

- `/activity/typeAct5d1/getInfo` 提供三张地图、13 段轮换、92 项合约及支援、解锁、任务和商店配置。客户端从 `stageRune` 读取合约效果，使用 `/rune/battleStart` 开战和 `/rune/battleFinish` 结算。选约使用目录中的 `archive:beta:` 标识。
- 首轮第 1、2 日共用地图与任务。每日最高分随轮换切换，常驻最高分跨日保存。战报采用开局时的日程和登录时间，迟到的结算只推进开局周期。支援使危机等级归零，仍能推进允许使用支援的任务。演习独立于任务和纪录，作战不消耗理智或演习券。
- `/activity/confirmActivityMission`、`confirmActivityMissionList` 和 `confirmActivityMissionGroup` 领取当前周期已完成的任务。13 轮紧急任务包含尝试、通关、指定合约和危机等级，长期任务包含危机等级、累计解锁和 7 组指定挑战。行动协议用于 `buyRune` 解锁开放的常驻合约，合约赏金用于 `getGoodsList` 所列的 29 项商品和 `buyGoods`。
- 客户端活动状态位于 `activity.TYPE_ACT5D1.act5d1`，任务使用 `mission.missions.ACTIVITY`。开战凭证和分期最高分存放在 `dnExt.runeArchive`。分片用 WAL op270 一并保存实际变更分区，追加成功后发布状态。重放恢复到账结果，无需重新查目录或再次发货。

## 2019 数据依据

- 活动时间、主线门槛、首轮顺延、次周追加和旧货币用途取自 2019 年官方公告。地图、轮换、挑战组合和商店价格来源见 PRTS 研究报告。[官方公告](https://ak.hypergryph.com/news/2019114303.html) · [资料与修订号](../../docs/research/rune-beta-prts-2026-11-17.md)
- 商店物品、旧货币标识和关卡敌人 ID 对照 2019-12-13 客户端快照。活动下发配置在该快照中已清理。第一期的合约、轮换、任务和商品标识由归档生成。合约效果按 PRTS 数值和现存客户端 RuneData 编码恢复。[2019-12-13 快照](https://github.com/Aceship/Arknight-Data-Convert/tree/d04691f0e70c3a1278e57a8f530c6ab3836a77e9)
- 同期实领录屏可核对每日全部奖励、常驻风险 1～10 和 17 档、六档累计解锁奖励。初始免费合约按首次开图录像设置，常驻风险 11～16 和 18 档使用目录中的归档赏金额。三星计分沿用本服的归档口径。[每日实领](https://www.bilibili.com/video/BV17J411R7pp/?t=171) · [常驻实领](https://www.bilibili.com/video/BV1XJ411m71K/?t=564) · [首次进入常驻关](https://www.bilibili.com/video/BV1HJ41117dD/?p=5&t=1980) · [解锁实录](https://www.bilibili.com/video/BV1mJ41117rs/?p=2&t=956)

原生实战依赖客户端有活动入口和对应资源。当前 PC 资源清单可见三张地图的数据和场景，活动入口和实战加载仍待客户端验证。
