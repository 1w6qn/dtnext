# 卫戍协议：HTTP、战斗 Socket 与原生界面对照

取证基线：Windows 2.7.91、资源 `26-11-13-06-34-18-84612175`、规程 V3_1。HTTP 输入输出按当前 DoctorateNext 契约及实现；“静态”不是官方服实测。预期 UI 是输出的消费位置，不表示单靠一次 HTTP 200 就能出现该界面。空的 `pushMessage` 不应推断为获得提示。全仓定位见 [路由索引](client-route-index.csv)。

## 当前客户端 `/autoChessPerm/` HTTP 路由

各行的完整请求字段、响应布局、请求/响应类型和 Rust 行号见 CSV；这张表列出决定界面行为的字段。代码锚点的 C# 方法来自 PC 2.7.91 的本机元数据，注明「候选」的尚未确认原生调用或结果消费。CSV 的 `native_pc_2_7_91_literal_references` 来自与此次实测相同版本的程序：670 条契约路径能在原生字面量找到，668 条还能定位到引用的客户端方法。方法可能只是构造路径或注册服务，不等于已观察到点击和渲染。共同服务端入口为 [autochess.rs](../../crates/dtnext-net/src/server/multiplayer/autochess.rs)，活动状态在 [season.rs](../../crates/dtnext-rules/src/multiplayer/autochess/season.rs)，对局状态在 [simulation.rs](../../crates/dtnext-rules/src/multiplayer/autochess/simulation.rs)。

| 后缀 | 原生触发 / 前提 | 主要输入 → 输出及 UI | 证据 / 客户端代码 |
|---|---|---|---|
| syncInfo | 进入卫戍协议终端；部分从战斗返回/跨日重刷 | `actId → battleInfo, changed, diyChanged, playerDataDelta`；有在途局时，终端用 `battleInfo.modeId` 查模式类型并选择「继续模拟」或「断线重连」；棋池用变化标记刷新 | PC 200；`ActAutoChessActivityController._SendSyncInfoRequest/_HandleSyncInfoResponse`。PC 2.8.01 `ActAutoChessEntryViewModel.RefreshPlayerData` 与 `ActAutoChessEntryGameStartPlugin._RefreshButtonStatus` 确认单人入口判定，规程极速也属于单人模式 |
| getSceneInfo | 终端有有效在途局，点「继续模拟」或「断线重连」；联机放弃也会先取场景票 | `actId, gameId → result, sceneId, address, token`；有效票进入场景连接，返回成功不代表地图已进入首轮 | 原局重连 PC 200；直引：`AutoChessPrepareController.ReconnectBattle` 0x2807b00、`ActAutoChessActivityController._RequestMultiGameGiveUp` 0x2fbc3b0 |
| quitGame | 终端单人结算流程，或服务端要求场景匹配的终止；不是左上角暂离 | `activityId, gameId → result, battleInfo`；新在途局进入待结算状态，或清空尚未开战的房间；错误 ID 保留原局 | 服务端静态；直引：`ActAutoChessActivityController.OnSingleGameSettle` 0x2fb9290；单人永久放弃的确切路径按版本复核 |
| setChessPoolDeploy | 棋池调整后保存 | `actId, chessPool → playerDataDelta`；刷新启用的棋池及已选框 | 静态；`AutoChessDeployMainState._SendSaveDeployRequest` |
| setChessPoolDiyChar | 棋池自定义干员选定后确认 | `actId, diyChessPool → playerDataDelta`；更新自定义槽干员、配置和模型 | 静态；直引：`AutoChessDeployDiyLineupState._SendSetChessPoolDiyCharsRequest` 0x284fac0 |
| removeChessPoolChar | 确认移除可管理的自定义槽配置 | `actId, chessId → playerDataDelta`；棋池槽清除或恢复为未选 | 静态；直引：`AutoChessDeployQuickAssistState._OnItemCardCancelClick` 0x286d310；禁用条件待核 |
| getFriendCharAssistList | 棋池的「选配助战」，按目标干员打开可借列表 | `actId, charId → assistList`；渲染借用者、皮肤和技能；空列表显示暂无助战 | 原生实测卡涅利安和黑键能显示各自正确卡片；直引：`AutoChessFriendAssistPlugin.FetchAssistData` 0x286df00；共享卡片 `CommonFriendAssistItem.Render` |
| setChessPoolAssist | 助战卡片「借用」或已借槽取消 | `actId, assistChessId, assistUid → playerDataDelta`；选用显示借用并登记助战配置，取消恢复自有槽 | 原生实测黑键借用、取消均 200 且存档相符；直引：`AutoChessFriendAssistPlugin.ApplyAssistChoose` 0x286db90 |
| startGuideBattle | 进入教学关卡并开始原生战斗 | `activityId, stageId → result, battleId`；成功后进入教学加载；不产生普通模拟的分组选择 | 静态；直引：`AutoChessStartTrainingBattleServiceConfig.get_serviceCode` 0x28285b0 |
| finishGuideBattle | 原生教学战斗结束 | `activityId, data?, battleData? → 结算字段与变更`；教学完成、解锁/返回取决于更新后的标记；不能从 200 推断奖励 | 直引：`AutoChessUtil._DoBattleStart` 0x2835130；教学回调实际 UI 待核 |
| createTeam | 单人选定模式启动，或联机创建房间 | `activityId, modeId, matchOpt, matchFlag → result, team`；拿到房间票，连接后才到开局情报/房间 | 服务端协议验证；直引：`AutoChessPrepareController.CreateTeam` 0x2805a40 |
| joinTeam | 输入有效房号或接受联机邀请 | `activityId, teamId → result, team`；连接成功后才出现成员与准备按钮 | 静态；直引：`AutoChessPrepareController.JoinTeam` 0x2805fa0 |
| startMatch | 终端走直接匹配入口；房内队长匹配也可能走 Socket | `activityId, option → result`；开始等待，不能把该返回当作匹配成功 | 静态；直引：`AutoChessSoloMatchingDialog._CreateMultiSoloMatchStartRequest` 0x289d8f0；区分房间内 Socket 匹配 |
| queryMatch | 排队过程中查询状态，或取消/离开 | `activityId, needLeave → result, team`；等待、撤销或得到下一步房间票 | 静态；直引：`AutoChessSoloMatchingDialog._CreateMatchQueryRequest` 0x289d590 |
| report | 从联机成员相关界面选择举报原因并确认 | `activityId, uid, reasons → 通用回包`；成功/失败提示由原生弹窗处理，没核验具体文案 | 直引：`AutoChessSettleGameTeamViewModel.GenReportPanelInputParam` 0x28e2540 |
| multiBattleStart | 战斗票有效、客户端开始加载对局场景，重连也可触发 | `activityId, sceneId → result, battleId`；登记本次战斗；进休整还需 TCP 303/302 | PC 200 且后续原生计划实测 44 条；直引：`AutoChessStartMultiBattleServiceConfig.get_serviceCode` 0x28283d0 |
| multiBattleFinish | 客户端结束战斗场景并上传战报；不是普通回合完成 | `activityId, sceneId, data?, battleData? → 通用战斗结束结构`；错误可打断回到结算流程，奖励和赛季记录不靠此接口发放 | PC 两次退场回调返回 400（22:18:05、22:30:52 UTC+8，未捕获正文），随后 `syncInfo`、`getSceneInfo`、`multiBattleStart` 均为 200。现代单人场景已开始、场景 ID 相符且已入 `paused` 时，此回调只确认退场，不设置 `finishedLog`、不结算、不发奖。其余阶段仍经 `validate_finish_report` 校验；新实现的原生退场待复测。直引：`AutoChessUtil._DoBattleStart` 0x2835130 |
| settleGame | 进结算状态；已结束的旧局也可在终端进入结算；放弃是另一路 | `activityId, quitBattle → result, gameSettleData, delta`；显示回合、得分与奖励；普通请求不结算仍暂停的局 | PC 重连后实测 200、模拟完成及分数；`AutoChessSettleGameState._SendSettleGameReq/_OnSettleGameProceed/_LoadFromSettleData` |
| settleLike | 联机结算选择给其他玩家点赞；TCP 也有点赞帧 | `activityId, uid → delta/pushMessage`；按钮/点赞状态随结果更新，未核验具体客户端分支 | 静态；`AutoChessPrepareController._EventOnSettleGameLikeOther/_HandleSceneSettleLikeRet` |
| getGoodList | 打开卫戍协议商店或刷新轮换 | `shopId → data, nextSyncTime`；构建商品列表及刷新边界 | 静态；模板商店，具体控件待核 |
| buyGood | 有效商品和数量，确认兑换 | `shopId, goodId, count → itemList, delta`；更新余额、库存、拿到物品；原生弹窗待核 | 静态；模板商店 |
| recvAccumulativePrize | 兑换累计进度达到可领取档位并操作领取 | `shopId → itemList, delta`；清除可领取状态、刷新累计进度 | 静态；模板商店奖励入口待核 |
| chooseSkin | 模拟皮肤选择页确认已拥有皮肤 | `skinId → delta`；保存当前皮肤，进入/刷新界面读取新选择 | 直引：`AutoChessVariantSkinListState._SendChooseSkinRequest` 0x29147c0 |
| chooseSkinVoice | 模拟皮肤语音选项确认已开放语种 | `skinId, voiceLan → delta`；保存语音选项，预览是否即时播放待核 | 直引：`AutoChessVariantSkinVoicePreviewState._SendChooseSkinVoiceRequest` 0x292b8f0 |

旧版 `/activity/autoChess/` 和 `/activity/autochessSeason/` 以及校验服别名见 CSV，不能把规程的 UI 按钮和状态直接套到旧赛季。例如老式 `buy/freezeStore/roundBattleFinish` 是 HTTP；规程的对应操作使用 Socket。旧版 `quitSingleGame` 是永久放弃路径，不是 `372` 暂离。

## 关键战斗 Socket 链（不是 HTTP 路由）

服务端代码：[codec.rs](../../crates/dtnext-net/src/autochess/codec.rs)（解包和 ID）、[transport.rs](../../crates/dtnext-net/src/autochess/transport.rs)（派发）、[projection.rs](../../crates/dtnext-net/src/autochess/projection.rs)（客户端状态输出）。

| 客户端动作 / 条件 | 输入 → 输出 | 客户端代码 / 界面 |
|---|---|---|
| 房间票已获取 | 5(join) → 6(join result), 802(team status) | `AutoChessServiceMode.OnTeamStatusChanged`；开局情报再解锁选项 |
| 开局情报已出现 | 829(组 ID) → 802(`currentOptionId, bannedOptions`) | `AutoChessPrepareController._EventOnChooseBondGroup/_RequestChooseBandGroup`；显示两组核心及共用附加盟约禁用项 |
| 确认情报 → 策略 → DIY | 807(确认), 809(策略), 831(DIY 就绪) → 802，同一房间逐阶段推进 | `_EventOnEnemyAssignReady/_RequestChooseBand`，`AutoChessDiyChooseState._SendReadyRequest`；隔离服务实测策略被接受，不代表每个原生策略卡已跑过 |
| 战斗连接完成、地图加载好 | 300(全量场景) 后，303(客户端真实轮次敌波) → 302(准备) | `AutoChessDataBridgeMultiPlayer._ReqLoadingReadyUp`；原生 44 条计划已通过，标题离开后进入商店。只看到 HTTP 成功而没进图时优先看此链 |
| 回合准备 | 307(准备), 315/317/319/321(商店刷新/购买/冻结/升级), 327(移动) → 302/306/354/320/328 等 | `AutoChessDataBridgeMultiPlayer.ReqPrepareReady/ReqShopRefresh/ReqBuyChess/ReqShopFrozen/ReqShopUpgrade/ReqMoveChess`；影响准备按钮、货架、金币、冻结标记和棋盘。PC 规程单人极速第 9 回合（boss_3）：客户端转换函数将作战格 (19,6) 编码为 (4,6)，整备区仍用原索引。服务端仅在现行单人领袖图把有效上行相对格换回绝对格，再执行占格、部署人数等原校验；下发仍用绝对坐标 |
| 原生普通战斗结束 | 311(回合、漏怪/战报) → 302(下一阶段) | `AutoChessDataBridgeMultiPlayer._ReqSelfBattleFinish`；更新生命、结果和回合，实际原局已通过第 3 回合 |
| 准备阶段从左上角确认「暂离」 | 372(无业务参数) → 原局存为 `paused`，当前连接收到 110（退出原因 7）；再次进入收到 300（暂离相位 9） | PC 2.8.01 `AutoChessDataBridgeMultiPlayer.ReqPauseSingleMode` 在发包前标记主动暂离。110 经 `AutoChessBattleServer._HandlePlayerKicked` 0x29e3930 送到 `AutoChessBattleUIController._HandleServerLost` 0x29fb4a0，原因 7 直接退场。此前发送结算相位 7，会进入结算退场流程。原生 UI 退回终端待复测 |
| 重连时确认恢复 | 374(无业务参数) → 302(同回合准备) | `AutoChessBattleUIController._HandleTabSingleResumeDialog` 0x2945100 → `ReqResumeSingleMode`；隔离端到端验证不重开、不结算、不跳回合 |
| 局内永久放弃 | 105(放弃) → 302(结算) | `AutoChessBattleUIController._HandleTabGiveUpDialog` 的 `ReqGiveUp` 分支，并非暂离；不要在正在保留的那局用这个验证 |

### 策略目录与解锁状态

`AutoChessBandChooseViewModel._BuildBandModels`（0x2841150）读赛季目录并筛选；`AutoChessUtil.IsBandUnlocked`（0x282f970）读 `PlayerAutoChessPerm.band` 的正整数标记。`SeasonInfo.band` 是当季策略进度，不等于解锁。复现时前者为空、后者有 61 条，默认策略也全锁。修正只初始化有明确无条件配置的 16 项，保留既有进度，不授予通关。

## 2026-12-14 离线回归：规程的暂离与续局

PC 2.8.01 内容包 `bd798852` 对应 `act3autochess`，规程有 `V3_1`、`V3_1_1` 两段。按开放次数称为「第 4 次」不意味着有 `act4autochess` 或 V4 协议。

旧实现的常驻 `syncInfo` 不使用当前请求可达的监听地址，重启后仍会带出上次的端口；无监听时 `getSceneInfo` 也会成功返回旧地址。现在显式同步按当前监听刷新单人局和联机席位；没有可用地址时隐藏队伍入口、保留在途状态，取场景票返回 HTTP 503。异包旧大厅不重新发布。只验证了这个可复现的缺陷，不推断每次客户端掉线都由它引起。

| 范围 | 合成存档及本地回环结果 | 不代表 |
|---|---|---|
| 两段 × 21 种独立模拟 | 主线达标、指定模式解锁，按资源生成回合，合成敌人和战报。特殊准备 104、休整 578、战斗 578 次暂停，存储往返、同步、取票、加载与继续均保持原相位及轮次。另跑 42 局普通领袖帧、终帧重传、结算后冷读和重复结算，均无重复结算写入 | 自然解锁、原生战斗、隐藏领袖 |
| 第 6 轮休整暂离 | `V3_1_1 / mode_single_20` 在两个独立进程中先后运行。每次先无监听再切换三个本地临时监听；错局取票返回 6。旧连接连续发送 372、105 后收到 110(7) 和 EOF，保留原局；新连接 300(9,6) → 303 → 374 → 302(3,6)，冷重启后 307 → 302(4,6) → 311 → 302(3,7)，同步确认同局第 7 轮 | 原生按钮文字、实际断线归因或客户端点击验收 |
| 两段 × 4 种同盟模拟 | `funny / normal / hard / abyss` 各自建房，无监听时隐藏，切换两个监听后均保留原队伍，重复同步并实连收到 6、802 | 多人整局、匹配与跨组领袖 |
| 教程 | 从两段表中读取训练关，8 组开始、重试复用同一场次、非法关卡拒绝 | 教程战斗和结算 |

### 规程独立模拟：战斗里的禁用盟约

PC 2.8.01 声明区分全局 `AutoChessBattleAllStateSyncData.bannedBonds` 和个人 `AutoChessBattlePlayerStaticInfo.bannedUnits`，另有 `selfBannedUnits`、`_BuildBondOptionsFromBattle(List<BannedUnit>)`。全局名单包含模式本身的禁用项，不能当作玩家选择的禁用组。例如极速样本全局 14 项、个人 6 项。

修前在两段规程的第 20 级，各切换两种选项，802 情报里各有 7 条盟约、54–58 个关联棋子标识。策略选定后过滤棋池导致自选阶段标识变化；300 全量快照则始终写出空的个人名单。现在先固定过滤前两组选项，自选继续使用原清单，进战与重连只写所选组。旧局若没有标识快照，只恢复已知盟约，不用当前棋池猜历史编号。

本地解码对照：两段 × 21 模式 × 2 组选项共 84 例，含 18 例全局禁用「精准」。802 情报、802 自选、300 首帧、读档重连和继续的所选清单一致；去掉新字段后仍能还原盟约。另以旧版第 6 轮合成存档走 HTTP + TCP，进程重启前后均收到 7 条个人禁用项，能推进第 7 轮。以上只验服务端与消息，不证明客户端已显示入口。

### 2026-12-15 同盟规则整局补验

同一内容包，两段规程 × `funny / normal / hard / abyss` × 2、3、4 人，合成 24 局、72 个席位，均进入终局并完成逐人结算。以下是进程内规则与编码验证，不是多客户端联机测试：

- 建房、入队、准备、情报、策略超时选择、自选、加载。规程扩展使用房主就绪开局，按打乱后的实际座次关联领袖操作。
- 共 180 次特殊准备队列推进、336 次休整、312 次普通战斗、24 次联防和 24 次领袖战。首轮固定一个席位漏怪触发联防；特殊准备走超时分支；逐席领取场景票，阶段间恢复房间序列化副本并检查各席 300 消息可编码。
- 普通战报及各席领袖动作重传不改变修订号；各席按单人份额共同扣完总生命。逐席结算后重新读取合成玩家存档，重复结算返回原结果且不再改写。
- 未覆盖真人匹配、网络乱序、隐藏领袖、跨组转移以及原生客户端的实际显示与操作。

## 判定标准

- **已实测**要同时有原生客户端操作线索、完整路由或消息、业务结果、可观察 UI 或写回。只有 HTTP 200 不够。
- **静态**只证明源码分支、类型、字段或处理器。无原生调用引用、只猜到同名类型、旧版本才存在，均不算已证实可触发。
- **无直接 UI**与**待验证**是两件事。会话、同步、战斗票据、纯埋点通常先改变客户端状态；应指出后续谁消费，而不是虚构按钮。
