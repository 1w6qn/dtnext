# PC 客户端路由实测（2026-11-28 至 29）

客户端为 Windows 2.7.91，资源版本为 `26-11-13-06-34-18-84612175`，内容包为 `690cf02040c4e55c69f8e2d685cd838704074584d1dc94b48aa7594b85575ea3`。服务二进制 SHA256 为 `d0289aedb4d0b35deea4ded20cf77c8ece5113a5ba962afd23f6c789567597e4`。构建自 `7fb51805` 所在工作树，包含开始前已有的服务端改动。玩家操作使用本地隔离存档。

本轮从 PC 客户端触发 23 个域的 50 条契约路由，另验证剿灭入口的客户端行为。契约登记 820 条 `implemented` 路由。域内本轮用例全部通过才标完成，历史报告保留原结论和版本。

## 启动与大厅

热更新页到达 `READY_TO_LOGIN` 后，点击「开始唤醒」对应的原生按钮 `UIRoot/panel_root/panel_finish`。点击后正常进入 `home`，`localService.synced=true`。使用原生 UI 或结构化检查逐批读取网络和 Unity 日志，全程无截图。

| 域 | 本轮实际表现 | 进度 |
| --- | --- | --- |
| `/general` | PC 进程内 UnityWebRequest 调用 `GET /general/v1/server_time`，返回 200，`status=0`、`msg=OK`、Unix 秒 `1795879922`、`isHoliday=false`。 | 本轮完成 1/1 |
| `/auth` | 同一客户端原生 GET 调用 `/auth/general/v1/server_time`，同秒返回 200，额外字段 `type=A`。 | 本轮完成 1/1 |
| `/account` | 「开始唤醒」后原生 `login`、`syncData`、`syncStatus` 均为 200，客户端进入大厅并绑定存档。玩家导航时可继续同步状态，等待期间的 `syncPushMessage` 连续三次返回 200，未打断界面。 | 本轮完成 4/4 |
| `/user` | 邮件夹具首次登录触发 `checkIn`，客户端显示「今日配给」和 2,000 龙门币。打开已签到存档的签到页显示「已签到」。 | 部分 |
| `/pay` | 登录后原生 `getUnconfirmedOrderIdList` 返回 200。 | 部分 |
| `/activity/actRewardOnly` | 从感谢庆典特别招募弹窗返回时触发 `setChoice`。选择队列 I、确认招募触发 `getReward`，揭晓银灰并显示「招募已完成」。两条路由均为 200。 | 本轮完成 2/2 |
| `/setting` | 点击设置中的「隐私模式」打开再关闭，`friendPrivate` 两次返回 200，原生模型依次读到 `false → true → false`。通过原生请求切换并还原 `perf/setLowPower`，模型读到 `true → false → true`。 | 本轮完成 2/2 |
| `/background` | 原生请求切换到 `bg_rhodes_night` 并还原到 `bg_rogue_2`，响应可按原生 DTO 解析，模型与每次请求一致。 | 本轮完成 1/1 |
| `/homeTheme` | 原生请求切换到 `tm_rhodes_night` 并还原到 `tm_rogue_4`，响应可按原生 DTO 解析，模型与每次请求一致。 | 本轮完成 1/1 |
| `/npcAudio` | 原生请求切换 `char_511_asnipe` 的语音，模型读到 `CN_MANDARIN → JP → CN_MANDARIN`，两次均 `result=0`。 | 本轮完成 1/1 |
| `/charRotation` | 界面选择「夜幕」并确认，实际发出 `updatePreset`，模型背景改为 `bg_rhodes_night`。原生请求还原背景、创建临时预设 4、改名、应用并切回 1 均成功，删除当前预设按预期返回 400。删除已切出的预设返回 200，管理读回只剩 1 和 3，PC 模型仍有 4。 | 删除增量异常 |
| `/shop` | 打开采购中心触发 `getGoodPurchaseState`。信用交易所用 `getSocialGoodList` 加载商品，购买酯原料触发 `buySocialGood`，信用 138→38，获得酯原料 ×2，并刷新列表。 | 部分 |
| `/social` | 打开好友列表、添加好友、搜索一个不存在的 UID 均触发 `getSortListInfo`，返回 200。客户端分别显示「暂无好友」和「未搜索到相关玩家」。 | 部分 |
| `/gacha` | 打开公开招募触发 `syncNormalGacha`，显示四个待聘用槽位。聘用第一格触发 `finishNormalGacha`，客户端揭晓安德切尔，显示资质凭证 +5、信物 +1。打开当前标准寻访详情触发 `getPoolDetail`，返回 500。 | 卡池详情异常 |
| `/building` | 公开招募入口触发 `sync`，返回 200。原生基建场景加载后，在待办一键收获触发 `settleManufacture`，原有 3 项的待办消失。一键交付触发 `deliveryBatchOrder`，待办 7→3，龙门币增加 49,000。一键收取干员信赖触发 `gainAllIntimacy`，返回 202，原有 7 项的待办消失。 | 部分 |
| `/mission` | 日常任务页显示四项待领取，点击全部领取触发 `autoConfirmMissions`，返回 200，客户端显示获得 500 龙门币。 | 部分 |
| `/reslock` | 从仓库打开保险库，初始列表为空。原生 `lockInventory`、`unlockInventory` 存取一个可存信物，原生库存／保险库数量依次为 `1/0 → 0/1 → 1/0`，两次 DTO 均可解析。当前种子没有满足存入条件的消耗品实例。 | 2/4 |
| `/tower` | 荒废灯塔开始保全作战触发 `createGame`，选择战地援护无人机触发 `initGodCard`，进入战术装备界面。确认离开触发 `settleGame`，回到可再次开局的入口。三条均 200。 | 部分 |
| `/sandboxPerm` | 从终端进生息演算，进入主题触发 `changeTopic` 并打开重启锚点。进入和返回关卡地图后，置顶再取消，`pinTopic` 两次 200，按钮文案读回「已添加终端 → 添加到终端」。 | 部分 |
| `/mail` | 空邮箱显示「没有新邮件」。有效发件人夹具中，`getMetaInfoList`、`listMailBox` 显示三封。详情内单封领取触发 `receiveMail`，龙门币增加 3。一键领取触发 `receiveAllMail`，再增加 12。点击「删除已读邮件」触发 `removeAllReceivedMail`，邮箱回到空列表，余额不变。五条路由均为 200。 | 本轮完成 5/5 |
| `/mailCollection` | 两次点击邮件夹均触发 `getList` 并返回 200。空存档显示空列表，带收藏 ID 的邮件领取并从收件箱删除后，邮件夹仍显示「来自塔露拉的赠礼」。 | 本轮完成 1/1 |

## 普通作战

从主页打开终端，经原生入口进入 1-7 预览，关闭代理的状态下由原生预览与编队处理函数发起普通战斗。`/quest/squadFormation`、`/quest/battleStart` 均为 200，服务日志记录 `result=0`，原生理智由 853 降到 847。原生 `BattleInOut` 已有 `main_01-07` 和非空战斗 ID。

客户端一度停在附加场景卸载，转场标志复位后仍停在编队，`inBattle=false`，加载列表只有 `home` 和 `home_add_pages`。此段 Unity 错误数为 0，未显示失败弹窗。没有重发开战，普通开战至结算未完成，`/quest` 保留部分状态。

冷启动后重新点击「开始唤醒」，在普通 1-7 预览点击「演习」，再通过原生编队按钮开战。演习的 `battleStart` 返回 200，演习券 30→29、理智保持 847，`BattleInOut` 有关卡输入。14 秒观察窗口内仍在编队，后续读回已载入 `level_main_01-07`，`isPractise=true`，运行到第 1854 帧的失败画面。寻访详情错误弹窗正覆盖战斗。确认弹窗后客户端重新登录并回到主页，未观察到 `battleFinish`。普通行动与演习各发生一次，失败结算需独立取证。

## 集成战略

从终端待办进入「萨卡兹的无终奇语」，选择普通难度并开始一局，`/rlv2/createGame` 返回 200。客户端显示「选择分队」，原生对局状态为 `INIT`，有 4 项待办、0 件藏品。

分别选择指挥分队和后勤分队并确认，`/rlv2/chooseInitialRelic` 两次均返回 200。页面仍显示「选择分队」，服务端分区保留 `GAME_INIT_RELIC`，藏品仍为空。随后用服务端待选列表中的键 `"1"` 走原生请求，DTO 解码成功，原生待办 4→3、藏品 0→1。界面点击送出的原始 `select` 值仍待确认。原生请求观察器已还原。

回到主题入口后选择放弃，`/rlv2/giveUpGame` 返回 200，客户端进入结束统计。点击统计区触发 `/rlv2/gameSettle`，返回 200，原生对局状态变为 `NONE`。各批均无新增 Unity 错误，`/rlv2` 保留部分状态。

## 客户端错误日志

- 邮箱夹具初次使用自定义发件人 `本地审计`。虽然 `/mail/listMailBox` 返回 200，Unity 仍为三封邮件各报一次 `[LoadMailSenderInfo] Mail sender not found for id [本地审计]`。堆栈位于 `DataConvertUtil.LoadMailSenderInfo → MailItemViewModel.LoadViewModel`，见 Unity 事件 213、215、217，`Player.log` 中有相同记录。
- 已用资源表 `display_meta_table.MailSenderData.SenderDict` 确认 `rhodes_island` 是当前版本罗德岛的发件人标识。新夹具使用该标识后，客户端正常显示「罗德岛」，从打开收件箱到领取、删除和查收藏各批均无新增 Unity 错误。
- 删除预设 4 的真实回调为 `proceed`，原生 DTO 可解析，Unity 错误数为 0。服务日志记录 `changed=true`，管理端分区读回与 PC C# 字典读回不一致。规则整分区回送 `modified.charRotation`，没有 `deleted.charRotation.preset` 删键标记。原生界面的额外删除回调仍待验证。
- 标准池 `NORM_79_0_4` 的「查看详情」返回 HTTP 500，PC 显示「与神经网络断开连接，请重新登录」，Unity 错误数为 0。隔离 HTTP 读请求也返回 `INTERNAL_ERROR`。运行配置加载 453 条详情，`data/gacha/gacha_detail_table.json` 缺这个可见卡池，当前规则在缺详情时返回内部错误。
- 从终端待办进入剿灭时，Unity 和 `Player.log` 均记录 `view not found fot stage [camp_r_34]`。主要堆栈为 `CampaignWorldView.GetStageView → CampaignPage.CameraFocusStage → CampaignPage._EventOnWorldViewInited`。这一入口未触发 `/campaignV2` 业务路由。当前包的轮换期选中米诺斯的 `camp_r_34`，发布清单包含地图预览和战斗资源。手动快速切换到龙门外环可打开作战预览，自动聚焦的阶段视图仍待定位。
- 其余批次未观察到新增 Unity 错误。网络事件无丢弃，后段桥事件缓存滚动。冷启动进程的 Unity 采集器累计计数为 1，`Player.log` 同样记录一条剿灭入口错误。首次进程的 `Player-prev.log` 保留三条测试发件人错误。

## 其余路由的证据边界

契约的 `client_surface` 由生成器按入口形状给出，未记录当前 PC 可访问的版本和开放期。管理路由和外部支付回调属于独立入口，陈列室缩略图、ArkHub 像素图可在对应界面用原生加载取证。危机合约 V1、符文活动及旧卫戍协议入口需要同期客户端、内容或开放窗口，现行 PC 观察不能替代这些历史链路。消费品保险库、好友互操作等场景还需要对应隔离夹具。

## 收尾

本轮启动的客户端已正常退出，三个隔离服务进程均正常退出。游戏插件配置按启动前备份逐字节恢复，测试端口已释放，隔离存档、启动副本和临时日志已清理。依据保存在本记录和客户端自己的日志中。

迭代流程见 [PC 玩家操作](workflow.md#pc-玩家操作)。
