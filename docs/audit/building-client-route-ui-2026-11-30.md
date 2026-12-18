# PC 客户端路由复核（第四批）：基建

范围：当前契约的 **65 条已实现、玩家认证、POST /building/** 路由。历史 PC 国服 2.7.91 审计累计见到 65/65 条路由，不等于 65 个按钮均正向闭环。本批只读核对 [契约](../../contracts/endpoints.json)、[历史客户端记录](pc-client-routes-2026-11-28.md#基建)和当前源码，未改变玩家、服务器或运行态。原生方法/RVA 取自 [PC 路由索引](client-route-index.csv) 的二进制路径引用；未定位并不表示客户端不调用。

- 证据 **UI**：旧 PC 使用相关控件，见业务结果或模型变化；**原生请求**：由原生请求对照验证，未保证按钮正向闭环；**HTTP**：仅证明到达或部分字段／DTO 未证；**混合**：旧观察有差异或正对照与实际按钮不一致；**旧失败**：仅历史负例，当前源码有变；**缺口**：当前源码明确返回占位数据。均不等同于本轮重新实测。
- 下表每条路径都省略共同前缀 /building/。`?` 表字段可选，`/` 表别名，`Δ` = `playerDataDelta`。请求以当前 Rust 解析契约为准；对象模式的「可空」允许 JSON null，「可省」允许空 body，「必对象」要求对象。「未消费」指分支不读业务 body。字段可被 wire 接收不代表满足业务逻辑。响应的 HTTP 200/202 不等于实际生效；看业务字段、资产／状态差分和客户端表现。

## 建造、装扮与施工

| 路由 | 原生触发、门槛和表现 | 请求 → 响应（成功 HTTP） | 客户端证据／原生引用 | Rust |
| --- | --- | --- | --- | --- |
| `sync` | 进基建和相关入口，推进时间并同步 building 状态，待办和设施据此刷新。 | 不读业务 body → `ts, Δ` (200) | **UI**；`Torappu.Building.BuildingServiceUtil.SendSyncService @ 0x3eead60` | [入口](../../crates/dtnext-net/src/server.rs#L1046) |
| `buildRoom` | 建造模式选已清理空位与房型；布局、解锁和资源检查后入施工。 | 必对象 `roomSlotId:string, roomId:string` → `Δ` (200) | **UI**；`Torappu.Building.UI.Float.BuildingFloatArchitectureState._RoomBuildConfirmed @ 0x411bbe0` | [入口](../../crates/dtnext-net/src/server.rs#L1112) |
| `upgradeRoom` | 选择已建房间升级；校验中枢、前级、施工状态和费用；原生进入施工。 | 必对象 `roomSlotId:string, targetLevel:int` → `Δ` (200) | **UI**；`Torappu.Building.UI.Float.BuildingFloatArchitectureState._RoomLevelupConfirmed @ 0x411c980` | [入口](../../crates/dtnext-net/src/server.rs#L1129) |
| `completeUpgradeRoom` | 到时点完工；目标槽在建且到期，接受存档等级或客户端传 +1；刷新容量。旧按钮 +1 被拒，定向请求成功。 | 必对象 `roomSlotId:string, targetLevel:int` → `Δ` (202) | **混合**；`Torappu.Building.BuildingServiceUtil.SendUpgradeComplete @ 0x3eeb040` | [入口](../../crates/dtnext-net/src/server.rs#L1146) |
| `degradeRoom` | 建造图选降级并确认；合法目标且无冲突，改等级容量，按规则返还；旧材料余额需复核。 | 必对象 `roomSlotId:string, targetLevel:int?` → `payback, Δ` (200) | **混合**；`Torappu.Building.UI.Float.BuildingFloatArchitectureState._RoomTeardownConfirmed @ 0x411d0b0` | [入口](../../crates/dtnext-net/src/server.rs#L1163) |
| `cleanRoomSlot` | 建造界面选未清理格并确认；真实布局格、楼层/中枢、相邻性与成本，成功后持久化空施工槽。旧 UnknownRoomSlot 样本待复测。 | 必对象 `roomSlotId:string` → `result, Δ` (200) | **旧失败**；`Torappu.Building.UI.Float.BuildingFloatArchitectureState._RoomCleanConfirmed @ 0x411c430` | [入口](../../crates/dtnext-net/src/server.rs#L1251) |
| `changeBGM` | 基建音乐选曲；有效可用曲目，原生读到 inUse。 | 必对象 `musicId:string` → `Δ` (200) | **原生请求**；`Torappu.Building.UI.Meeting.BuildingMusicPlayerHomeState._OnSetBgmBtnClicked @ 0x40d34d0` | [入口](../../crates/dtnext-net/src/server.rs#L1180) |
| `setPrivateDormOwner` | 活动室邀请有效干员；房间归属与干员私室列表更新。 | 必对象 `slotId:string, charInsId:int?, charInstId:int?` → `Δ` (200) | **UI**；`Torappu.Building.BuildingServiceUtil.SendSetPrivateDormOwner @ 0x3eea170` | [入口](../../crates/dtnext-net/src/server.rs#L1230) |
| `changeDiySolution` | 装修页保存布置；房间、家具库存/占用有效；旧样本预览氛围与同步存在偏差。 | 必对象 `roomSlotId:string, solution:json` → `Δ` (200) | **UI**；`Torappu.Building.DIY.FurnitureSaver.SaveFurniture @ 0x3f102f0` | [入口](../../crates/dtnext-net/src/server.rs#L1748) |
| `saveDiyPresetSolution` | 装修预设栏命名保存；需合法方案；旧 UI 成功提示但十格仍空，当前键/编号需同槽复测。 | 必对象 `solutionId:int?, roomType:string?, name:string?, thumbnail:string?, solution:json` → `Δ` (202) | **混合**；`Torappu.Building.DIY.FurniturePresetManager.SetPreset @ 0x3f0f970` | [入口](../../crates/dtnext-net/src/server.rs#L1725) |
| `changePresetName` | 装扮预设改名（另兼容排班字段）；目标已保存且名字合法；旧公开键不动不等于显示名不变。 | 可省对象 `solutionId:int?, name:string?, slotId/roomSlotId:string?, presetName:string?` → `Δ` (202) | **原生请求**；`Torappu.Building.DIY.FurniturePresetManager.RenamePreset @ 0x3f0f6a0` | [入口](../../crates/dtnext-net/src/server.rs#L1703) |
| `getThumbnailUrl` | 装修方案预览读取当前玩家保存的缩略图；按方案顺序回传，无缩略图的位置回空字符串。 | 可省对象 `solutionId:int[]?` → `url:string[], Δ` (200) | **旧缺口已修，隔离 HTTP 验证**；`Torappu.Building.DIY.UI.DIYPresetPanel.Render @ 0x3f58f60` | [入口](../../crates/dtnext-net/src/server.rs#L1601) |
| `upgradeDiyLevel` | 装修等级对应动作；历史只确认 event.building 改变，观察器 DTO 未通过。 | 可省对象 `{}` → `Δ` (202) | **HTTP**；RVA 未定位 | [入口](../../crates/dtnext-net/src/server.rs#L1615) |

## 制造、贸易、回收、加工与训练

| 路由 | 原生触发、门槛和表现 | 请求 → 响应（成功 HTTP） | 客户端证据／原生引用 | Rust |
| --- | --- | --- | --- | --- |
| `buyLabor` | 「急速充能」确认；校验报价、理智与无人机上限；扣理智加无人机。 | 可省对象 `buyCount:int?, costAp:int?, ts:int?` → `Δ` (200) | **UI**；`Torappu.Building.UI.BuyLaborState.SendCurrentBuy @ 0x4013ca0` | [入口](../../crates/dtnext-net/src/server.rs#L1213) |
| `settleManufacture` | 制造站收取/待办一键收获；结算可收产物和可补货计划，库存与待办变化。 | 可空对象 `roomSlotIdList:string[]?, supplement:int?` → `supplement, Δ` (200) | **UI**；`Torappu.Building.BuildingServiceUtil.SendSettleManufact @ 0x3eea370` | [入口](../../crates/dtnext-net/src/server.rs#L1058) |
| `changeManufactureSolution` | 制造站改配方/数量确认；有效配方和计划，空配方+0明确取消；旧点击失败，定向请求配方1成功。 | 必对象 `roomSlotId:string, targetFormulaId:string, solutionCount:int` → `change, Δ` (200) | **混合**；`Torappu.Building.UI.Manufact.BuildingManufactHomeState._SendConfirmFormulaChangeService @ 0x40e2080` | [入口](../../crates/dtnext-net/src/server.rs#L2059) |
| `accelerateSolution` | 制造站确认加速；有效槽、可加速计划和足额无人机；先增待收，未直接发库存。 | 必对象 `slotId:string, cost:int?` → `Δ` (202) | **UI**；`LaborAccelPlugin.OnConfirm @ 0x40e4190` | [入口](../../crates/dtnext-net/src/server.rs#L1790) |
| `changeStrategy` | 贸易站切换策略；有效设施及策略，原生退出弹层后模型更新。 | 必对象 `slotId:string, strategy:string` → `Δ` (200) | **UI**；`Torappu.Building.UI.Trading.BuildingTradingNegotiationState.DismissSelf @ 0x4066d00` | [入口](../../crates/dtnext-net/src/server.rs#L1631) |
| `changeSaleSolution` | 贸易站方案设置；有效房间和策略对应计划；模型订单上限更新。 | 必对象 `roomSlotId:string, stockIndex:int?, targetFormulaId:string?, solutionCount:int?` → `Δ` (202) | **原生请求**；`Torappu.Building.UI.Shop.BuildingShopHomeState._SendConfirmFormulaChangeService @ 0x409df30` | [入口](../../crates/dtnext-net/src/server.rs#L1649) |
| `settleSale` | 贸易站批量结算指定设施；按可交订单和资源，订单及资产同时变化。 | 必对象 `roomSlotIdList:string[]?` → `Δ` (202) | **UI**；`Torappu.Building.BuildingServiceUtil.SendSettleShop @ 0x3eeab70` | [入口](../../crates/dtnext-net/src/server.rs#L1267) |
| `deliveryOrder` | 贸易站交付成品订单；不指定 orderId 走默认，需有实物，扣赤金增龙门币。 | 必对象 `slotId:string, orderId:int?` → `Δ` (200) | **UI**；`Torappu.Building.UI.Trading.BuildingTradingHomeState._OnFinishOrder @ 0x4065fe0` | [入口](../../crates/dtnext-net/src/server.rs#L1283) |
| `deliveryBatchOrder` | 待办一键交付指定设施；有可交订单、成本足，读 delivered 和资产差分。 | 必对象 `slotList:string[]` → `delivered, Δ` (200) | **UI**；`Torappu.Building.BuildingServiceUtil.SendDeliveryBatchOrder @ 0x3ee91c0` | [入口](../../crates/dtnext-net/src/server.rs#L1301) |
| `deleteOrder` | 贸易站确认删除指定真实订单；仅移除，不交付、无资产回报。 | 必对象 `slotId:string, orderId:int` → `Δ` (202) | **UI**；`Torappu.Building.UI.Trading.BuildingTradingHomeState._SendDeleteOrderService @ 0x4066900` | [入口](../../crates/dtnext-net/src/server.rs#L1667) |
| `accelerateOrder` | 贸易站确认无人机催单；有效贸易槽、正在生成且报价匹配，读扣减和进度。 | 必对象 `slotId:string, orderId:int?, cost:int?` → `result, Δ` (202) | **UI**；`LaborAccelPlugin.OnConfirm @ 0x4070770` | [入口](../../crates/dtnext-net/src/server.rs#L1318) |
| `settleRecycleRoom` | 回收站收已完成产物，清待收列表并见获得物资。 | 必对象 `roomSlotIdList:string[]` → `rewards, Δ` (200) | **UI**；`Torappu.Building.BuildingServiceUtil.SendSettleRecycle @ 0x3eea870` | [入口](../../crates/dtnext-net/src/server.rs#L1076) |
| `boostRecycleRoom` | 回收站选材料二次确认；材料/数量/库存与内容包效力，PC 见 +50%。 | 必对象 `roomSlotId:string, costItemList:json` → `Δ` (200) | **UI**；`Torappu.Building.BuildingServiceUtil.SendBoostRecycle @ 0x3ee8700` | [入口](../../crates/dtnext-net/src/server.rs#L1092) |
| `workshopSynthesis` | 加工站选配方和数量；按材料、金币及适用的加工位/心情判断，成品已见获得弹窗。 | 必对象 `formulaId:string, times:int` → `results, Δ` (200) | **UI**；`Torappu.Building.UI.Workshop.BuildingWorkshopModel._WorkAsSynthesis @ 0x403f690` | [入口](../../crates/dtnext-net/src/server.rs#L1910) |
| `workshopDecomposition` | 加工站按数量分解未占用家具；库存充分，返家具零件。 | 必对象 `furniId:string, times:int` → `Δ` (202) | **UI**；`Torappu.Building.UI.Workshop.BuildingWorkshopModel._WorkAsDecomposition @ 0x403f390` | [入口](../../crates/dtnext-net/src/server.rs#L1685) |
| `upgradeSpecialization` | 训练室确认干员/技能/等级；前置、材料与席位有效；扣材进入训练，不提前提升专精。 | 可省对象 `charInstId:int?, skillIndex:int?, targetLevel:int?` → `Δ` (202) | **UI**；`Torappu.Building.UI.Train.BuildingTrainingConfirmState.OnUpgradeConfirmClick @ 0x404cd70` | [入口](../../crates/dtnext-net/src/server.rs#L1808) |
| `completeUpgradeSpecialization` | 训练室点「训练完成」；已到期、技能未达上限；提升专精并清目标，专二正对照已验证。 | 可省对象 `{}` → `Δ` (202) | **UI**；`Torappu.Building.UI.Float.BuildingFloatTrainingState.OnUpgradeFinish @ 0x413ef30`；`Torappu.Building.UI.Train.BuildingTrainingState.OnUpgradeFinish @ 0x4050590` | [入口](../../crates/dtnext-net/src/server.rs#L1826) |

## 驻员、候补队列与信赖

| 路由 | 原生触发、门槛和表现 | 请求 → 响应（成功 HTTP） | 客户端证据／原生引用 | Rust |
| --- | --- | --- | --- | --- |
| `assignChar` | 选驻员并确定；检查房间容量、干员占位，原生驻员刷新。 | 必对象 `roomSlotId:string, charInstIdList:int[]` → `Δ` (200) | **原生请求**；`<>c__DisplayClass10_0.<OverrideSelectConfirmed>b__0 @ 0x405d7d0`；`Torappu.Building.BuildingServiceUtil.SendAssignCharsService @ 0x3ee80f0` | [入口](../../crates/dtnext-net/src/server.rs#L1928) |
| `setBuildingAssist` | 副手页选有效类型和干员，原生模型见目标实例换人。 | 必对象 `type:int, charInstId:int` → `Δ` (200) | **UI**；`<>c__DisplayClass4_0.<OverrideSelectConfirmed>b__0 @ 0x4148ef0` | [入口](../../crates/dtnext-net/src/server.rs#L1196) |
| `getAssistReport` | 打开「副手简报」取报告；无报告不生成奖励。 | 可省对象 `{}` → `reports, Δ` (200) | **UI**；`Torappu.Building.UI.Assist.AssistReportState._SendRequest @ 0x41344a0` | [入口](../../crates/dtnext-net/src/server.rs#L1585) |
| `batchChangeWorkChar` | 进驻总览「队列轮换」；选定或已保存候补组，原生多设施驻员变化。 | 可省对象 `roomSlotId/slotId:string?, charInstIdList/charInstIds/list:int[]?` → `Δ, pushMessage?` (202) | **UI**；`Torappu.Building.BuildingServiceUtil.SendBatchWorkRequest @ 0x3ee8530` | [入口](../../crates/dtnext-net/src/server.rs#L1945) |
| `batchRestChar` | 非工作区「干员休整」；按容量、锁位、候选分配宿舍，正例为 20 人。 | 可省对象 `charInstIdList/charInstIds/list:int[]?` → `Δ, pushMessage?` (200) | **UI**；`Torappu.Building.BuildingServiceUtil.SendBatchRestRequest @ 0x3ee8360` | [入口](../../crates/dtnext-net/src/server.rs#L1964) |
| `editLockQueue` | 进驻总览「锁定编辑」；解析设施/床位并限合法位置，影响后续换班和休整。 | 可省对象 `lockPos:json?, slotId/roomSlotId:string?, locked:bool?` → `Δ` (202) | **UI**；`Torappu.Building.BuildingServiceUtil.SendDormLockRequest @ 0x3ee9410` | [入口](../../crates/dtnext-net/src/server.rs#L1766) |
| `addPresetQueue` | 设施候补队列新增保存；房间、有效干员与预设限制；增加预设不立即上岗。 | 可省对象 `slotId/roomSlotId:string?, charInstIdList/charInstIds:int[]?` → `Δ` (200) | **原生请求**；`Torappu.Building.BuildingServiceUtil.SendAddPresetQueueForSlot @ 0x3ee78f0` | [入口](../../crates/dtnext-net/src/server.rs#L2001) |
| `editPresetQueue` | 编辑设施现有候补组；索引与干员可用，保存不即时上岗。 | 可省对象 `slotId/roomSlotId:string?, index:int?, queue/charInstIdList:int[]?` → `Δ` (200) | **原生请求**；`Torappu.Building.BuildingServiceUtil._SendBuildingEditPresetQueue @ 0x3eebe00` | [入口](../../crates/dtnext-net/src/server.rs#L2039) |
| `deletePresetQueue` | 删除设施候补模板；房间、索引有效，预设减少，不挪动在岗人员。 | 可省对象 `slotId/roomSlotId:string?, index:int?` → `Δ` (200) | **原生请求**；`Torappu.Building.BuildingServiceUtil.SendBuildingDeletePresetQueue @ 0x3ee8890` | [入口](../../crates/dtnext-net/src/server.rs#L2020) |
| `useOnePresetQueue` | 应用房间候补队列；索引和干员可调度，原生确认驻员变化。 | 可省对象 `slotId/roomSlotId:string?, index:int?` → `Δ` (202) | **原生请求**；`Torappu.Building.BuildingServiceUtil.SendBuildingUsePresetQueue @ 0x3ee8a90` | [入口](../../crates/dtnext-net/src/server.rs#L1982) |
| `gainIntimacy` | 点普通干员信赖气泡；实际可领才发，信赖到账气泡清。 | 必对象 `charInstId:int` → `Δ` (202) | **UI**；`Torappu.Building.BuildingServiceUtil.SendIncIntimacy @ 0x3ee9ba0` | [入口](../../crates/dtnext-net/src/server.rs#L1513) |
| `gainAssistIntimacy` | 点副手气泡；确有待领才发；读信赖增长和气泡，按情况推送。 | 必对象 `charInstId:int` → `Δ, pushMessage?` (202) | **UI**；`Torappu.Building.BuildingServiceUtil.SendIncAssistIntimacy @ 0x3ee99c0` | [入口](../../crates/dtnext-net/src/server.rs#L1546) |
| `gainAllIntimacy` | 待办一键收取；按普通/副手/活动室分类，实际可领才有信赖与可能推送。 | 可省对象 `{}` → `normal, assist, privateRelated, Δ, pushMessage?` (202) | **UI**；`Torappu.Building.UI.Float.BuildingFloatToDoNotifyState._SendGainAllIntimacyService @ 0x413d670` | [入口](../../crates/dtnext-net/src/server.rs#L1530) |
| `confirmPrivateDormIntimacy` | 活动室信赖气泡；有效归属且有待领，信赖增量、气泡清。 | 必对象 `charInstId:int` → `Δ` (200) | **UI**；`Torappu.Building.BuildingServiceUtil.SendIncPrivateDormIntimacy @ 0x3ee9d80` | [入口](../../crates/dtnext-net/src/server.rs#L1563) |

## 会客室、线索、访客与留言板

| 路由 | 原生触发、门槛和表现 | 请求 → 响应（成功 HTTP） | 客户端证据／原生引用 | Rust |
| --- | --- | --- | --- | --- |
| `getClueBox` | 打开线索持有/接收或刷新，读取 box 并清过期；旧原生过期接收库存归零。 | 可省对象 `{}` → `box, Δ` (200) | **原生请求**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.UpdateWaitingClue @ 0x40cddc0` | [入口](../../crates/dtnext-net/src/server.rs#L1480) |
| `getDailyClue` | 会客室每日领取；当天未领且库存有空间，线索与信用到账。 | 可省对象 `{}` → `Δ` (202) | **原生请求**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.TryFetchRoomProductClue @ 0x40ccd60` | [入口](../../crates/dtnext-net/src/server.rs#L1337) |
| `receiveClueToStock` | 接收页单领/批领；检查待领、期限与容量，库存转移并发信用。 | 可省对象 `clues:string[]?, id:string?` → `Δ` (202) | **UI**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.ReceiveAllExternalClue @ 0x40cbfe0`；`Torappu.Building.UI.Meeting.BuildingMeetingSession.ReceiveExternalClue @ 0x40cc500` | [入口](../../crates/dtnext-net/src/server.rs#L1354) |
| `putClueToTheBoard` | 自有库选有效线索上板；检查阵营位置及有效期，原生已读同一条。 | 可省对象 `clueId:string?, id:string?` → `Δ` (202) | **原生请求**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.EquipClue @ 0x40cb210` | [入口](../../crates/dtnext-net/src/server.rs#L1381) |
| `putClueToTheBoardAuto` | 点一键放置，按可用且未填阵营上板，棋盘 0→5 类。 | 可省对象 `{}` → `Δ` (202) | **UI**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.AutoEquipClue @ 0x40cacf0` | [入口](../../crates/dtnext-net/src/server.rs#L1402) |
| `takeClueFromBoard` | 点棋盘阵营线索取下；须确有该阵营；旧 delta/读回与当下画面不同，待同页复测。 | 必对象 `type:string` → `Δ` (200) | **混合**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.UnequipClue @ 0x40cd530` | [入口](../../crates/dtnext-net/src/server.rs#L1420) |
| `deleteOwnClue` | 回收实际持有且可回收的自有线索；库存减少并增信用。 | 可省对象 `clueId:string?, id:string?` → `Δ` (202) | **UI**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.RemoveClue @ 0x40cc8d0` | [入口](../../crates/dtnext-net/src/server.rs#L1438) |
| `deleteReceiveClue` | 接收线索页删除真实接收条目；旧控件未激活，原生请求证明移除。 | 可省对象 `clueId:string?, id:string?` → `Δ` (202) | **原生请求**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.RemoveClue @ 0x40cc8d0` | [入口](../../crates/dtnext-net/src/server.rs#L1459) |
| `getClueFriendList` | 赠送页查真实好友及接收情况，供选人，不发奖。 | 可省对象 `{}` → `result, Δ` (200) | **UI**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.UpdatePeers @ 0x40cd8d0` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L123) · [入口](../../crates/dtnext-net/src/server.rs#L787) |
| `sendClue` | 选自有有效线索与真实好友赠送；己方移除/加信用，对方库存新增。 | 可省对象 `friendId:string?, clueId:string?, id:string?` → `Δ` (202) | **UI**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.GiveClue @ 0x40cba40` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L33) · [入口](../../crates/dtnext-net/src/server.rs#L784) |
| `sendClueAuto` | 自动赠送重复线索；找有效赠送项与真好友，旧控件无匹配，对照请求已投递。 | 可省对象 `{}` → `Δ` (202) | **原生请求**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.AutoGiveClue @ 0x40caf80` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L57) · [入口](../../crates/dtnext-net/src/server.rs#L785) |
| `startInfoShare` | 七类有效线索齐全点「解锁线索」；不能与现有交流重叠，消耗上板线索。 | 可省对象 `{}` → `Δ` (202) | **UI**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.TryUnlockTransfer @ 0x40cd290` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L96) · [入口](../../crates/dtnext-net/src/server.rs#L786) |
| `getInfoShareReward` | 会客室自动检查到期且未结算交流，发信用并显示成果，防重复。 | 可省对象 `{}` → `list, Δ` (200) | **UI**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.TryFetchTransferReward @ 0x40ccff0` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L139) · [入口](../../crates/dtnext-net/src/server.rs#L788) |
| `getInfoShareVisitorsNum` | 进入基建取交流访客数量，取真实记录；空不代表没有好友。 | 可省对象 `{}` → `num, Δ` (200) | **HTTP**；`Torappu.Building.UI.Meeting.BuildingMeetingSession.UpdateTransferVisitNum @ 0x40cdb60` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L197) · [入口](../../crates/dtnext-net/src/server.rs#L789) |
| `getMeetingroomReward` | 进会客室取待领信用，独立于交流奖励；首领正值、重复空 DTO 观察器未解码。 | 可省对象 `{}` → `rewards, Δ` (200) | **混合**；`Torappu.Building.UI.Meeting.BuildingMeetingSession._UpdateSocialReward @ 0x40cec00` | [入口](../../crates/dtnext-net/src/server.rs#L1496) |
| `getRecentVisitors` | 进入基建或来访入口拉近期访客，不领奖。 | 可省对象 `{}` → `visitors, Δ` (200) | **HTTP**；`Torappu.Building.BuildingServiceUtil.SendGetRecentVisitors @ 0x3ee9640` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L217) · [入口](../../crates/dtnext-net/src/server.rs#L790) |
| `visitBuilding` | 访客详情或好友入口，验证好友、读取其快照与既有访客、按限额给信用；旧 202 未进场，新分支待复测。 | 可省对象 `friendId:string` → `snapshot, visitorList, rewards, notice, Δ` (202) | **混合**；`Torappu.BuildingVisitController._StartVisitProcess @ 0x1ad0dc0` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L245) · [入口](../../crates/dtnext-net/src/server.rs#L791) |
| `getMessageBoardContent` | 打开自己的留言板，显示本/上周来访、当天访问及未领信用；查询不领奖。 | 可省对象 `uid:string?, friendId:string?` → `thisWeekVisitors, lastWeekVisitors, todayVisit, weeklyVisit, lastWeekVisit, lastWeekSpReward, lastShowTs, Δ` (200) | **UI**；`Torappu.Building.UI.Meeting.MessageLeaveBoardUtil.OnGetPlayerMessageBoardRequest @ 0x40be480` | [入口](../../crates/dtnext-net/src/server.rs#L1866) |
| `getOthersMessageBoardContent` | 打开好友来访板；检查真实目标，只读其本周可见访客。 | 可省对象 `uid:string?, friendId:string?` → `thisWeekVisitors, Δ` (200) | **UI**；`Torappu.Building.UI.Meeting.MessageLeaveBoardUtil.OnGetOtherMessageBoardRequest @ 0x40be270` | [入口](../../crates/dtnext-net/src/server.rs#L1886) |
| `confirmMessageBoardReward` | 领取上周来访信用；须有未领取额度，原生见信用与结果，重复不发。 | 可省对象 `{}` → `reward, Δ` (200) | **UI**；`Torappu.Building.UI.Meeting.BuildingMessageLeaveBoardState.EventOnClickGetSocialPointReward @ 0x40af670` | [入口](../../crates/dtnext-net/src/server.rs#L1846) |
| `sendEmoji` | 给好友来访记录发合法表情；校验好友及冷却，读 nextTs 和对方记录。 | 可省对象 `friendId:string, emoji:string` → `nextTs, Δ` (202) | **原生请求**；`Torappu.Building.BuildingServiceUtil.SendSendEmoji @ 0x3ee9f60` | [社交分派](../../crates/dtnext-net/src/server/social.rs#L314) · [入口](../../crates/dtnext-net/src/server.rs#L792) |

## 本批实际发现和定向复测（审计时状态）

1. **当前缺口：装修缩略图没有查询实现。** [`getThumbnailUrl` 网络入口](../../crates/dtnext-net/src/server.rs#L1601) 解空契约对象，不读取方案编号；[分片回包](../../crates/dtnext-shard/src/player/building/workshop.rs#L157) 固定 `url:[]`。但[保存预设规则](../../crates/dtnext-rules/src/base/diy.rs#L220) 已存 `thumbnail` 字段。因此 HTTP 200 和数组可解码并不表示能出图；先核对原生确切 ID 列表、排序、URL 响应形状及缩略图上传／保存生命周期，再按已保存方案回真实 URL。
2. **当前回访回包只补了一半。** [`visitBuilding` 当前网络路径](../../crates/dtnext-net/src/server/social.rs#L245) 对真实好友读 `snapshot`，按实际发放填 `rewards`，因此旧「只有 Δ，界面留在详情」的记录不能推定为当前实现。仍固定 `visitorList:[]`、`notice:0`，即使该目标有来访记录或不同状态；字段的原生用途和能否进场须以当前构建复核，不能把旧 shard 单独的 null 分支当实际请求。应捕获「点击回访→原生场景切换→真实访客数据」全过程。
3. **房间清理和施工完工的旧负例有后续源代码改动。** `cleanRoomSlot` 旧 PC 点 slot_49 有报价，但服务返回 `UnknownRoomSlot`。当前[清理规则](../../crates/dtnext-rules/src/base/construction.rs#L448) 从布局表而不是只在玩家已有房间中找未清理格，仍会在布局不含该格、楼层锁定、不相邻或花费不足时拒绝；按 `result` 与库存／槽状态判定。[`completeUpgradeRoom`](../../crates/dtnext-rules/src/base/construction.rs#L1183) 已兼容传在建等级+1，但以已付费存档等级、真实到期时间为准。建议同布局原生复测，并对照中枢门槛、建材、无人机和最终容量。旧「制造页配方空 + 数量 0」也已有[显式取消](../../crates/dtnext-rules-base/src/manufacture.rs#L603)；这三个修法都不等于已实测现版 UI。
4. **排班和收取以差分和持久化为准。** 换班、休整、锁位要核对多房间驻员、原候补组轮转、锁床不移动和重复调用；保存候补组本身不会上岗。制造加速先增加待收，随后收取才加物品；贸易交付要同时核对消耗、收益及待办；副手/活动室与普通信赖应分别查待领和到账，不能凭 PushMessage 是否出现判发奖。[排班规则](../../crates/dtnext-rules-base/src/room.rs#L546) · [休整规则](../../crates/dtnext-rules-base/src/room.rs#L862) · [制造收取](../../crates/dtnext-rules-base/src/manufacture.rs#L394)。
5. **装修等级路由仅刷新时间戳。** 当前 [`upgrade_diy_level`](../../crates/dtnext-rules/src/base/diy.rs#L22) 只把 `event.building` 推进到下一游戏日边界，不写装修等级、经验或解锁进度。既有 PC 原生请求仅验证时间戳改动，观察器 DTO 未通过；需查原生触发的等级与读取路径，才能判断这是合理的命名遗留还是缺失等级动作。
6. **暂列历史画面差异，而非当前确认故障。** 线索取下后服务器板从五类变四类而当下 UI 仍见旧卡；先验证相同 delta 是否删除了对应键、是否受客户端缓存影响。装扮保存当下显示「成功」但十栏仍空；当前源码按数字编号写预设，不能用旧的名称键案例直接断言仍失败。装修氛围预览 990／同步 825、设施降级返还预览／库存不变也需用同一配方和构建做原生现版对照。


### 修复后核对

- 缩略图：PC 2.7.91 DTO 为 `BuildingDIYGetPresetThumbnailUrlRequest.solutionId: List<Int32>` 与 `BuildingDIYGetPresetThumbnailUrlResponse.url: List<String>`。现从当前玩家的数字预设读取保存的 `thumbnail`。隔离 HTTP 通过实际保存接口写入地址后读回，核对了多 ID、顺序、重复 ID、缺失位置、不同账号隔离及错误请求。此路由不生成/上传图片；预设没存地址仍没有缩略图，未验证 PC 图像加载、上传流程及官服缺图约定。
- 好友回访：原生 `VisitBuildingResponse.VisitorInfo` 与既有近期访客列表 DTO 的公开字段一致。现从真实好友的记录返回访客列表，在本次访问写入前读取；保持快照白名单、发奖与防重。隔离 HTTP 先制造第三账号来访，再确认访问者可以看到该记录，非好友看不到记录且不获快照；重复访问不多给信用。原生 `notice` 仅有整数声明，没有可靠值域或触发证据，保持中性 0；回访进场及通知演出未重测。
- 清理房间：在同一构建的隔离档重现旧编号 `slot_49`，现可合法清空并扣建材、增加无人机容量，重复/非法/不相邻不扣材料；通道及已有驻员状态在重启后正确保留。未操作原生 UI。
- 装修等级：2.7.71 `ServiceCode.BUILDING_DEGRADE_DIY_ROOM` 绑定 `building/upgradeDiyLevel`；2.7.91 同时有装修等级弹窗和独立的 `ROOM_REQUEST_DIY_LEVELUP*` UI 事件，但未查到这些事件如何绑定该字面路径，旧参考实现也只更新日锚。无法据此新增升/降级、消耗或删除家具规则，保持现状。
