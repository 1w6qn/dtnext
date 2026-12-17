# 协议契约与端点维护

## 单一维护入口

| 文件 | 维护内容 |
| --- | --- |
| [端点索引](../../contracts/endpoints.json) | 版本 3 的 `files` 数组列出各清单相对于索引的路径 |
| [各域端点](../../contracts/endpoints/) | `handler` 指定领域绑定。GET 用 `query` 声明查询字段，POST 用 `request`、`body` 和可选的 `input` 声明请求体。端点同时声明鉴权、状态码、响应类型、信封和响应布局 |
| `contracts/service-codes.json` | 客户端服务码与路径证据 |
| `contracts/type-map.json` | 客户端路径与类型映射 |
| `contracts/type-overrides.json` | 有人工证据的类型映射覆盖 |
| `contracts/errors.json` | HTTP 失败及错误响应模板 |
| `contracts/results.json` | 端点业务结果码 |

客户端声明与抓包确定协议形状，官方内容包提供业务数值，[PRTS Wiki](https://prts.wiki/) 是机制、条件与规则解释的重要信源。第三方服务端和命名推断只能提供线索；活动族等动态路径不能只靠旧 ServiceCode 常量表推定。

## 生成链

按[契约生成命令](../../AGENTS.md#契约生成)运行 `cargo xtask contract`。`tools/contract-gen` 合并各域清单，检查方法与路径组合的唯一性及客户端类型，排序后生成 `crates/dtnext-contract/src/generated.rs`。CI 的 Linux 构建在检查和发布前运行 `cargo xtask contract --check`，核对生成文件时忽略 CRLF 与 LF 的差异。更新客户端类型映射时，用 `cargo xtask contract type-map --reference <目录>` 读取外部反编译目录。

## 请求体与路由

GET 与 POST 均以 `域::动作` 绑定网络函数。例如 `gallery::thumbnail` 接收类型化的查询，`act25side::investigate` 把从正文解析出的 `area_id` 交给活动的调查命令。[图库契约](../../contracts/endpoints/collectibles.json) · [支线活动绑定](../../crates/dtnext-net/src/bindings/side_story.rs)

声明 `query` 的 GET 绑定接收 `GetContext` 和按绑定名生成的查询类型。每个字段按原文键匹配，必须恰好出现一次。额外字段、缺少等号或字段值无效都在调用绑定前返回 HTTP 400。声明 `input: "ignored"` 的两个时钟绑定只接收 `GetContext`，任何查询字符串都会被忽略。

| 图片查询 | 线上的参数规则 |
| --- | --- |
| 图库缩略图 | `uid`、`leafId`、`version` 可换序。每个值的查询原文上限为 512 字节，严格按 `%HH` 解码为 UTF-8，保留字面量 `+`。`version` 按 `i64` 解析 |
| ArkHub 像素画 | `ordered: true` 要求先传 `id`，再传 `key`。值按原文读取。`id` 是非零 `u64`，`key` 是 32 个 ASCII 十六进制字符，匹配存储的下载密钥时区分大小写 |

| POST 端点的声明 | 绑定函数的第二个参数 |
| --- | --- |
| 声明 `request` 和 `body`，省略 `input` | 由 `body` 生成的 `request` 类型。字段、别名、必填、类型和值域由契约校验，解析失败返回 HTTP 400 |
| `input` 为已有请求类型名 | 复用该类型的解析器。例如 `/act25side/battleStart` 使用 `DefaultStartBattleRequest` |
| `input: "fallible"` | 端点自身请求类型的解析结果 `Result`，由绑定处理失败。例如 `/account/login` 在解析失败时以空 token 进入登录处理 |
| `input: "raw"` | 原始请求字节 `Bytes`。例如形艺特辑的 `saveDiyMagazineV2` 按 Content-Type 解码 JSON 或 multipart |
| `input: "ignored"` | 单元值 `()`。接入层读完受大小限制的正文后，绑定直接执行动作，例如基建同步 |

`body.mode` 的 `lenient`、`nullable-object`、`optional-object`、`strict-object` 决定请求解析器如何处理空体、null 和对象。`json-object` 要求正文是 JSON 对象，只接受 JSON 边界空白。绑定的第一个参数 `PostContext` 提供端点、服务器状态和请求元数据。[输入解析](../../crates/dtnext-contract/src/body.rs) · [分发生成器](../../tools/contract-gen/src/contract/render.rs)

签到和图库的部分字段要等到已知活动类型或玩家状态才能判定。字段声明 `read: "project"` 时，解析器按 JSON 原始类型取值，缺失、null 或类型不符均传入 `None`，再由领域在需要时校验。例如通用签到领奖只在新春签到分支读取 `isFestival`。列表字段 `i64-list`、`string-list` 在此模式下要求所有元素同型。`i64-items`、`string-items` 则保留元素位置，供祈愿和杂志展示先检查数量、再按顺序检查每一项。[签到绑定](../../crates/dtnext-net/src/server/handlers/checkin.rs) · [图库绑定](../../crates/dtnext-net/src/gallery.rs)

- 游戏 HTTP POST 的正文默认上限为 16 MiB，账号、支付、图库与诊断等入口沿用专用上限。正文须在 30 秒内读完。读取失败按请求错误处理，与契约允许的空体分别判定。
- PC 2.8.01 的 /charRotation/setPresetRandom 使用 enabled 与 instId。开启只保存随机开关，预设轮换由客户端本地完成；关闭可固定到客户端当时展示的预设。没有旧版助理字段的预设不会改全局助理。
- PC 2.8.01 的 `/social/setCardShowMedal` 接受有序 `medalBoardList`（每项 `type/customIndex/templateGroup`）；空列表清除展示。先校验整批，再提交玩家状态。旧客户端单套请求仍可用。自己的同步与增量使用 `type/custom/template`，不会改写存档字段；好友名片列表则下发展开后的自定义布局或模板勋章，保留旧版首项投影。
- 客户端可能有动态活动路径和 multipart 请求。涉及这类端点时查看该客户端证据及当前网络处理，不能从 JSON 小请求类推。
- 常驻回归的 `backflow.currentV2`、回归档位和私服领奖入口见[回归系统](../research/backflow.md)。
- 刻俄柏的灰蕈迷境使用 `/activity/roguelike/*` 的六个局外端点和 `/roguelike/*` 的十三个局内端点。局外 DTO 见 PC 2.7.71 的 `Torappu.Activity.Act12D6`，局内 DTO、节点和战报字段核对 EN 4.0.02 原生客户端。每次 `chooseInitialRecruit` 领取一张开局券。旧战斗入口为 `battleStart`、`battleEnd`，结算使用登录令牌加密的战报，局内奖励随地图节点下发。现行 PC 客户端的集成战略作战入口使用 `/rlv2/*`。[限时活动架构](../design.md#限时活动)
- 争锋频道的 HTTP 匹配和组队返回独立 TCP 地址及玩家票据，队伍连接下发场景票据。用 `enemy_duel_listen` 指定 TCP 监听地址、用 `enemy_duel_host` 指定客户端可达的主机名。默认沿用 HTTP 监听 IP，优先端口 8543，端口占用时使用系统分配的可用端口。帧头由大端的负载长度与消息号各四字节组成。玩法与持久化见[限时活动架构](../design.md#限时活动)。
- 通用活动邀请（/invite/sendInvite、/invite/processInvite）支持卫戍协议两期历史赛季与[常驻规程序列](https://ak.hypergryph.com/news/0787)、促融共竞、共竞目标和集成大厅。inviteType 接受 ACTIVITY 或枚举 0；发送仅面向好友，使用服务端房间或小队，目标账号后续 refreshInviteList 或全量同步读取自己的 inviteList。sendInvite 的 result：0 已入箱、1 重复/冷却、2 已满或目标不可加入、3 活动/房间不可用或拒收；未知活动不返回伪成功。processInvite 的 operate：0 拒绝、1 接受；仅按当前账号、活动、来源 UID 与序号定位。处理后重新投影收件箱，失效或已处理返回 2；客户端随后按对应活动的入房接口实际加入，不会仅因接受就在其他设备更改队伍。活动服务的原有限时和容量仍生效。早期通用占位操作 op126 已退役；仍有旧 op126 待回放的实例应先用旧构建落盘快照。
- 罗德岛防御协议使用 `/activity/multiplayer/*` 和独立 TCP 网关，协议按国际服 4.0.02 ARM64 客户端声明及序列化代码核对。TCP 帧头包含四字节大端负载长度和四字节消息号，房间和场景分别校验玩家票据。`multiplay_listen` 可固定监听地址，缺省使用 HTTP 监听 IP 上的可用端口。`multiplay_host` 指定客户端可达的主机名，缺省取 HTTP `Host`。进入活动需要同期客户端及关卡资源。现行 PC 客户端仍能读取旧存档字段，活动入口已移除。[TCP 编解码](../../crates/dtnext-net/src/multiplay/wire.rs) · [限时活动架构](../design.md#限时活动)
  - getForbiddenStatus 返回当前账号的 frozen（现有匹配冷却）和 forbidden（运营停用），均按 Unix 秒表示，过期回 0。开放状态同时考虑活动时段、玩家前置、服务地址和运营开关。活动或账号停用时不再允许新建、加入或匹配；match_close 只停新匹配，不影响手动组队。活动期与前置按[鹰角公告](https://ak.hypergryph.com/news/2021037111.html)；运营停用不是由客户端日志触发。
  - multiUploadClientLog 默认关闭；配置 client_log_dir 后启用。只接收所属账号的当前或最近一场已登记对局，开战后 24 小时内可补传（包括活动结束或服务重启后）。HTTP 上限 1 MiB。国际服 4.0.02 客户端可发送原文，也可发送 ZipUtils.Compress 后的 Base64 字符串；服务端原样保存，不解压、不执行、不写入通用抓包。相同报告保留期间重试不会新增记录；每账号最多 8 份，全实例最多 64 份，轮换最旧文件，实际写入失败返回 503。给每个实例单独使用仅运营可读的目录，不要放在网站公开目录下。

~~~toml
[multiplay_policy]
close = false
match_close = false
# client_log_dir = "data/private-diagnostics"

[multiplay_policy.forbidden_until]
# "41007" = 1615363800
~~~

- `AUTOCHESS_VERIFY1` 使用 2.4.01 国服客户端的 `/activity/autoChess/*`。整局 `battleStart` 发放战斗 ID，回合战报沿用该 ID。关键目标和功勋兑换复用通用任务及里程碑接口。参见[首期卫戍协议](../research/stronghold-spec.md#2024-首期卫戍协议)。
- 促融共竞的 `/activity/multiplayerV3/*` 处理赛季、组队匹配和结算，房间和战斗通过独立 TCP 会话通信。`multiplay_v3_listen` 控制监听地址，`multiplay_v3_host` 控制向客户端发布的主机名。缺省沿用 HTTP 监听 IP 并优先绑定 8544，主机名取 HTTP `Host`。好友邀请复用 `/invite/*`，房间状态通过社交排序投影。HTTP 字段取 PC 2.7.71 客户端声明，消息编解码核对 PC 2.7.91 客户端。[限时活动架构](../design.md#限时活动)
- 2024 年罗德岛促融共竞使用 `/activity/multiplayerV2/*`。Android 2.2.61 定义 11 个端点，`queryMatch` 返回独立响应，其余端点携带玩家 delta。热度档位走通用里程碑端点。V2 复用同一个 TCP 监听，以房间与场景凭证区分协议版本。旧版 `612` 房间状态、`102` 战斗入场、`615/616` 交流及 `119/120` 标记按 2.2.61 原生编解码处理。活动需要同期客户端及资源。[限时活动架构](../design.md#限时活动)
- 首期矢量突破使用国服 2.3.61 的 `/activity/vecBreak/{battleStart,battleFinish,setDefend}`。进攻与驻防共用战斗入口，开战以 `stageId` 识别活动，结算按开战凭证路由。里程碑使用通用活动领奖接口。[限时活动架构](../design.md#限时活动)
- 沙洲遗闻使用 `/sandboxPerm/sandboxV2/*`，主题切换和置顶位于 `/sandboxPerm/*`。读档先调用 `toLoad` 进入选档态，再用 `load` 提交目标天数。主世界、战争浪潮和环廊竞赛分别使用对应的开战与结算路径。主题奖励的购买复用 `/templateShop/*`。 [沙洲遗闻架构](../design.md#生息演算沙洲遗闻)
- 重启锚点使用 `/sandboxPerm/sandboxV3/*`，与沙洲遗闻共用主题切换、置顶和模板商店入口。外勤的 `battleFinish` 写入当日建设结果，跨天用 `nextDay` 进入下一日休整，局终通过 `settleGame` 发奖。基地建造使用 `homeEnter`、`homeSave` 和 `homeUpgrade`。 [重启锚点架构](../design.md#生息演算重启锚点)
- 奇象巡展的 `enterHall` 和 `syncInfo` 返回独立 TCP 网关的地址。可用 `arkhub_listen` 指定监听地址，用 `arkhub_host` 指定客户端可达的主机名。默认沿用游戏 HTTP 的监听 IP，尝试绑定 30000–30049，主机名取 HTTP 的 `Host`。`savePixelArt` 单独接收 multipart，画像下载使用 GET。
- TCP `CheckVersionReq` 的 Protobuf 字段 1 为 `pb_version`，字段 2 为 `data_version`。2.7.91 Windows 客户端的 `ArkhubVersionCheckSystem.OnInit` 和 `OnExecute` 仅在对应 xLua 补丁已加载时调用补丁。现有内容包和抓包尚无可用于默认配置的巡展版本值。会发送该请求的客户端需由服务端操作员通过 `DTNEXT_ARKHUB_PB_VERSION` 和 `DTNEXT_ARKHUB_DATA_VERSION` 提供已确认的两个值。检查收到两个逐字匹配的非空值时返回 100，其他情况返回 105。TCP 登录与入场独立处理。

## 响应与失败

| 信封 | 用途 |
| --- | --- |
| plain | 登录等平铺响应，按端点自己的字段输出 |
| delta | 业务响应携带 `playerDataDelta`，其 `modified`、`deleted` 维持客户端形状 |
| init | 全量初始化，如 syncData 的玩家数据 |

HTTP 4xx/5xx 错误与 HTTP 200 的业务失败分别维护；不能仅用 HTTP 200 判定业务成功，也不把所有拒绝统一改成同一种 result。以端点清单及错误／结果定义为准。

响应编码按 `response_layout.fields` 的声明顺序拼装。调用方传入的原始 JSON 片段必须合法，空 delta 使用共用定义。生成的编码函数默认以绑定名生成，例如 `act38side::complete_puzzle` 对应 `act38side_complete_puzzle_body`。绑定改名而已有调用方需要原函数名时，可用 `response_layout.encoder` 指定原名称的前缀，生成器会追加 `_body`。

## 修改一个端点

修改清单并[重新生成](#生成链)，在 `handler` 对应模块实现同名异步函数，接收方法上下文和契约输入，返回 HTTP 响应。新域须在[网络入口](../../crates/dtnext-net/src/server/handlers.rs)的 `bindings` 中导出。

需要操作当前玩家时，用 `ctx.player()` 将领域操作投递到所属分片。新玩家操作在 `player_ops/<领域>.rs` 声明业务参数、返回类型和周期策略，也可通过 `PlayerUpdate::bind` 组合命令、规则与回包函数。普通写入提交实际变更分区，已付款订单的领取沿用支付收据事务。[领域操作](../../crates/dtnext-shard/src/player_ops) · [烟花委托绑定](../../crates/dtnext-net/src/bindings/act38side.rs) · [购买绑定](../../crates/dtnext-net/src/bindings/shop.rs) · [玩家执行器](../design.md#玩家执行器)

## PushMessage 路径覆盖

本机 PC 客户端元数据（`global-metadata.dat`，SHA-256 前缀 `b441c2bcee7b8fd3`）的 `UIPushMsgPath` 含 138 个不同路径。服务端有 137 个对应路径，仅 `rlv2TraderReturn` 未出现在客户端字符串字面量表，按[驮兽离队状态](../audit/rlv2-bank-trader-2026-11-16.md#交易者返回)处理。此计数不含主播 U 的三条 Lua 消息和本服 `serverNotice`。路径覆盖只说明静态对应关系，未逐项验证客户端收到和显示。

### 大厅、基建、成长与系统的 PushMessage（PC 2.7.91）

这组 27 类消息由各业务的状态变化触发。能随当次响应发送的消息直接返回。账号同步和推送轮询复用状态观察及待发事件，首次安装只给旧的解锁状态建基准。待发事件与业务状态一起持久化，发送时原子取出，重试或重启不会补发已消费的事件。

领取奖励时，服务端对照提交前后的拥有状态，随响应发送本次新增的背景、主题、表情、挂件、形艺收藏、资质凭证商店档位、职业形态和特殊剧情。账号同步仍处理其他来源的解锁。

- 任务、签到、邮件、商店和物品使用等入口也合并本次发奖新入队的活动提示，保留此前积压的通知。前台确认订单或付费直购实际发货时，随响应返回本次奖励提示。月卡续期同时返回 `extendMonthlySub`。后台发货产生的提示留给账号同步或轮询，展示收据和重复确认不重发。
- 回归领奖、危机合约两代商店与领奖、剿灭领奖与扫荡、沙洲遗闻战争浪潮结算与挑战领奖也合并本次奖励提示。已有的玩法消息与本次新增解锁一起返回。
- 寻访、公开招募完成和凭证兑换按实际新增的职业形态等解锁发送。剧情完成、故事组与记录修复领奖、主线奖励和团队收集领奖保留同一响应中的私人信件销毁提示。
- 争锋频道、共竞目标和促融共竞里程碑领奖，以及促融共竞提交相册时，也合并奖励带来的解锁。促融共竞 V3 后台结算的奖励提示与本场勋章共用投递时机。

战斗和剧情关结算只提取本场新入队的消息，包括叙拉古地图变更、EP12 附加任务与绿野幻梦隐藏使命。连续代理按顺序保存中间轮通知，正常结束随最终结算返回。续战提前中止或凭证被新战斗替换时，已结算轮次的提示留给账号同步或轮询，不随联锁竞赛等新战斗的开战响应返回。跨会话登录时，同步取回尚未投递的通知。以上为服务端投递时机，客户端没有逐条确认，提交后丢包仍可能漏显示。

| 类型 | 触发方式 |
| --- | --- |
| `newBackground`、`newHomeTheme`、`emoticonThemeGain`、`newCharmGet`、`galleryGainItem` | 已拥有列表实际新增背景、主题、表情主题、挂件、特辑封面或收藏贴。 |
| `unlockCharTemplate`、`specialStageUnlock` | 已持有干员的新职业形态满足内容表条件；EP16/EP17 支线剧情首次满足章节开放时间和关卡条件，缺少对应章节配置时不推送。 |
| `crisisV2UnlockExRune`、`unlockNewLowShopGroup` | 危机合约 V2 额外槽按各自的 `startTs` 和来源临时图挑战完成情况判定。查询、开战或结算新解锁的槽按来源临时图分组随响应发送，后台刷新的槽由全量同步或轮询投递；资质凭证实际消费达到新档位，不把换月当作解锁。 |
| `additionalMissionComplate`、`hideStageMission` | EP12 区域记录识别对应三星关卡的暗探到达事件；绿野幻梦的已实现隐藏使命按真实战报首次完成的索引发送。 |
| `extendMonthlySub`、`itemDestroyed` | 已生效月卡续期的发货提交；领取满潜干员的私人信件时立即自动启封，由 `/retro/getRetroTrailReward` 或 `/storyreview/trailReward` 的当次响应携带销毁提示。[PRTS 私人信件说明](https://prts.wiki/w/格拉尼的私人信件) |
| `apSupplyAutoUse` | 内容包中标为有时限的药剂实际到期并从库存移除，理智最多补到内容包上限。 |
| `flushAlerts` | 配置了有效的新系统跑马灯才发送，`data` 是内层 JSON 字符串。 |

基建 6 项见[基建推送](../audit/building.md#基建-pushmessagepc-2791)，保全派驻 2 项见[解锁推送](../research/tower-spec.md#解锁推送pc-2791)。`equipmentMission`、`medalFinish`、`recruitOnlyChangeTag`、`unlockMailCollection` 保留原业务响应。

活动任务单领、列表领取和整组领取统一由规则层分派，包括卫戍协议历史赛季和常驻规程。领奖只返回本次新增的提示，不消费先前积压的活动消息。循心觅迹、宝石铭刻、相谈室、研发部及卫戍协议模式解锁按消息路径和 `actId` 匹配，原版与复刻、不同赛季的待发提示互不消费。

`medalFinish` 沿用各结算入口返回的新增勋章列表。活动任务、视相博物馆徽章与里程碑、逐影之礼和两版矢量突破里程碑、旅行小记互动、模板商店消费、剧情解锁、制造站收取与换配方结算、争锋频道排名结算与领奖随操作响应发送。加工站合成与每日签到也只发送累计计数结算返回的可提示勋章，普通进度变化不弹窗。次生预案在前台操作中直接返回，后台刷新产生的提示留给账号全量同步或推送轮询。促融共竞提交相册、领取任务奖励和前台战斗结算时随响应发送新增勋章。多维合作 Verify2 和促融共竞后台先结算时，`medalFinish` 由前台结算回执或账号同步先到者取走，重试只返回结算数据。

`/medal/rewardMedal` 通过 `items` 展示奖励，通过 `playerDataDelta` 同步领取状态。领奖响应省略会触发「获得蚀刻章」提示的 `medalFinish`。

跑马灯在服务启动时从可选的 `data/system/marquee.json` 导入配置库。文件以 UTF-8 JSON 指定 `content`、`loop`、`majorVersion`，可选 `start` 和 `end` 为 Unix 秒。没有配置时不下发；已导入的配置可用 `end` 或 `loop:0` 停用。消息字段取自 PC 2.7.91 注册表和 DTO。客户端实际弹窗、跑马灯表现及隐藏任务状态码未逐项实机验证。


### 生息演算 PushMessage（PC 2.7.91）

| 玩法 | 消息及触发点（名称省略对应的 `sandboxV2` / `sandboxV3` 前缀） |
| --- | --- |
| V2 沙洲遗闻（14 项） | `Achievement` 达成成就；`BuildRecipe`、`CookRecipe` 新增配方；`MonthReward` 首胜并实际发放战争浪潮奖励；`QuestFinish`、`QuestLineStart`、`QuestLineFinish` 单项任务完成及任务线进度；`RiftMainStart`、`RiftMainFinish`、`RiftMainFail`、`RiftSubFinish` 险境目标进度；`Track` 记录 1–11 类玩法变化；`UnlockChallengeMode` 首次满足挑战解锁条件；`ZoneUnlock` 解锁区域。 |
| V3 重启锚点（9 项） | `Achievement` 达成成就；`HomeShopGoodUnlock` 新增基地商店商品；`QuestFinish`、`QuestLineStart`、`QuestLineFinish` 单项任务完成及任务线进度；`RandItemHit` 购买随机商品并获得实际抽取物；`Track` 记录档案剧情、音乐、任务开始和难度解锁；`UnlockBand` 新增便携作战装备解锁；`ZoneUnlock` 解锁区域。 |

消息与同一次操作的状态更新一同返回，不作为奖励来源。V2 开局模板中已完成的引导任务线不触发完成提示，商店实际刷新且有折扣时才发 Track 3。V3 首次选择主题建档时就结算初始区域成就，战斗开始、战斗结束及整局结算的缓存回执跳过成就和任务刷新。仅加载已有存档、V2 回溯或重放已保存的战斗结算时不补发历史消息。路径和字段按客户端注册表和 DTO；V2 的 `QuestLineStart`、`Track`、`ZoneUnlock` 另有官服响应样本，其余项目未逐项在 PC 客户端验证显示效果。


### 活动、周年与联机 PushMessage（PC 2.7.91）

客户端登记 52 项，服务端沿用原有 31 项发送点，本批补齐 21 项。载荷字段按本机 PC 客户端元数据核对；主播 U 的三条 Lua 消息是无字段对象，因为[客户端处理器](https://github.com/Kengxxiao/ArknightsGameData/blob/7e560050b03c34661db1d322d008733072352b2a/zh_CN/gamedata/%5Buc%5Dlua/feature/operation/actfun/act4fun/Act4funPushMessageHandler.lua#L6)只读取消息条数。

| 消息 | 触发时机 |
| --- | --- |
| `act1halfidleGetChar`、`act1halfidleGetItem`、`act1halfidleGetTrap`、`act1halfidleUnlockStage` | 次生预案新增自有干员实例、首次取得活动道具（含重复招募返还的特约邀请函）、新解锁装置，或关卡满足开放条件并实际进入存档。助战、已有装置和仅加载旧记录不触发。 |
| `act24sideUnlockHuntInfoBook`、`act29sideUnlockToken`、`unlockCarFactory` | 猎人笔记实发调查线索并解锁详细条目；循心觅迹按日实际新增查访凭证；理想城首次通关内容表指定的工坊关卡。 |
| `act4funPassTrainingStage`、`act4funGoodEndingForTheFirstTime`、`act4funCameraLvUpdate` | 主播 U 首次完成教学、首次达成内容表标记的好结局、有效完播后相机等级确实提升。重复结算仍可返回相同结果但不带新提示。 |
| `exploreUnlock`、`exploreUnlockNewStage` | 五周年隐秘战线入口首次开放；探索确认推进时实际进入新阶段。 |
| `mainlineClueUnlock`、`mainlineClueGroupComplete` | 七周年共享终端首次开放；在终端解锁线索后对应组全部集齐。 |
| `siracusaMapAreaUnlock`、`siracusaMapBattleTask`、`siracusaMapCardState` | 叙拉古新区域开放、护卫目标实际完成，或者人物卡解锁／开始／完成。 |
| `enemyDuelUnlockMode`、`autoChessSeasonUnlockMode`、`unlockAutoChessSkin` | 争锋频道由有效战斗结算开启后续模式；卫戍协议按赛季的实际模式开放条件发送，终端主题首次入库时发送解锁消息。卫戍协议前台操作只取本次新增通知，商店兑换和累计领奖也合并新获得的表情主题等提示。 |
| `multiplayerV3NewUnlock` | 多维合作 V3 结算或刷新后新开启教练、互选、竞赛项目，或结算实际增加风格钥匙；同一动作合并为一条。前台结算只取本场新增提示。后台先结算时，解锁和勋章按活动与对局共同匹配，账号同步或轮询可先取走。其他对局和后台刷新产生的同类提示不会混入回执。活动结束前开局、领奖期内结算的对局仅提示本次实得的风格钥匙。 |

宝石铭刻、烟花工坊、相谈室、演出大厅、研发部和塔罗牌在非战斗刷新时也保留新解锁提示。首次加载缺少解锁记录的旧档时静默建立基准。五周年探索、叙拉古地图、循心觅迹和上述活动的前台命令随响应合并本次新增提示。此前已入队的同类消息留给账号同步或推送轮询，避免在档案领奖、点赞或重复确认时提前取走。已消费的消息不会在重试或 WAL 重放时再次发出。接口测试和内容包探针不等同于 PC 客户端逐项实机验证。
