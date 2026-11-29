# building 审计

> 2026-11-17 当前复核见 [基建补修与恢复报告](building-2026-11-17.md)。本页保留历史判据；其中线索投递、访客、分享奖励、信赖领取等结论已被后续实现更新，不能直接当作当前缺口清单。本轮原生网络、模型及界面实测已通过；技能升级日志兼容仍在进行。

范围：当时的 63 条 /building/* 路由，加跨模块的 /homeTheme/change、/background/setBackground、/npcAudio/changeLan、/setting/perf/setLowPower，共 67 条。
判据优先级：内容包 data/pkg/7b477e.../ 第一权威 > prts.wiki > 参考实现（只作线索）。探针：crates/dtnext-data/examples/tmp_building_probe.rs（跑完已删除），读取 building_data / clue_data / favor_table / display_meta_table 根记录与房间 bean。

## 摘要

- 结论：**OK 56 / WEAK 9 / DEV 0 / BUG 0 / MISSING 2**（67 条全覆盖；版本 40 把 `/building/gainIntimacy`、`/building/gainAllIntimacy` 从逐秒累积改为消费信赖气泡 ⇒ 两行 WEAK→OK；第一百六十七切片把 `/building/getAssistReport` 的自身基建日聚合落地（制造数量/生产秒、贸易龙门币/订单数、副手信赖 4 天桶，官服受控实验定「日内冻结、04:00 结算」）⇒ WEAK→OK；第一百六十五切片把 `/building/getAssistReport` 的时间桶对齐官服（本地 04:00 日界 + 连续 0/-1/-2/-3 天）⇒ DEV→WEAK（结构已与官服一致）；第一百五十四/一百五十五轮复核把 `/building/buildRoom`（MaxCount/capacity 早已实现）与 `/building/changeManufactureSolution`（`RequireRooms`/`RequireStages` 已校验）两行由 DEV 改判 OK ⇒ OK 51→53、DEV 3→1；第一百四十一切片把 DEV-7 已修的 `/building/getDailyClue` 行由 DEV 改判 OK；第一百四十二切片复核把 DEV-4 加速单位、DEV-6 分解副产物两行由 DEV 改判 OK——前者是陈旧判定，后者本轮实现且官方数据为空；第一百五十三轮把 DEV-8 `changeDiySolution` 改判 WEAK（内容包 `IsOnly` 全 0、`EnableRoomType` 全空 ⇒ 原判据不成立，参考实现也不校验）；第一百五十五切片修 DEV-5 `workshopSynthesis` 资源点生产端并改判 OK）。
- 总体判断：结算、排班、线索收发、留言板、主题/背景/语音、专精、购买无人机等主干语义与数据/参考实现一致；问题集中在**效率公式的硬编码、房间容量与配方解锁校验缺失、助战报告空壳、家具分解副产物缺失、跨玩家线索投递缺失**。
- TOP 5 需要修：
  1. /building/assignChar（及 batchChangeWorkChar/useOnePresetQueue/sync 展示）——基础效率固定 +0.03/+0.05，应按「在岗人数 × 内容包 BasicSpeedBuff」；数据 Manufact/Trading=0.01、Hire/Meeting/Training/Power=0.05。
  2. ~~/building/getAssistReport——4 个空报告~~ 第一百六十五切片修时间桶（本地 04:00 日界 + 连续 0/-1/-2/-3 天）、第一百六十七切片实现自身基建 4 天日聚合（制造数量/生产秒、贸易龙门币/订单数、副手信赖；官服受控实验证实日内冻结、04:00 结算）⇒ WEAK→OK。
  3. ~~/building/workshopDecomposition——未用 FurnitureData.ProcessedByProductPercentage/ProcessedByProductGroup~~ 第一百四十二切片已实现（官方 2.7.71 数据全 0/空 ⇒ 现网不产副产物，换包自动生效）。
  4. ~~/building/changeManufactureSolution——未校验 ManufactFormula.RequireRooms/RequireStages，任何配方可排产。~~（现已用 `RequireRooms`/`RequireStages` 校验，判定改 OK）
  5. ~~/building/buildRoom——未校验 Rooms[].MaxCount（同房型可无限建），且未把相位 OutputCapacity 写回 room.capacity。~~（`a16748d` 已实现，第一百五十四切片复核改 OK）

## 逐路由表

| 路由 | 权威依据 | 我们的实现（文件:行） | 判定 | 说明与建议 |
| --- | --- | --- | --- | --- |
| /building/buildRoom | building_data.Rooms[].MaxCount/Phases[].BuildCost/Electricity/UnlockCondId | crates/dtnext-rules/src/base/construction.rs:176-290,223-240,351-376,549-582 | OK | 第一百五十四切片复核（旧判定陈旧）：`a16748d` 起 MaxCount 校验与 `Phases.OutputCapacity` 投影均已在位（MANUFACTURE 5/容量 24-36-54 实测），超限空 delta；`BuildCost.Time` 整包为空 → +1s 瞬时完成属数据缺失（见风险） |
| /building/upgradeRoom | Rooms[].Phases[].BuildCost/Electricity、CanLevelDown | construction.rs:561-704 | OK | 等级钳制/扣费/电力校验正确；沿用参考 bug：不更新 completeConstructTime，由 completeUpgradeRoom 立即完成 |
| /building/completeUpgradeRoom | 参考 construction.ts:360-366 | construction.rs:706-766 | OK | 扫 state==1 且到期置 2，刷 event.building，与参考一致 |
| /building/degradeRoom | Rooms[].CanLevelDown、相位电力 | construction.rs:768-862 | OK | 校验 CanLevelDown、最低级、降级后电力余额，语义正确 |
| /building/cleanRoomSlot | 当前内容包 Layouts（Slots/CleanCosts/Storeys）及 [PC 2.7.91 观察](pc-client-routes-2026-11-28.md) | crates/dtnext-rules/src/base/construction.rs | OK | 清理蓝图中未开辟的槽位，按同类已清理数匹配建材档位；扣费后创建空舱或通道，同时增加无人机数量和上限，不更改进驻干员。 |
| /building/changeBGM | building_data.MusicData.MusicDatas | crates/dtnext-rules/src/account/settings.rs:4-8 | OK | 校验 music_id 存在，写 building.music.selected/inUse |
| /building/changeManufactureSolution | building_data.ManufactFormulas[].RequireRooms/RequireStages/CostPoint | crates/dtnext-rules/src/base/manufacture.rs:66-114,483-534、formula_unlock.rs | OK | 解锁校验已实现：`formula_unlock::requirements_satisfied` 校验 `RequireRooms`（房型位标志 + 曾达等级 + 房间数）与 `RequireStages`（通关星数），不满足 no-op 不结算；`Weight` 字段无端点消费（旧判定「解锁校验未用」已陈旧） |
| /building/settleManufacture | ManufactInputCapacity、CostPoint、FormulaId | manufacture.rs:223-330 | OK | 内容包 `ManufactInputCapacity`（当前 99）已进入实时/WAL 重放；无 room.capacity 写回（归入 buildRoom） |
| /building/accelerateSolution | building_data.ManufactReduceTimeUnit=180 | manufacture.rs:33-39,563-614；trading.rs:83-94 | OK | 第一百四十二切片复核：第八十九切片起 `manufact_reduce_time_unit` 读内容包（缺省 180），活路径 shard/lib.rs:5301-5305 与 WAL 重放 :14268-14278 同源；贸易侧读 `TradingReduceTimeUnit`。原判「硬编码 180.0」是陈旧结论（数值恰为 180，行为不可区分） |
| /building/settleSale | ShopFormulas/GoldItems[3003]=500、订单周期 | crates/dtnext-rules/src/base/trading.rs:440-620 | OK | 结算/发材料/扣库存语义与参考一致；扣 delivery 不钳制库存（参考同，见 WEAK） |
| /building/deliveryOrder | TradingData.Phases[].OrderLimit=6/8/10 | trading.rs:560-640 | OK | 订单交付写 4001 赤金碎片，数量=count×500 |
| /building/deliveryBatchOrder | 同上 | trading.rs:640-700 | OK | 响应含 delivered 列表 + delta |
| /building/accelerateOrder | TradingReduceTimeUnit=180 | trading.rs:700-760 | OK | 按加速次数推进 processPoint/next；与数据等价 |
| /building/deleteOrder | OrderLimit、orders 数组 | trading.rs:760-800 | OK | 删除订单并释放计数 |
| /building/changeSaleSolution | TradingStrategyUnlockLevel=3、OrderRarity | trading.rs:619-700 | OK | O_DIAMOND 方案有等级门控；普通方案写 stock 配方 |
| /building/changeStrategy | TradingData.Phases[].OrderRarity、参考无门控 | trading.rs:566-602 | WEAK | 只写 strategy 不校验等级；参考实现同样无门控，策略效果在生成订单时才体现 |
| /building/assignChar | Rooms[].Phases[].MaxStationedNum、room_speed 公式 | crates/dtnext-rules/src/base/room.rs:190-470、room_speed.rs:471 | OK | 容量/重复在岗/宿舍心情互换正确；效率公式偏差单独列跨路由问题 |
| /building/batchChangeWorkChar | 同上 | room.rs:190+, batch 分支 | OK | 批量换班逐槽校验并只回写成功项 |
| /building/batchRestChar | 同上 | room.rs batch_rest | OK | 休息清空在岗并触发宿舍心情交换 |
| /building/useOnePresetQueue | room.presetQueue 官方线格式 | room.rs:706-760 | OK | 套用预设组到槽位，越界 no-op |
| /building/addPresetQueue | room.presetQueue | room.rs:790-820 | OK | 追加当前排班组（可带 charInstIds 覆盖） |
| /building/deletePresetQueue | room.presetQueue | room.rs:816-846 | OK | 默认 index=0，越界 no-op |
| /building/editPresetQueue | room.presetQueue | room.rs:847-900 | OK | 替换指定组，applied 标记 |
| /building/changePresetName | 参考 misc.ts:203-222（私服扩展） | crates/dtnext-rules/src/base/preset.rs:25-44 | OK | 官方线格式无名称，名称写 building.presetQueues[slot].name，与参考完全一致 |
| /building/editLockQueue | 参考 misc.ts 宿舍锁队列 | preset.rs:55-109 | OK | 支持 lockPos→rooms.DORMITORY[slot].lockQueue 与旧 slotId/locked 两种形态 |
| /building/setBuildingAssist | 助战槽位语义 | settings.rs set_building_assist | OK | 校验 charInstId 存在，-1 允许清空 |
| /building/setPrivateDormOwner | 私有宿舍一干员一宿舍不变量 | housing.rs:1-13 | OK | 同步维护 privateRooms/owners，槽位不存在拒绝 |
| /building/workshopSynthesis | WorkshopFormulas 68 条、ExtraOutcomeRate/Group | crates/dtnext-rules/src/base/workshop_synth.rs（59044 B） | OK | 第一百五十五切片：资源点生产端补齐两族（办公室招募位、中枢 sui 干员全局计数）+ 修 6 条消费/阈值假产出；68 配方、概率/保底、任务事件（分片层实时+WAL 重放）均通；`&bd` 内容包 0 条 WORKSHOP 实例，按数据不发（见细节） |
| /building/workshopDecomposition | FurnitureData.ProcessedByProductPercentage/Group | crates/dtnext-rules/src/base/furniture.rs:216-340 | OK | 第一百四十二切片：按整数百分比 + Weight 加权池出副产物，种子来自 `dnExt.building.decomposeSeq`（活路径/WAL 重放同序）；官方 2.7.71 数据全 0/空 ⇒ 现网不产副产物、不建 dnExt，换包后自动生效 |
| /building/getClueBox | clue_data.InventoryLimit=10 | crates/dtnext-rules/src/base/clue.rs:300+ | OK | 返回线索箱；契约 response_layout 写 clue_box，实际响应体字段名 box（generated.rs:7613-7618），客户端按 box 解析更可能，待核对 |
| /building/getDailyClue | MeetingData.Phases[].GatheringSpeed/FriendSlotInc、BasicSpeedBuff=0.05 | clue.rs:400+、room_speed.rs:28 | OK | 第九十一切片（8140593）已按会客室搜集速度/好友位/日界产出；原 DEV 判定为陈旧（第一百四十一切片复核改判） |
| /building/getMeetingroomReward | 参考 meeting.ts:622（一次清零） | clue.rs:500+ | WEAK | 一次发放并清零，与参考一致；官方信用公式 CreditFormula 字典为空（包内 len=0），数值只能写死 |
| /building/putClueToTheBoard | 线索板 7 派系 | clue.rs:300-420 | OK | 放板/自动放板语义与参考一致 |
| /building/putClueToTheBoardAuto | 同上 | clue.rs:420-470 | OK | 自动按派系补板 |
| /building/receiveClueToStock | clue_data.TransferBonus=20/InventoryLimit | clue.rs:470-560 | OK | 收线索入库存；无好友系统，来源为本玩家投递（见 MISSING 说明） |
| /building/sendClue | TransferBonus=20、friend_id | clue.rs:560-620 | MISSING | 无跨玩家投递，直接把线索塞进自己 receiveStock；见细节 |
| /building/sendClueAuto | 同上 | clue.rs:620-680 | MISSING | 同上，自动派发实际自闭 |
| /building/takeClueFromBoard | clue_data 派系、board 容量 | clue.rs:680-740 | OK | 取板线索扣板内容，语义正确 |
| /building/deleteOwnClue | InventoryLimit | clue.rs:740-790 | OK | 删除自有线索 |
| /building/deleteReceiveClue | 同上 | clue.rs:790-830 | OK | 删除收到线索 |
| /building/getClueFriendList | 社交好友 | crates/dtnext-net/src/server.rs:1102、shard:18000+ | WEAK | social_friend_profiles→clue_friend_entry，无真实访问/收送记录，字段基本为伪造 |
| /building/getInfoShareReward | 参考 meeting.ts:545-610 | crates/dtnext-rules/src/base/meeting_board.rs:343-420 | OK | 好友列表当访客 + 推进 infoShare.ts + 按访客数累积 search 信用，封顶 CreditInitiativeLimit=100 |
| /building/getInfoShareVisitorsNum | MessageLeaveBoardConstData.VisitorToWeek=10 | server.rs:1143 | WEAK | num=好友数量，未按周/自然访客统计 |
| /building/getRecentVisitors | VisitorToWeek/VisitorPreWeek=10 | server.rs:1157 | WEAK | 用好友 profiles 伪造 visitors，无真实访问时间线 |
| /building/visitBuilding | 参考 meeting.ts visit | meeting_board.rs:428-491、server.rs:1173 | WEAK | 写本玩家 lastVisitTs，不发生真实互访；仅返回 202+delta |
| /building/startInfoShare | CommunicationDuration=86400 | meeting_board.rs:263-300 | OK | 推进 infoShare.ts，语义与参考一致 |
| /building/confirmMessageBoardReward | MessageLeaveBoardConstData.VisitorBonus=30/Limit=300 | meeting_board.rs:223-262 | OK | 按上周访客发信用，封顶 300 |
| /building/getMessageBoardContent | 访客名片、周次与信用 | meeting_board.rs / history.rs | OK | 本周、上周实到访客，按国服周界限展示；读取时返回读取前的时间，并在 delta 推进阅读时间。 |
| /building/getOthersMessageBoardContent | 原生只含本周名片和 delta | social.rs / server.rs | OK | 仅好友可读取；不透露表情、上周明细或信用；冷账号从持久化恢复，不改目标阅读时间。 |
| /building/sendEmoji | MeetingMessageBoardEmoteTime | social_events.rs | OK | 202 返回 nextTs；表情投递到本周访客名片。配置目录时校验表情所属套组是否解锁。 |
| /building/confirmPrivateDormIntimacy | favor_table.MaxFavor=25570 | crates/dtnext-rules/src/base/intimacy.rs:220-252 | OK | 把角色与 charGroup 信赖抬到上限，正确 |
| /building/changeDiySolution | CustomData.Furnitures Comfort/IsOnly/EnableRoomType | crates/dtnext-rules/src/base/diy.rs:42-120 | WEAK | 写 diySolution+按 Comfort 求和（slot_36 不重算），不校验家具拥有/唯一/房型；第一百四十轮复核：内容包 2,918 条家具 `IsOnly=true` 0 条、`EnableRoomType` 全空（Quantity 是持有上限非摆放限制），参考实现也不校验 ⇒ 原 DEV 判据不成立，改记 WEAK |
| /building/upgradeDiyLevel | 官方 DIY 等级语义（待证） | diy.rs:22-29 | WEAK | 简化：不扣资源不算等级，只刷 event.building 到下一个 04:00/16:00 边界；参考同简化 |
| /building/saveDiyPresetSolution | 参考 building.schema.ts:390-400 | diy.rs:122-223 | OK | key=name 或 solutionId，fail-closed 校验家具存在，只保留墙纸/地板/地毯/其他 |
| /building/gainIntimacy | BasicFavorPerDay=720 | intimacy.rs:39-42, 184+ | OK | 消费该干员的 normal 气泡（add 即 favorPoint 增量）；气泡由时钟载荷版本 40 在每日 04:00 生成。旧 WAL 仍按固定 +12 重放。 |
| /building/gainAllIntimacy | 在岗+助战+活动室气泡 | intimacy.rs:184-202、shard:18503-18517 | OK | normal/assist/private 三类气泡分别消费；旧 WAL 的 private_related 恒 0。 |
| /building/gainAssistIntimacy | 助战信赖 | intimacy.rs:205-217 | OK | 只对 assist 列表加信赖 |
| /building/getAssistReport | 官方 4 桶（本地 04:00 日界连续 0/-1/-2/-3 天）+ 自身基建日聚合 | crates/dtnext-shard/src/lib.rs:19486-19516、20175-20504 | OK | 第一百六十七切片：`dnExt.building.assistReport` 两层（`cur` 当前日累计不下发、`days.<ts>` 已结算桶，`ts`=该游戏日结束的 04:00），跨 04:00 才结算，读端固定 4 桶、缺桶空对象不伪造；官服受控实验（授权账号）证实「日内冻结、04:00 结算」、`time=方案数×CostPoint`（3003: 18×4320=77760）；制造/贸易/信赖数据源全在自身存档；残留：离线跨多日只入 1 桶、`favor.before`=当日首次观测 |
| /building/getThumbnailUrl | 参考 misc.ts:586-588 | server.rs:742、shard:18572-18578 | OK | 返回 url:[]，与参考和 CS 字段（string[]）一致 |
| /building/upgradeSpecialization | TrainingData.Phases[].SpecSkillLvlLimit=1/2/3、TrainingBonusMax=3 | crates/dtnext-rules/src/base/specialization.rs:8-120 | OK | E2+技能 7 前置、上限=训练室等级、trainee state、扣时间推进 |
| /building/completeUpgradeSpecialization | 同上 | specialization.rs 完成分支 | OK | 到期置完成并按训练室等级封顶 |
| /building/buyLabor | ApToLaborUnlockLevel=4/ApToLaborRatio=2/HumanResourceLimit | crates/dtnext-rules/src/base/labor.rs:1-186 | OK | 比例 2、未解锁 1 源石=10 架、封顶 maxValue、空 delta 处理正确 |
| /building/sync | building.tick + 被动结算 | crates/dtnext-shard/src/building.rs:30-246 | WEAK | 被动/贸易/训练都推进；completeWorkTime 刷新区间为启发式（600s 兜底/7 天封顶），非官方节奏；见 WEAK |
| /homeTheme/change | HomeBackgroundData.ThemeList + 玩家 homeTheme.themes[id].unlock | crates/dtnext-rules/src/account/home.rs:set_home_theme | OK | 2026-11-16 已完成实机复核：修复可选择未解锁主题，写 homeTheme.selected；边界、幂等、原生读回与重启恢复通过，见 [报告](homeTheme-2026-11-16.md) |
| /background/setBackground | HomeBackgroundData.HomeBgDataList + 玩家 background.bgs[id].unlock + 原生解锁模型 | crates/dtnext-rules/src/account/home.rs:set_background | OK | 2026-11-16 已完成实机复核：补齐未解锁背景拒绝校验，写 background.selected；正常切换、幂等、参数/鉴权边界、客户端读回及服务重启恢复通过，见 [报告](background-2026-11-16.md) |
| /npcAudio/changeLan | handbook_info_table.NpcDict + charword_table.VoiceLangDict + 原生 PlayerNpcWithAudio | home.rs:npc_audio_change_lan | OK | 2026-11-16 已完成实机复核：只接受有音频的 NPC 及其实际语种，修复普通干员／不可用语种误放行；字段是语言枚举的 JSON 别名，5 个 NPC 的原生切换、幂等、边界与恢复通过，见 [报告](npcAudio-2026-11-16.md) |
| /setting/perf/setLowPower | 客户端设置语义 | home.rs:116-167 | OK | 写 setting.perf.lowPower，返回 delta |

## 细节（DEV / MISSING）

### DEV-1 /building/assignChar 等：房间基础效率公式固定硬编码
- 复现：调 /building/assignChar 给贸易站/制造站安排 1/2/3 人，读取 building.rooms.<RT>[slot].buff.speed。
- 现状：crates/dtnext-rules/src/base/room_speed.rs:8 硬编码 MANUFACTURE/TRADING 基础系数 +0.03、POWER/HIRE/TRAINING +0.05，公式 speed = round4(基础 + 技能和 + 设施系数)（room_speed.rs:471）。
- 数据：building_data.ManufactData.BasicSpeedBuff=0.01、TradingData.BasicSpeedBuff=0.01、HireData/MeetingData/TrainingData/PowerData.BasicSpeedBuff=0.05、RecycleData=0.01。
- 参考口径：参考 construction.ts:112、trading.ts:230 的基础效率是 getRoomBasicSpeedBuff() 乘「在岗人数」；trading.ts:241-242 注释给出实测：真实存档 slot_14 3 人 +30% 技能时 buff.speed=0.93=3×0.30+3×0.01。
- 结论：固定 +0.03 只在 3 人站时与 0.01×3 巧合一致，1/2 人时偏高、换房型后（会客室/训练室/发电站）偏差更大；制造站产出与客户端显示速度都会不同。
- 修法：把 ROOM_SPEEDS 的 base 字段改成 room_type→BasicSpeedBuff 数据值（或加载 building_data 时缓存），计算改为 skill_sum + stationed_num × basic_buff；MEETING 需要补一条（当前 room_speed.rs:28 直接 fail-safe 不投影），用 MeetingData.BasicSpeedBuff=0.05。

### DEV-1 修正（第八十八切片已修，含对审计结论的校正）
- 实现：基础系数改读内容包 `building_data.<Room>Data.BasicSpeedBuff`；制造/贸易 `base = 在岗人数 × 0.01`，
  POWER/HIRE/TRAINING `base = 0.05`（有在岗时一次）。
- **审计误读**：原结论「所有房间的基础效率都是 BasicSpeedBuff × 在岗人数」只对制造/贸易成立。
  把系数置 0 实测：训练 `slot_13` 技能和 0.60 + 官方 0.65 = 一次 0.05；若按 2 人乘会算成 0.70。
- 验证：19 项断言 + 纯 WAL 重放 9 项；既有 11 房间零变化。MEETING 仍不投影（官方 buff.speed=0）。
### DEV-2 已修（第八十九切片）
- 实现：`build_room` 校验 `Rooms[roomId].MaxCount`（含建造中槽位，原地重建同类型排除自己）；
  新增 `write_manufacture_capacity` 在建造/完成升级/降级三处把 `ManufactData.Phases[].OutputCapacity`（24/36/54）
  投影到 `building.rooms.MANUFACTURE.<slot>.capacity`。
- 验证：控制中枢 1/1、宿舍 4/4、制造站 5/5 拒绝；第 5 个制造站建造成功容量 24；L2/L3 完成容量 36/54；降级回 24；47 项断言 + WAL 重放。
### DEV-2 重复条目（第一百五十三轮复核：已修，见上文「DEV-2 已修（第八十九切片）」）

本条正文已与上文重复，结论以 **:105-109** 为准；独立探针 `tmp/s154/probe.mjs` 复核 60/60（MaxCount 拒绝零副作用、第 4/5 号制造站 capacity=24、L2/L3=36/54、降级回 24、kill -9 两次重放一致），实现自 commit `a16748d` 起未变。以下为原始审计记录（保留以免丢失历史判据）：
- 复现：对同一房型反复建超量房间（如建 6 个制造站）全部成功。
- 现状：construction.rs:176-290 只校验槽位/解锁/成本/电力，:15-22 注释称「不校验 MaxCount 是参考 bug 兼容」。
- 数据：Rooms[].MaxCount：CONTROL 1、MANUFACTURE 5、DORMITORY 4、PRIVATE 8、TRADING 5、POWER 3、HIRE/MEETING/TRAINING/WORKSHOP/RECYCLE 1；Phases[].OutputCapacity=24/36/54（制造站）；参考 construction.ts:47 会把 outputCapacity 写进 room.capacity。
- 修法：build/prefab 校验时统计同 roomId 已占槽位（含建造中），>=MaxCount 返回 no-op 空 delta；buildRoom/upgradeRoom 成功后把 phase.OutputCapacity 写到 room.capacity，upgrade 时按新相位刷新。

### DEV-3 已修（第九十切片）
- 新增共享判定 `crates/dtnext-rules/src/base/formula_unlock.rs`：RequireRooms 按「房间类型曾达等级 ≥ RoomLevel 且当前房间数 ≥ RoomCount」，
  RequireStages 按「`dungeon.stages[id].state` ≥ Rank」；曾达等级取 max(当前等级, `dnExt.building.maxLevelReached`)，降级不回退。
- `ManufactFormula` 与 `WorkshopFormula` 共用该判定；`change_manufacture_solution` 在结算前校验，未解锁时 no-op。
- 验证：44 项断言（L1 拒 L3 配方、升 L2 仍拒、升 L3 接受、降回 L1 仍接受、加工站 L1 拒 L3 配方）；纯 WAL kill -9 重放 sha 一致。
- Weight 只用于客户端默认配方加权抽取（参考实现 `manufacture.ts:501-508`），服务端不消费，审计原建议「顺手用于默认配方选择」不采纳。
### DEV-3 /building/changeManufactureSolution：配方解锁字段被丢弃
- 现状：manufacture.rs:34-44 只保留 FormulaId/ItemId/Count/CostPoint/Costs，schema 中的 RequireRooms/RequireStages/Weight 未解析（数据 14 条 ManufactFormulas 全带这些字段）。
- 后果：低级制造站可排需要高级房间/未解锁关卡的配方，产出节奏与官服不同。
- 修法：加载配方时保留 RequireRooms/RequireStages；changeManufactureSolution/settleManufacture 选配方时校验房间类型与等级满足 RequireRooms（RequireStages 的精确含义待证，可先按「关卡已通关」保守校验或放行并记录）；顺手把 Weight 用于默认配方选择。

### DEV-4 已修（第八十九切片；第一百四十二切片复核改判「陈旧判定」）：加速单位
- `manufacture::manufact_reduce_time_unit` 读内容包 `building_data.ManufactReduceTimeUnit`（缺省 180），`accelerate_solution*` 新增参数，活路径（shard/lib.rs:5301-5305）与 WAL 重放（:14268-14278）同源；贸易侧 `trading.rs:94` 读 `TradingReduceTimeUnit`，语义不变。
- 验证：cost=1 前进 320.4 点（180×1.78），与既有公式一致；第一百四十二切片再次实测两个字段原始值均为 180。
- 原审计「manufacture.rs:563 硬编码 180.0」已不成立：数值恰与缺省相同，行为无法区分，故只能静态核对取数来源。

### DEV-5 已修（第一百五十五切片）：/building/workshopSynthesis 资源点生产端与 &bd 倍率族

- 原问题：`workshop_synth.rs:36` 注释列明未实现「资源点生产端（约 50 条技能）、&bd 倍率族、任务事件」；资源点池子只在其他设施（制造/贸易/会客/宿舍）生效，加工站配方产出与官服存档对不上。
- 修法（`resource_points.rs` +295/−27、`workshop_synth.rs` +19/−7）：
  - 补齐办公室「每个招募位（额外位 = 办公室等级；PRTS B 级 + 真实档 Lv3=3 佐证）」与控制中枢「每个 `<$cc.g.sui>` 岁干员进驻在宿舍/活动室以外设施 → `bd_b1+5`，最多 5 名」两族全局计数；重写消费句式识别（富文本步长 / 纯数字 / 「每拥有」/关键词包裹），修掉 6 条把「消费」或「阈值」误判为「产出」的技能（`manu_prod_bd[000]`、`manu_prod_spd&limit&bd`、`trade_ord_spd&limit&bd`、`meet_spd_bd[001]`、`manu_prod_spd_bd[100]`、frost 阈值段），并把 `，同时` 分句补齐；新增通用 `resource_point_scaled_percent` 供加工站/概率副产物复用（加法语义保持）。
  - **`&bd` 倍率族不实现（数据无实例）**：内容包 778 条 buff 中 19 条含 `&bd`，全部不是 WORKSHOP 配方技能（WORKSHOP 109 条内 0 实例）⇒ 按「不发明语义」跳过；加工站唯一资源点消费是 frost，走通用解析，静态探针实测倍率 1.5/1.55/1.6/1.65/1.7 五档。
  - **任务事件本就接线**：分片层实时（`lib.rs:10884/10892`）与 WAL 重放（`:20184/20192`）已派发 `workshopSynthesis` 事件，本切片只补探针证据（`guide_31=1`、`sub_30=300`，事件不夹 target）。
- 验证：`tmp/s155/probe.mjs` **90 PASS / 0 FAIL**（静态语义 43 + 服务端 A/B/C）：真实档首同步 building/inventory 逐字节零差异且不产生 `dnExt`；HIRE Lv3/Lv1 投影 `bd_a1_a1`=30/10 且 unassign 归 0；霜华 + 战车 + 4 名 ussg 跑 `times=300` 合成 → `guide_31=1`/`sub_30=300`、gold −240000、ap −108000000、副产物 47/300（rate 0.157）；kill -9 重启后 building/inventory/mission 全一致、不双发；PERF sync p50 23ms/p95 26ms、assignChar p95≤10ms、单次合成 p95 3ms。
- 跳过（记 WEAK/无数据源，见 `docs/research/sandbox-perm-and-stale-audit.md` 与 `tmp/s155/NOTES.md` §4）：MEETING 的 `&bd` 未投影；中枢跨设施 `&bd`（`control_prod_bd_spd` 等）与办公室联络速度已在第二百零二切片接入；仓库容量 `&bd` 未实现；活动室 `maxStationed=0` 无需生产。

### DEV-6 已实现（第一百四十二切片）：/building/workshopDecomposition 家具分解副产物
- 原问题：`furniture.rs` 的 `decompose_furniture` 只按主产物（`processedProductId`/`processedProductCount`）发放，`ProcessedByProductPercentage`/`ProcessedByProductGroup` 从未读取。
- 数据实测（内容包 2.7.71，`building_data.CustomData.Furnitures` 2918 条）：`ProcessedByProductPercentage` 全部为 0（histogram `{0: 2918}`）、`ProcessedByProductGroup` 全部为空 ⇒ **现网没有分解副产物语义**，真实档不会产生任何副产物。
- 实现（防御性 + 换包即生效）：`FurnitureInfo` 增 `byproduct_percentage`（clamp 0..=100）与 `byproduct_group`（`ItemId` 必需、`ItemCount`/`Weight` 缺省 1 且 `max(1)`）；成功分解后逐件掷 `pct/100`，命中按 Weight 加权只出组内一件并 `inventory_add`（同 id 合并）。WAL 只记 `{furniId, times}`，随机源 = `dnExt.building.decomposeSeq` 计数器 + FNV-1a(counter, furniId, times) 播种 `SeededRng` ⇒ 活路径与重放同一前置状态、同序同结果，shard 零改动；只有真正掷过随机才推进计数器（官方数据下 dnExt 保持缺席）。
- 验证：`tmp/s143/probe.mjs` 193 项全绿（真实档 building/inventory 零差异、真实包分解主产物不变、合成索引 12 轮互斥 / 3:1 加权 155:45 / 50% 命中 100/200 / `ItemCount` 与 `times` 形状 / 同序列两次逐字段一致、SIGKILL 重放一致）。
- 未验证：真实包无非零副产物样本；百分比 0..100 为字段名+整型推断；「逐件掷、每命中一件」为推断口径（参考实现未实现、客户端 IL 方法体损坏）；换包启用副产物后旧 WAL 重放会重掷，上线需版本门控/清 WAL。

### DEV-7 已修（第九十一切片）：会客室搜集速度与定时产出
- 原问题：clue.rs 每日线索按固定 1 条产出；room.dailyReward 一旦写入永不清；room_speed.rs 对 MEETING 不投影。
- 修正口径（PRTS《罗德岛基建/会客室》+ 参考实现 clue-speed.ts）：每份 20 小时，进度点 = 秒数 × 速度，
  阈值 = CLUE_BASE_SECONDS(72000) × GatheringSpeed(100)；速度 = 100 × 效率，效率 = 等级 107/109/111%
  + 宿舍总氛围档（2000/3000/4000 → 5/10/15%）+ 干员稀有度/精英/非涣散 + 后勤技能（同族取最高、加算）。
- 实现：accrue_meeting 接入基建 tick（满库第 11 份滞留、腾位后自动入库、每张 +20 信用）；dailyReward 按 UTC+8 4:00
  日界清空（日序号 dnExt.clue.day）；getDailyClue 先落边界再判已领/空房/满库；产出 id 由 (uid, now, 库存数) 派生以保 WAL 一致。
- 审计校正：MeetingData.Phases[].GatheringSpeed 实测全为 100（只是刻度），107/109/111 的等级效率不在内容包里，来自 PRTS；
  训练/招聘类「每间房加一次」的结论不受影响。真实存档 213/160 两人的 25% 技能 → 效率 2.20、速度 220。
- 剩余（未修）：FriendSlotInc（好友位 10/20/35）需好友/社交图，先记录；hasClues 仍是库存粗粒度推送位。

### DEV-8 改判 WEAK（第一百五十三轮复核）：/building/changeDiySolution 不校验家具拥有/唯一/房型

**改判依据**：审计原判据「FurnitureData.IsOnly、EnableRoomType」在内容包中**不成立**——2,918 条家具里 `IsOnly=true` 为 0 条、`EnableRoomType` 全部为空数组（实测）；`Quantity` 是购买/持有上限（histogram：缺省 389、1=2389、2=101、3=11、4=17、5=8、6=3），不是摆放限制。参考实现 LocalArknights `building.java:5086` 与 OpenBachelorS `bp_building.py:58-71` 均**不校验**家具拥有，直接写入 diySolution；无任何官服证据表明服务端会拒绝未拥有家具（该字段链路由客户端拼装）。因此在「还原官服」口径下改成拒绝反而会拒掉官服接受的上报（例如客户端同步滞后时），**判 WEAK 不修**：保留现有「写 solution + 按 Comfort 求和」，不对家具归属做服务端拦截。
- 现状：diy.rs:49-115 直接写 building.diySolution，按家具 Excel Comfort 求和，slot_36 会客室不重算。
- 数据：FurnitureData.IsOnly（唯一家具）、EnableRoomType、Quantity；玩家家具库在存档 troop/player 侧。
- 后果：客户端改包可摆未拥有/超量/唯一家具刷氛围；服务端氛围值失真。
- 修法：解析 solution 时对每个家具 id 校验存在于玩家家具库、数量 <= Quantity、IsOnly 仅允许 1 件、EnableRoomType 含当前房型；通过后再写存档与重算 Comfort。

### DEV-9 /building/getAssistReport：时间桶错位（第一百六十五切片已修，DEV→WEAK）
- 旧现状：crates/dtnext-shard/src/lib.rs 固定生成 4 条报告，`ts=now+[0,-86400,-172800,-345600]`——既不是本地 04:00 日界，又跳过 -3 天用了 -4 天（4 个桶实际跨 4 天不连续）。
- 官服证据（本轮抓包 `tmp/off2/8c3d577f-774f-4116-9d21-75e2281b122c/assistReport.json`）：4 个桶 `ts` = 本地（UTC+8）04:00 日界的当天、-1、-2、-3 天（1794427200/1794340800/1794254400/1794168000），字段 `ts`/`manufacture`/`trading`/`favor`，真实数据形状 manufacture slotId→{count,time}、trading→{count,order}、favor→[{charInstId,favorChange:[a,b]}]，`playerDataDelta` 恒空。
- 修法：`get_assist_report_response` 改用 `local_day_boundary(now)`（与 checkin/open_server/credit_shop 同口径），4 桶取 `b` 起连续 -86400；`manufacture/trading/favor` 仍为空——真实统计来自好友助战聚合，单账号无来源，不伪造。
- 残留（WEAK 原因，2026-11-12 跨玩家调研纠正）：该响应是**玩家自己基建最近 4 个游戏日的副手报告**（`BuildingDailyReport.cs`；`manufacture` 键是产出物品 id 如 2002/3003、`trading` 4001 龙门币、`favor` 是本账号 5 个副手的 `charInstId`+`favorChange`），数据全在本账号、单账号可完全还原——缺的是**日聚合点**而非数据源（制造产出/生产秒、贸易金条与订单数、副手信赖日增量 × 4 天环形桶，成本 M–L）。日聚合口径（`time` 是否含副产物/跨日归属、`order` 完成还是接单）需可控账号对照。

- 实施状态（第一百六十七切片，2026-11-12，WEAK→OK）：`dnExt.building.assistReport` 两层结构 `{cur:{dayStart,manufacture,trading,favor}, days:{<ts>:{...}}}`——`cur` 是当前游戏日累计（不下发），跨 04:00 后首次写/读才结算成 `days[cur.dayStart+86400]`，窗口只留 `boundary(now)` 起 -3 天；读端固定 4 桶、缺桶返回空对象/空数组（不伪造）。
- 官服受控实验（授权账号 `8c3d577f`，云端 lab 场景执行 + 每 20 分钟采样）：结算 11 份 3003 + 交付 1 单后 `getAssistReport` 响应**逐字节不变（1224B）** ⇒ 报告日内冻结、只在 04:00 结算（与实现一致）；`time=77760=18×4320`（已结算方案数 × `CostPoint`，除以有效速度）、`favor` 只列 `building.assist` 有效槽并 clamp 到 `FavorTable.maxFavor`（25570）。
- 数据源全在自身存档：制造 `settle` 的 `(itemId,count,生产秒)`、贸易 `settleSale`/`deliveryOrder`/`deliveryBatchOrder`/`accelerateOrder`（龙门币 + 完成订单数）、building tick 前后 `favorPoint` 快照（浮点叶子用 `get_f64`）。探针 `tmp/s167/probe.mjs` 82 断言、回归 s152/s157 全绿。
- 剩余偏差（不阻塞 OK）：离线跨多日只结算成 1 个桶（中间日空）；`favor.before` 取当日首次观测；官服档导入无 `dnExt` 历史 ⇒ 4 桶为空。
### MISSING-1/2 /building/sendClue、/building/sendClueAuto：跨玩家线索投递缺失
- 现状：crates/dtnext-rules/src/base/clue.rs:14-19 注释明确「无社交/好友系统，sendClue 投本玩家 receiveStock」；sendClueAuto 同样自闭。
- 后果：会客室社交闭环（送线索→对方收线索→信用/访客）不存在；客户端看得到线索在自己收件箱里增长。
- 修法（本轮最小）：保留 self-inject 作为 fallback，但 response 返回成功；在 shard 增加按 uid 的收件箱投递接口（无需完整好友系统，friend_id 直接当 uid），跨玩家场景下写入对端 receiveStock；完整好友/访问记录与 getClueFriendList/getRecentVisitors 一起排期。

## WEAK 备注（记录，低优先级）
- /building/sync：dtnext-shard/src/building.rs:22-24 刷新周期用 600s 兜底、7 天封顶的启发式（refreshed_cwt），不是官方 completeWorkTime 节奏；被动结算本身正确。
- /building/changeStrategy：不校验贸易站等级/策略解锁（参考同样不校验），策略差异在生成订单时体现。
- /building/getMeetingroomReward：一次发放并清零，与参考一致；官方 CreditFormula.Initiative/Passive 在包内为空（len=0），公式只能写死 100/100/10。
- /building/getClueFriendList、/building/getInfoShareVisitorsNum、/building/getRecentVisitors、/building/visitBuilding：无社交图，全部用好友 profiles/好友数伪造访客与好友列表。
- /building/upgradeDiyLevel：不扣资源不算等级，只刷事件边界；参考同简化，官方是否服务端算等级待证。
- 基建信赖：版本 40 起 live 路径按 04:00/16:00 生成气泡并在领取时消费；旧 WAL 的固定 +12 与 `private_related=0` 属历史重放口径，不再代表新请求。
- 招募位联动已覆盖（第二百切片）：额外招募位数 = 办公室等级；宿舍 `dorm_hireToRecAll`、办公室 `hire_spd_cost&extra` / `hire_spd&clue`、会客室 `meet_spd&clue` 与办公室全局线索速度均按该计数计算。真实档基线仍零写入。
- 中枢全局生产系数已回灌（第二百零一切片）：制造/贸易/训练加入对应房间 `buff.speed`，会客加入 `meeting.speedUp`，训练叶子随房间 speed 刷新；此前中枢字段存在但实际产出不消费，属计算链路缺口，端点判定不变。
- 中枢资源点系数已对齐（第二百零二切片）：`control_mp_bd&trade` / `control_prod_bd_spd` 按实时资源池步进；贵金属制造专用加成只作用于 `M_GOLD`；`control_prod_tra_spd` 外势/实地二选一；办公室/会客中枢速度同步进入房间效率。
- 换班时间线已修正（第二百零三切片）：修改排班/速度前先用旧 speed 推进制造、贸易、训练到请求时刻；导入训练缺 `trainingMaxPoint` 时按 `completeUpgradeTime` 完成。
- 贸易有效上限已修正（第二百零四切片）：`stockLimit` 直接作为有效订单数上限，不再被站级基础值钳回；订单上限加成导入档不再丢失。
- 训练速度与 ETA 已统一（第二百零五切片）：`maxPoint` 为基础秒数，`trainee.speed` 为有效倍率，skill `completeUpgradeTime` 按实际速度折算；速度变化后重算剩余 ETA。
- 制造排产上限已数据化（第二百零六切片）：`building_data.ManufactInputCapacity` 由 ShardWorker 缓存，实时/重放共用；缺包回退 99。
- 房间条件型速度已补齐（第二百零七切片）：同站分享、同站派系/具名干员条件与全基建派系计数按实时排班求值；`trade_ord_spd&share`、`trade_ord_spd_par`、`manu_formula_spd&bd`、`manu_prod_spd&bd` 不再漏算或无条件相加。
- 贸易全基建条件已补齐（第二百零八切片）：`trade_ord_spd&tag` 按派系设施数、`trade_ord_spd&meet` 按会客室等级、`trade_ord_spd&formula` 按制造配方种类数计算。
- 贸易订单上限技能已投影（第二百零九切片）：站级基础 + 可直接求值的技能增量写入 `stockLimit` / `buff.limit`，覆盖固定、条件具名、等级、`&limit` / `&limit&bd` / `&limit_tag` 家族。
- 动态订单上限与站内缩放效率已补齐（第二百一十切片）：`buff.limit` 驱动订单上限效率；`variable2` 以固定效率分母做房间级汇总（贸易含自身、制造排除自身），制造按配方 targets 过滤；订单上限同组按绝对增量选档并跨干员求和。真实档零写入，桃金娘+琳琅诗怀雅 0.42/limit5、锏+三名+5干员 0.54/limit9、雪雉+慕斯 0.62、雪雉+两名+30% 0.98（β 封顶35%）、槐琥三人制造 0.83。
- 制造仓容与容量缩放效率已补齐（第二百一十一切片）：干员仓库容量加成写入 `buff.capacity`；`manu_prod_spd_variable` 按 2%/格、`_variable3` 按 16 格内 1%/格且超出 3%/格折算；容量型技能不进入 variable2 固定分母，同组负生产力不再被 0 基线吞掉。真实档零写入，红云+米格鲁 0.40/14格、泡泡+火神 0.52/29格、冬时+米格鲁 0.22/16格。
- 特殊贸易效率已补齐（第二百一十二切片）：巫恋归零他人普通订单效率并按其他干员数 ×45% 计自身；赫德雷按伊内丝/W 是否进驻工作场所追加；可露希尔固定 10% 入 speed。真实档零写入，巫恋+两名 +30% 干员 0.93、赫德雷+伊内丝 0.37、赫德雷+伊内丝+W 0.43、可露希尔单人 0.11。
- 实时订单上限/订单数效率已补齐（第二百一十三切片）：市井之道按其他干员固定效率每 10% 降 1 上限，再用最终上限与库存订单数求每单 +4%/每差 +4%；variable 家族消费降上限后的最终 `buff.limit`。sync/settle/delivery 改变订单数后重建投影。真实档零写入，孑单人 4/10 单 0.41，孑+慕斯 limit=-3、stockLimit=7、速度 0.60。
- 发电站条件/无人机上限充能已补齐（第二百一十四切片）：缪尔赛思按除自身外莱茵在岗人数 ×3%（最多 5 名）追加；格雷伊异格按 `labor.maxValue/10 ×1%` 计充能并封顶 25%。真实档零写入，缪尔赛思单人 0.15、格雷伊异格单人 0.27、两人同站 0.37、缪尔赛思+白面鸮 0.18。
- 佩佩/可露希尔特殊订单已补齐（第二百一十五切片）：策略优先级 `O_DIAMOND > 佩佩 > 可露希尔`；佩佩零交付、收益 ×2，可露希尔交付 2 赤金、收益 ×3，均不改写订单周期并带 `special`。实时/WAL/换班前置推进统一带内容包。克隆档验证生成字段、maxPoint 保持及结算金币/赤金变化均符合参考。
- 违约/投资订单已补齐（第二百一十六切片）：普通订单 `<4` 且驻有 `trade_ord_law` 时标记 breach，按 `trade_ord_against` 最高档追加赤金；非违约 `>3` 时 `trade_ord_long` 追加 250/500 龙门币。Provence L1 违约后 4 赤金/2000 收益/16560 周期，龙舌兰 E2 四赤金订单收益 2500。
- 乌萨斯特饮制造仓容已补齐（第二百一十七切片）：`manu_prod_bd` 的固定 +20% 生产力入 room speed，仓库容量按每瓶 +2 格进入 `buff.capacity`。控制中枢 1 名乌萨斯学生自治团成员时，Fuze 制造站速度 0.21、容量 2。
- 暖机基座与消费方已补齐（第二百一十八切片）：工作区在岗累计、离岗/换槽清零；制造/发电 ramp 按小时折算；贸易 α/β 3h/5h 阈值切换高品质订单分布。芬 0/1/2/20h = 0.21/0.22/0.23/0.26；Bibeak 4h→2 赤金、5h→3 赤金。
- 训练教官暖机减时已补齐（第二百一十九切片）：`train_spd_reduceTime` 在教官暖机满 5h 时把本次起训 `maxPoint` 按 50% 折算，速度仍只取房间 speed。Amiya 专一 + Irene：0h/5h 完成时间 28800/14400 秒。
- 制造单次工作时长阈值已补齐（第二百二十切片）：`manu_prod_cost_min` 在 `warmupSec >= 12h` 时计入 +10% 生产力。Mcnist 作战记录公式下 0/11h 速度 0.31、12/20h 速度 0.41。
- 贸易：不对无 `next` 的旧档静态补单。基建载荷 v36 起，新常规订单用内容包 `OrderRarity` 选择概率档；概率数值仍取 PRTS，`ShopFormulas` 是空的兑换表。暖机证据边界见[基建技能逐组复核](building-skills-2026-11-22.md#仍未闭合的范围)。

## 未验证 / 风险
- BuildCost.Time：现行内容包 13 类房间各相位均解码为 0（schema 为 `long`，同结构的 `Items`/`Labor` 非空，排除 long/嵌套解码缺失），buildRoom 的 now+1s 瞬时建成因此无实际时长偏差；换包出现非零值时会直接采用。
- getClueBox 响应字段名：契约 response_layout 写 clue_box，实际 generated.rs:7613-7618 输出 box；需以真实客户端抓包确认，暂按 box 判定 OK。
- 会客室线索产出公式、贸易订单概率/周期、宿舍心情恢复、加工站心情消耗的精确官方数值，未逐一跑 prts.wiki 对照；本报告以内容包字段为准，参考实现交叉验证，标「待证」处需 wiki 或抓包补证。
- 助战报告字段形状已由本轮官服抓包验证（`manufacture` **物品 id**→{count,time}、`trading` 4001→{count,order}、`favor`→[{charInstId,favorChange:[a,b]}]）；`time=95999` ≈26.7h 说明是多条产线累计秒数，精确口径与日归属见 DEV-9 残留。
- 数值结论基于当前内容包 7b477e... 版本；换包后需重跑探针（tmp_building_probe.rs 已按纪律删除，可用 git 历史或重写）。

### 会客室访客与表情（2026-11-27）

[国服 2026 年 7 月公告](https://ak.hypergryph.com/news/9686)确认基建可使用已拥有的表情套组、留言板可展示表情。PC 2.7.71 原生模型确认好友读取只含 thisWeekVisitors 和 delta，表情响应新增 nextTs。访客与到访次数由可信跨分片访问事件产生，按国服周一 04:00 切周；名单上限、信用额和冷却取内容包，按访客每日首次到访累计周奖励，表情不产生额外信用。持久化中断可由 outbox 重试；同一秒同一对账号的访问重试不计两次。

可在 dtnext.toml 的 [building_emoji_catalog] 配置「表情 ID = [允许的解锁物品 ID]」；空列表表示基础表情，未列入的表情拒绝。客户端资源中的完整表情目录不在当前服务端内容包，省略时只做合法 ID、好友、实际到访和冷却校验，不声称已校验套组归属。历史存档只有总计而无逐条访问记录的部分不伪造名片。

## 基建 PushMessage（PC 2.7.91）

基建注册表六项均接入。换班、休整、音乐载荷对照 2024-12-15 与 2025-01-22 官服响应；其余使用 PC 2.7.91 的消息 DTO 和当前内容包规则。基建机制交叉参照 [PRTS r440697](https://prts.wiki/w/罗德岛基建?oldid=440697)，实际数值仍取内容包。

| 消息 | 触发与回包 | 载荷 |
| --- | --- | --- |
| `buildingBatchChangeWorkChar` | 批量换班实际变动，随操作响应 | `{num}` |
| `buildingBatchRestChar` | 批量清岗或安置入宿，随操作响应 | `{num}`（清岗数加安置数） |
| `buildingAssistFullFavor` | 当前基建副手消费 assist 气泡并首次跨到信赖上限，单领和全领均随操作响应 | `{charInstId}` |
| `buildingUnlockMusic` | 内容包默认音乐或已拥有背景附赠音乐从未解锁转为解锁；默认与背景分别分组 | `{musicIdList}` |
| `buildingUnlockWorkshopFormula` | 加工配方首次满足已有的房间与星数条件 | `{alert:[{text,param}]}` |
| `buildingRecyclePoolUpdate` | 已观察过的回收站从一个非空奖池切到另一奖池 | `{newPoolId}` |

后三类由账号全量或推送轮询交付，使用真实音乐状态、已解锁配方和回收房间的奖池投影；首次观察时，现存配方及回收奖池只建立基准。隐藏分区只保存已观察状态，不存通知，不在 WAL 重放期间发送。加工提示文案是本地中文文案，尚无同版本官服样本确认原文或原生客户端实机表现。
