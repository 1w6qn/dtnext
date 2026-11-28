# PC 客户端路由实测（2026-11-28 至 29）

客户端为 Windows 2.7.91，资源版本为 `26-11-13-06-34-18-84612175`，内容包为 `690cf02040c4e55c69f8e2d685cd838704074584d1dc94b48aa7594b85575ea3`。服务二进制 SHA256 为 `d0289aedb4d0b35deea4ded20cf77c8ece5113a5ba962afd23f6c789567597e4`。构建自 `7fb51805` 所在工作树，包含开始前已有的服务端改动。玩家操作使用本地隔离存档。

累计从 PC 客户端触发 25 个域的 65 条契约路由，其中 12 个域的本轮用例已全部通过。契约登记 820 条 `implemented` 路由。剿灭入口另有客户端行为记录。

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
| `/reslock` | 从仓库打开保险库，初始列表为空。原生 `lockInventory`、`unlockInventory` 存取一个信物，仓库／保险库数量为 `1/0 → 0/1 → 1/0`，两次 DTO 均可解析。续测从消耗品页选中「罗德岛物资补给VII」，用两个数量确认页各存取 2 个，`lockConsumable`、`unlockConsumable` 均为 200，数量为 `5/0 → 3/2 → 5/0`，实例时效保持 `-1`。重开保险库提示「暂无已收入保险库物品」。 | 本轮完成 4/4 |
| `/depot` | 材料补给、材料自选、干员自选、随机干员和干员满潜均有 PC 操作证据，详见[仓库凭证](#仓库凭证)和[客户端错误日志](#客户端错误日志)。 | 已覆盖 8/8，有异常 |
| `/story` | 从首页打开终端，沿高亮操作完成曲谱改版引导。`finishStory` 返回 200，服务日志记录 `obt/guide/stage/chapter3in1`，PC 原生 `status.flags` 读回 `true`，引导退出。 | 本轮完成 1/1 |
| `/tower` | 荒废灯塔开始保全作战触发 `createGame`，选择战地援护无人机触发 `initGodCard`，进入战术装备界面。确认离开触发 `settleGame`，回到可再次开局的入口。三条均 200。 | 部分 |
| `/sandboxPerm` | 从终端进生息演算，进入主题触发 `changeTopic` 并打开重启锚点。进入和返回关卡地图后，置顶再取消，`pinTopic` 两次 200，按钮文案读回「已添加终端 → 添加到终端」。 | 部分 |
| `/mail` | 空邮箱显示「没有新邮件」。有效发件人夹具中，`getMetaInfoList`、`listMailBox` 显示三封。详情内单封领取触发 `receiveMail`，龙门币增加 3。一键领取触发 `receiveAllMail`，再增加 12。点击「删除已读邮件」触发 `removeAllReceivedMail`，邮箱回到空列表，余额不变。五条路由均为 200。 | 本轮完成 5/5 |
| `/mailCollection` | 两次点击邮件夹均触发 `getList` 并返回 200。空存档显示空列表，带收藏 ID 的邮件领取并从收件箱删除后，邮件夹仍显示「来自塔露拉的赠礼」。 | 本轮完成 1/1 |

## 普通作战

`/quest` 累计覆盖 6/16，已观察到 `squadFormation`、`battleStart`、`battleFinish`、`getAssistList`、`getBattleReplay`、`saveBattleReplay`。

- 在 1-7 编队点助战，`getAssistList` 返回 200。客户端显示「挚友优先」和「更新列表」，隔离存档的列表无干员，返回后可继续编队。
- 1-7 演习的 `squadFormation`、`battleStart` 均为 200，演习券 30→29、理智保持 853。等待超过两分钟仍在编队，随后发现终端改版引导。继续引导后，同一个战斗 ID 进入 `level_main_01-07`，演习券没有再次扣除。未部署时在第 1854 帧自然失败。点失败页继续触发 `battleFinish` 200，原生输出为 `FAIL`、`isServiceSucceed=true`，退出结算后回到终端，战斗输入清空。
- 普通 1-7 在引导退出后开战，理智 853→847，演习券保持 29。打开「放弃行动」先点「返回」，战斗恢复，未发出结算请求。再次打开放弃并确认，进入失败画面。点继续触发 `battleFinish` 200，原生输出为 `FAIL`、`isServiceSucceed=true`、`isGiveUp=false`，理智按界面提示全部返还至 853。服务确认两次失败结算均为 `applied=true`、`result=0`、`complete_state=1`。本次普通流程的新增 Unity 错误为 0。
- 续测使用 1-7 的 PC 作业，依序部署桃金娘、煌、塞雷娅、能天使，随后等待自然结束。普通行动两次报 `COMPLETE: 3`，`battleFinish` 均为 200。通关次数 4209→4210→4211，结算页显示常规掉落和额外物资。第二场在三星结算页确认保存代理阵容，`saveBattleReplay` 返回 200。
- 开启代理时，若隔离种子已有录像标志而服务上缺少录像，`getBattleReplay` 返回 200，PC 提示「相关的战斗记录已经失效，无法代理指挥」，理智保持 841，未开战。保存后冷启动再开代理，`getBattleReplay` 返回 200，进入锁定阵容的编队并开战，原生 `isAutoBattle=true`。代理自然完成并报 `COMPLETE: 3`，`battleFinish` 返回 200，通关次数 4211→4212，理智 835→829。结算后正常返回终端。
- 正常退出一场正在运行的普通 1-7，保留同一个本地服务。冷启动并唤醒后，登录和同步返回 200，客户端回到大厅，战斗输入为空，理智保持已扣费后的 841。未观察到继续原战斗的入口。契约中的 `battleContinue` 来自 2024 年连续代理记录，职责是结束当前场并开下一场，2.7.91 客户端服务码表未登记这条 HTTP 路由。

## 仓库凭证

- 「罗德岛物资补给VII」详情经 `getMaterialVoucherDetail` 加载。确认开启 1 个触发 `useMaterialVoucher`，返回 200，库存 5→4，获酮凝集 ×1。
- 打开高级材料提货券的选择界面触发 `getVoucherDetail`。选中固源岩组并确认两步，`useOptionVoucher` 返回 200，券 8→7、固源岩组 7→8。
- 高级干员调用凭证-新人的 `getVoucherDetail` 返回 200，界面列出 6 人。选择煌并确认，`voucherGacha` 返回 200，客户端揭晓煌，券 1→0、煌的信物 0→1。
- 用同一内容包和独立凭证文件配置单人测试池。打开「α类新人寻访凭证」触发 `getCharGachaVoucherDetail`，点击「使用」触发 `useCharGachaVoucher`，两次均为 200。客户端揭晓煌，券 1→0、煌的信物 1→2。合成夹具的 `gachaObjList` 为空，点击详情后的说明区域为空。
- 在格拉尼的潜能页确认使用私人信件，`useFullPotentialItem` 返回 200，信件 1→0、原生潜能 4→5，界面显示「干员 格拉尼 潜能已达到最高等级」。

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
- 从首页打开终端后，在引导完成前直接跳到关卡预览，继续引导时两次复现 `[Tutorial] Can not find target which is tagged "tutorial": [mix_story_layout] during script [obt/guide/stage/chapter3in1]`，随后各报一次 `NullReferenceException`。堆栈在 `AVGTutorialPanel._SetButtonTarget` 和 `AVGController.DoExecuteCommands`，Unity 事件 187、189、262、264 与当时的 `Player.log` 一致。重新打开终端并留在对应页面，能按高亮进入曲谱及乐章收录并完成引导，Unity 错误为 0。
- 点「2026感谢庆典物资补给」触发 `/depot/getMaterialVoucherDetail` 200，独立读回确认响应为 `{"info":null}`。PC 弹出「与神经网络断开连接，请重新登录」，确认后重新登录，Unity 错误为 0。当前运行配置和内置池均缺该物品的详情。同一客户端的原生请求仍可把该实例存入、取出各 2 个，DTO 可解析，数量和时效均按预期回读。改用有详情池的「罗德岛物资补给VII」后，存入、取出和开启的界面流程都成功。
- 随机干员券用完返回旧详情后，「使用」仍可点击。再次点击触发 `useCharGachaVoucher` 200，库存保持 0、煌的信物保持 2，未再次揭晓，也未显示明确的库存提示。仓库凭证和普通通关续测的 Unity 错误均为 0。
- 首批网络事件无丢弃，后段桥事件缓存滚动。对应进程的 `Player.log` 另核到剿灭入口一条、测试发件人三条。仓库对照进程的 Unity 采集器累计为 0。

## 其余路由的证据边界

契约的 `client_surface` 由生成器按入口形状给出，未记录当前 PC 可访问的版本和开放期。管理路由和外部支付回调属于独立入口，陈列室缩略图、ArkHub 像素图可在对应界面用原生加载取证。危机合约 V1、符文活动及旧卫戍协议入口需要同期客户端、内容或开放窗口，现行 PC 观察不能替代这些历史链路。好友互操作等场景还需要对应隔离夹具。

## 收尾

各批的隔离服务和所属 PC 客户端已正常退出。通关与凭证批在同一隔离服务内使用三次客户端启动，进程退出码均为 0。游戏插件配置按启动前备份逐字节恢复，测试端口已释放，隔离存档、凭证夹具、启动副本和临时日志已清理。各批未截图，客户端日志按应用原有方式轮转。

迭代流程见 [PC 玩家操作](workflow.md#pc-玩家操作)。
