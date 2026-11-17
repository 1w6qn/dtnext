> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../../data/03-protocol.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# 03 · 协议与端点结构清单（供契约生成器与运行时）

> 目标：把「客户端会打哪些端点、每个端点长什么形状、错误怎么表达、生成器需要什么输入」清点成可执行清单；不写实现。
> 只读来源：`reference/arknights-2.7.71-csharp`（2.7.71 反编译）、`tmp/_ts_routes.json`（静态路由枚举）、`tests/http/**`、`docs/api.md`、`docs/cs-annotations/**`、`tmp/decompiled-analysis/**`，以及同批 `docs/research/04、05`。
> 证据等级：【读码】源码/声明直读；【统计】本文件对快照的只读解析/计数（命令附 §八）；【文档】既有文档结论；【推断】由命名/结构推出、未复现；【未验证】无证据。
>
> 机器可读副本：`contracts/service-codes.json`（348 行 / 347 唯一路径，字段 code/path/raw_path/match/refs/note），
> 由 `tools/contract-gen` 生成 `dtnext_contract::surface` 并做路径面 fail-closed 校验；覆盖率看 `scripts/contract.ps1 -Report`。
> 本文件继续承担"为什么/证据/缺口"的记录，清单本身以 JSON 为准（改 JSON 时同步这里与 `docs/design.md §6.2`）。

---

## 一、结论先行

1. **端点面不是一个 348 条的表，而是「348 全局服务码 + 约 226 条活动族路由」的两层结构。** 全局 `ServiceCode` 只有 348 个常量（347 唯一路径、44 个首段域）；活动族的绝大多数路径**不在常量表里**（全表只有 13 条 `/activity/*`），由各活动族自己的 `*ServiceConfig(serviceCode, activityId)` 在运行期传入。【读码+统计】

2. **数量级对得上「一个请求类 ≈ 一个端点」：** 客户端 `*Request` **763** 个、`*Response` **702** 个；服务端静态路由 941 条唯一路径，其中游戏面 **791**（as 域 66 + gs 域 725）、控制面 150。【统计】

3. **响应主体是两个族：** `PlayerDeltaResponse`（`playerDataDelta{modified,deleted}` + `pushMessage`）是绝大多数业务响应；`PlayerInitResponse`（`user` 全量）只有 `/account/syncData` 一个；`/account/login` 与 SDK 域是**平铺小对象**。全仓声明 `class ... : PlayerDeltaResponse` 共 **549** 处（`Torappu` 根内 228/299 = 76%）。【读码+统计】

4. **错误分三层且不可混用：** HTTP 状态 → 响应 `ResponseStatus`（10 值，0..9）/`ResponseError`（6 字段）→ 每端点自己的 `ResultCode` 枚举（如 `RoguelikeTopicSetSeedResponse.ResultCode` 7 值）。业务失败不等于 HTTP 失败：官方 `savePixelArt` 是 HTTP 200 + `body.statusCode`。【读码+文档】

5. **路径 → 请求/响应类的映射是本次最大的缺口。** 反编译树里 `"/friend/` 字面量 0 处、`BindToResponse` 仅 28 处 ⇒ **映射不能只靠客户端静态码**。可用的三源是：仓库 `CS:` 注释（446 个类型/433 已覆盖）、抓包、命名约定；生成器必须做**三源合并 + 人工复核**，不能自动断定。【统计+文档】
   > **更新（M2 / B 第四步）**：已落地第一版自动抽取 `tools/type-map-gen` → `contracts/type-map.json`。
   > 只用两源（命名约定 + `BindToResponse` 字面量做 ground truth），348 条路径覆盖 173 条（请求+响应）、6 条只有请求、
   > 3 条只有响应、166 条未匹配；去重后 13 条字面量绑定 **13/13 命中**（`/shop/*GoodList` 系列），
   > 但没有第三条独立证据的路径仍属【推断】档（置信分 exact / domain-stripped / suffix / prefix-*）。
   > 未匹配的 166 条要靠抓包补齐；`BindToResponse` 之所以比本文统计的 28 处少，是因为去重后同路径同响应只留一条。

6. **`ServiceCode` 使用前必须归一化：** 348 条里 **139 条无前导 `/`**、1 条值带尾随空格（`MISSION_CONFIRMMISSION_LIST = "mission/confirmMissionList "`）、1 对别名同路径（`/building/visitBuilding`）、5 条反作弊关注名单。生成器应输出「规范化路径 = f(原始值)」并保留原始值。【读码+统计】

7. **multipart 是真实存在的第二编码：** 请求体 ≥ `61440` B 走 multipart（JSON 部件名 `json`、文件名 `json_info`）；已实测的 multipart 端点是 `/activity/arkhub/savePixelArt`（请求类 `ActArkhubSavePixelArtRequest{brief}`，服务端注释称 2106 B）。**活动族 = multipart 的高风险区**。【读码+实测】

8. **`tests/http` 不能当请求契约 oracle：** 全套用例 **0 处** `seqnum`/`uid`/`deviceId`/`platform`/multipart，登录请求只发 `{token}`、鉴权只用 `{secret}` 头 ⇒ 它只能验证**响应行为与 delta**，不能验证客户端真实请求形状。【统计】

9. **优先级按「流量 × 登录必经」推导：** P0 = 登录会话 + 全量同步 + 关卡战斗 + 抽卡 + 用户养成（约 110 条服务码），P1 = 基建/商店/社交/塔（约 154），P2 = 肉鸽/危机/活动长尾（约 84）。注意 **`/building/sync` 是流量第一（99.8 MB）**，虽在 P1 域，性能上必须按 P0 对待。【统计+research 05】

---

## 二、端点清单

### 2.1 总量与口径

| 口径 | 数值 | 来源 |
| --- | ---: | --- |
| 客户端全局服务码 `ServiceCode` | 348 常量 / **347** 唯一路径 / 44 首段域 | 【统计】`Assembly-CSharp/Torappu.Network/ServiceCode.cs` |
| 其中无前导 `/` | **139** | 【统计】同上（与 `docs/cs-annotations/types/Torappu.Network.ServiceCode.md:21` 的「6 条」冲突，见 §七） |
| 活动族常量（`/activity/*`） | **13** | 【统计】同上 |
| 客户端 `*Request` 类 | **763**（全仓）/ 304（`Torappu` 根） | 【统计】`grep "class \w+Request\b"` |
| 客户端 `*Response` 类 | **702**（全仓）/ 299（根） | 【统计】同上 |
| 带 delta 的响应声明 | **549**（全仓）/ 228（根） | 【统计】`grep ": PlayerDeltaResponse"` |
| 服务端静态路由 | 982 条 / 941 唯一；游戏面 791（as 66 + gs 725），控制面 150 | 【统计】`tmp/_ts_routes.json` |
| 活动族路由（游戏面内） | **226**（占 gs 725 的 31%；裁定口径见 §八） | 【统计】同上 |
| `docs/api.md` 文档化端点 | 146 | 【统计】`grep "^### "` |
| 抓包游戏请求 | 9,370 条 / 186.9 MB 响应 | 【统计·引用】research 05 §2.2 |

> 三个数不可互相替代：348 是**客户端常量表**（不全含活动），791 是**服务端当前实现面**（含活动与别名），763 是**客户端请求类型面**（含 SDK/内部对象）。生成器的目标域应按 763 个 Request 类来圈。

### 2.2 按域分组（348 条服务码，全部覆盖）

| 域 | 首段 | 条数 | 代表端点 | 生成波次 |
| --- | --- | ---: | --- | :---: |
| 账号/会话 | `account`(4) `online`(2) `captcha`(1) | **7** | `/account/login`、`/account/syncData`、`/account/syncStatus`、`/account/syncPushMessage` | P0 |
| 用户/角色养成 | `user`(23) `charBuild`(24) `charRotation`(4) `reslock`(4) `char`(1) `background/homeTheme/setting`(3) | **59** | `/user/useItem`、`/user/checkIn`、`/charBuild/upgradeChar` | P0 |
| 关卡/战斗 | `quest`(13) `campaignV2`(5) `mission`(6) `retro`(3) `rune`(2) `trainingGround`(2) `story`(1) | **32** | `/quest/battleStart`、`/quest/battleFinish`、`/campaignV2/battleStart` | P0 |
| 抽卡 | `gacha` | **12** | `/gacha/advancedGacha`、`/gacha/tenAdvancedGacha`、`/gacha/normalGacha` | P0 |
| 基建 | `building` | **64** | `/building/sync`、`/building/buildRoom`、`/building/settleManufacture` | P1（`sync` 按 P0 性能） |
| 商店/经济 | `shop`(34) `depot`(8) `pay`(6) `storyreview`(5) `templateShop`(2) | **55** | `/shop/getGoodPurchaseState`、`/shop/buyGood*`、`/pay/*` | P1 |
| 邮件/社交 | `social`(13) `mail`(5) `medal`(2) `businessCard`(2) `mailCollection`(1) | **23** | `/social/getFriendList`、`/mail/receiveAllMail` | P1 |
| 塔/其他玩法 | `tower` | **12** | `/tower/*` | P1 |
| 肉鸽 | `rlv2`(37) `roguelike`(2) | **39** | `/rlv2/createGame`、`/rlv2/battleFinish` | P2 |
| 危机合约/赛季 | `crisis`(11) `crisisV2`(7) `recalRune`(3) | **21** | `/crisisV2/getInfo`、`/crisisV2/battleStart` | P2 |
| 活动（常量表内） | `activity`(13) `invite`(4) `vecBreakV2`(1) `survey`(1) `performanceStory`(1) `templateTrap`(1) `npcAudio`(1) | **22** | `/activity/arcade/battleStart`、`/activity/vecBreakV2/battleFinish` | P2 |
| 后台/杂项 | `admin` | **2** | `/admin/cheat`、`/admin/getVersion`（官方后台通道） | P2 |
| **合计** | | **348** | | |

> 活动族的**主体不在上表**：`act13side`、`act24side`、`act35side`……等 **226** 条游戏路由（按活动 id 前缀计，见 §2.1）来自服务端实现面，客户端侧对应的是各自命名空间里的 `*Request` 类（如 `Act24SideAlchemyRequest`）与运行期 serviceCode。【统计+文档】

### 2.3 P0 核心端点明细（类型名以「文件存在」为已证）

| 路径（归一化） | 服务码常量 | 请求类 | 响应类 | delta | 证据 |
| --- | --- | --- | --- | :---: | --- |
| `/account/login` | `LOGIN` | `LoginRequest` ✓ | `LoginResponse` ✓（平铺 5 字段，**非** delta 族） | ✗ | 【读码】`Torappu/LoginRequest.cs`、`LoginResponse.cs` |
| `/account/syncData` | `SYNC_DATA` | `SyncDataRequest` ✓（仅 `platform`） | `SyncDataResponse` ✓（`: PlayerInitResponse`，`user`+`ts`+`result`） | 全量 | 【读码】`SyncDataRequest.cs`、`SyncDataResponse.cs` |
| `/account/syncStatus` | `SYNC_STATUS` | 无专用类【未验证】 | 无专用类【未验证】（按 `PlayerDeltaResponse` 基类解析） | ✓ | 【读码】grep 无 `SyncStatus*Request/Response` |
| `/account/syncPushMessage` | `SYNC_PUSH_MSG` | 无专用类【未验证】 | 无专用类【未验证】 | ✓ | 【读码】同上 |
| `/quest/battleStart` | `DEFAULT_BATTLE_START` | `DefaultStartBattleRequest` ✓（`: CommonStartBattleRequest`） | `DefaultStartBattleResponse`○ | ✓ | 【读码】`CommonStartBattleRequest.cs`（6 字段） |
| `/quest/battleFinish` | `DEFAULT_BATTLE_FINISH` | `DefaultFinishBattleRequest`○ | `DefaultFinishBattleResponse` ✓（`: CommonFinishBattleResponse`，15 成员） | ✓ | 【读码】继承家族 5 类 |
| `/gacha/advancedGacha` | `ADVANCED_GACHA` | `AdvancedGachaRequest` ✓（`poolId:string`/`useTkt:GachaType`/`itemId:string`） | `AdvancedGachaResponse` ✓ | ✓ | 【读码】 |
| `/gacha/tenAdvancedGacha` | `TEN_ADVANCED_GACHA` | `TenAdvancedGachaRequest` ✓ | `TenAdvancedGachaResponse` ✓ | ✓ | 【读码】 |
| `/building/sync` | `BUILDING_SYNC` | `BuildingSyncRequest` ✓ | `BuildingSyncResponse` ✓ | ✓（203 KB 级） | 【读码】+research 05 |
| `/charBuild/upgradeChar` | `UPGRADE_CHAR` | `UpgradeCharRequest` ✓ | `UpgradeCharResponse` ✓ | ✓ | 【读码】 |
| `/user/useItem` | `USE_ITEM` | `UseItemRequest` ✓ | `UseItemResponse` ✓ | ✓ | 【读码】 |
| `/user/changeSecretary` | `CHANGE_SECRETARY` | `ChangeSecretaryRequest` ✓ | `ChangeSecretaryResponse` ✓ | ✓ | 【读码】 |
| `/social/getFriendList` | `SOCIAL_FRIEND_GET_FRIEND_LIST` | `GetFriendListRequest` ✓ | `GetFriendListResponse` ✓ | ✓ | 【读码】 |
| `/quest/squadFormation` | `SQUAD_FORMATION` | `SquadFormationRequest` ✓ | `SquadFormationResponse`○ | ✓ | 【读码】 |

✓ = 类文件存在（glob/grep 命中）；○ = 命名约定推断，未逐个开文件；【未验证】= 全仓未找到对应类。

### 2.4 活动族与动态 serviceCode（生成器的第二战场）

- **运行时构造**：多处 `*ServiceConfig` 以 `(serviceCode, activityId)` 为构造签名（`Act24sideBattleFinishServiceConfig`、`Act42D0ChallengeBattleFinishConfig`、`Act1LockInterlockBattleStartConfig`…），说明路径是**数据驱动**而非常量。【读码】
- **可静态恢复的仅一小撮**：除 `ServiceCode.cs` 外，全仓符合「路径形态」的 `public const string` 只有约 **25 条**唯一值（`Act1LockService` 4 条 `activity/interlock/*` 等）。【统计】
- **服务端实现面已覆盖 226 条活动路由**（`autochessSeason` 18、`multiplayerV3` 17、`act1vhalfidle` 12、`act35side` 9、`act13side` 8、`enemyDuel` 8…），是 ODPY/DoctorateTs 多年补齐的结果，而不是从客户端常量表推出来的。【统计】

---

## 三、信封与错误

### 3.1 三种响应族

| 族 | 形状 | 谁用 | 证据 |
| --- | --- | --- | --- |
| `PlayerDeltaResponse` | `{playerDataDelta:{modified:JObject,deleted:JObject}, pushMessage:[{path,payload}]}` | 绝大多数业务响应（549 声明） | 【读码】`Torappu/PlayerDeltaResponse.cs:8-19` |
| `PlayerInitResponse` | `{user:JObject, pushMessage:[...]}` | 仅 `/account/syncData`（`SyncDataResponse : PlayerInitResponse`，加 `result`/`ts`） | 【读码】`PlayerInitResponse.cs:9-19`、`SyncDataResponse.cs` |
| 平铺对象 | `{result, uid, secret, serviceLicenseVersion, majorVersion}` | `/account/login` 与 SDK 域 | 【读码】`Torappu/LoginResponse.cs` |

- `pushMessage` 元素固定 `{path:string, payload:JObject}`；`path` 必须落在客户端白名单 `UIPushMsgPath`（131 条）内。【读码】`Torappu/PlayerPushMessage.cs`；【文档】契约速查 §一
- `playerDataDelta.modified/deleted` 都必须是**对象**（服务端骨架校验即以此为前提）；`deleted` 的叶子取值口径未定（§七）。【读码】`app/game/kernel/http/resp-schema.ts:37-47`

### 3.2 错误分层

| 层 | 取值 | 证据 |
| --- | --- | --- |
| HTTP 状态 | 200 为主；401（secret 无效）/4xx/5xx 均有用例 | 【读码】`app/game/app.ts`、`tests/http/as/routing-errors.test.ts` |
| `ResponseStatus` | `OK=0, ERROR_IGNORE=1, ERROR_RETRY=2, ERROR_SYNC_DATA=3, ERROR_RELOGIN=4, ERROR_TIMEOUT=5, ERROR_CLIENT=6, CANCEL=7, ERROR_SECURE_SYS=8, ERROR_UNKNOW=9` | 【读码】`Torappu.Common/Torappu.Network/ResponseStatus.cs` |
| `ResponseError` | `{statusCode:int, error:string, message:string, code:long, level:int, errorStatus:ResponseStatus}` | 【读码】`ResponseError.cs` |
| 客户端自定义码 | `10000` 超时 / `10010` 连接关闭 / `10020` TLS / `20000+` 安全系统 / `30000` 客户端内部 | 【读码】`Networker.cs:1372-1384` |
| 每端点 `ResultCode` | 例：`RoguelikeTopicSetSeedResponse.ResultCode{SUCCESS,INVALID_LENGTH,INVALID_CHARSET,SENSITIVE_WORD,FUNCTION_CLOSE,USER_BANNED,FAIL}`；响应里以 `result` 字段承载 | 【读码】`Torappu.UI.RoguelikeTopic/RoguelikeTopicSetSeedResponse.cs:9-29` |
| 业务失败 ≠ HTTP 失败 | 官方 `savePixelArt`：HTTP 200 + `body.statusCode` 非 0/200 表示失败 | 【读码+实测】`app/ops/admin/official-ops.ts:250-258` |
| 仓库既有映射 | `GameError{status,code,msg}` → HTTP 400/403/404/500 + `{status:1,msg,code}` | 【读码】`app/core/http/errors.ts:16-54` |

### 3.3 新服务端的错误表达建议（供生成器产物使用）

1. **端点错误码先按「族」生成，再按端点特化**：传输/会话级（`ResponseStatus` 10 个取值）+ 业务级（各 `ResultCode` 枚举）；未实现的端点必须显式返回「未实现」错误，不能空 200（对齐 `design.md:272`）。
2. **禁止 HTML 500**：任何异常都要落成可解析 JSON，且尽量保留 `playerDataDelta` 骨架（客户端按该字段做本地合并）。【推断+读码：`app/game/app.ts:172-180` 注释】
3. **`ERROR_RELOGIN` 慎用**：客户端收到会 `StartSceneAnyway("login")` 回登录场景，等价踢人。【读码】`UISender.cs:601-610`
4. **业务失败优先 HTTP 200 + `result`**：官方 SDK 域与 `savePixelArt` 都这么做，客户端逻辑按 `result` 分支。

---

## 四、字段契约规范（生成器要产出的语义）

### 4.1 类型映射（C# 声明 → JSON → Rust）

| C# 类型 | JSON 形态 | Rust 目标 | 注意 |
| --- | --- | --- | --- |
| `string` | JSON string | `String`/`Box<str>` | ID 类可整型化（design.md §5.1 约定），但**对外必须是字符串** |
| `int` / `long` | JSON number（整数） | `i32`/`i64` | `long` 字段如 `startTs`、`ts` 必须 64 位 |
| `float`/`double` | JSON number | `f32`/`f64` | 仅确有浮点处使用；逐字节对拍 |
| `bool` | JSON bool | `bool` | — |
| 枚举 | **默认序列化为整数**（无 `StringEnumConverter`）；带 `[JsonConverter(typeof(StringEnumConverter))]` 的序列化为**字符串** | `#[repr(i32)]` enum / 字符串 enum | 典型：`PlatformKey{NONE=-1,IOS=0,ANDROID=1,WINDOWS=2}`；`ItemBundle.type` 必须字符串 |
| `List<T>` | JSON array | `Vec<T>` | — |
| 类/结构引用 | JSON object | 嵌套 struct | 注意**共享基类字段**（`CommonStartBattleRequest`） |
| `JObject` | 任意 JSON | 透传 Bytes / `serde_json::Value` 边界 | 只允许在**未知/稳定字段**，不参与 dirty |
| `Dictionary<K,V>` | JSON object | `BTreeMap/HashMap` | 键序影响字节，但与语义无关 |

【读码】字段类型见 `docs/cs-annotations/types/Torappu-协议与数据-字段类型契约.md`（2,608 类型/14,980 成员）；枚举序列化行为由 Newtonsoft 默认规则【推断】+ 抓包可验。

### 4.2 必选 / 可空 / 默认值

- 客户端反编译类**没有** `Required`/`Nullable` 标注（Newtonsoft 默认：缺失字段 = 保持默认值，未知字段忽略）⇒ **「必选性」在客户端侧不可静态读出**。【读码+推断】
- 因此生成器给自己的校验器分两级：**严格字段**（id/count/枚举/结果码等一旦缺失必然破坏业务）与**宽松字段**（可选展示/扩展字段，缺失按默认值）；两者都从抓包 + 表数据反推，而不是从 C# 猜。【推断】
- 客户端有构造器默认值的字段（如 `SyncDataRequest.platform` 取 `NetworkUtil.GetPlatformKey()`）⇒ 请求侧缺失时服务端应按「平台未知」处理，不能 500。【读码】`SyncDataRequest.cs:15-20`

### 4.3 已知陷阱（生成器必须编码进规则）

| # | 陷阱 | 证据 |
| ---: | --- | --- |
| 1 | `ItemBundle.type` 用 `StringEnumConverter` ⇒ **必须是字符串**；物品同一性 = `(id,type)` | 【读码】`Assembly-CSharp/Torappu/ItemBundle.cs:14-23` |
| 2 | 基类共享：53 个请求继承 `BuildingRequest`；战斗请求继承 `CommonStartBattleRequest`；战斗结算继承 `CommonFinishBattleResponse`（5 个派生） | 【文档】协议篇 §一；【读码】`CommonStartBattleRequest.cs` |
| 3 | 协议类里混有**常量**（如 `SendFriendRequest` 的 8 个来源常量）⇒ 按 `field` 抠字段会漏 | 【文档】协议篇 §一.3 |
| 4 | 枚举是**词汇表**（388 个 `*Type/*Enum`），值是契约，不能自由扩展 | 【文档】协议篇 §三 |
| 5 | `PlatformKey` 是 `-1/0/1/2`，登录/同步都带；官方登录体实测 `platform:1`（ANDROID） | 【读码】`Torappu.Common/Torappu/PlatformKey.cs`；【实测】`scripts/official-api.ts:217` |
| 6 | 服务端可发**预序列化字符串**（syncData 紧凑 JSON），骨架校验需跳过字符串体 | 【读码】`resp-schema.ts:13` |

### 4.4 `deleted` 的三种口径

仓库内并存三种写法：`null` 叶子 / 嵌套键树 / `boolean:true`；客户端 `DirtyPath` 逐层查询、`HasDeletedFieldCurrentLayer` ⇒ **语义是「按路径树删除」，但叶子值未定论**。【文档】契约速查 §一、`docs/cs-annotations/findings/客户端delta与物品契约-仓库核对.md` §2.0。
⇒ 生成器先按「嵌套键树 + null 叶子」产出，抓包定论后收口；该校验必须是**可配置开关**而不是硬编码。【推断】

---

## 五、契约生成器输入规格

### 5.1 输入清单与可得性

| 输入 | 来源 | 现状 | 缺失时怎么补 |
| --- | --- | --- | --- |
| 请求/响应类清单 | 反编译树 763/702 个类 | 可得【统计】 | — |
| 字段与类型 | `scripts/cs-annotate/inventory.mjs` 生成物；文档版 `字段类型契约.md`（2,608 类型/14,980 成员） | **机器可读的 `tmp/cs-annotate/inventory.json` 当前不存在**（gitignored，需重跑脚本）【统计】 | 重跑 `cs-annotate/inventory.mjs`（脚本在仓） |
| JSON 字段名 | Newtonsoft 特性（`[JsonProperty(PropertyName=...)]`）与字段名 | 大部分同名字段；少量显式重命名 | 生成器优先取特性，回退字段名 |
| 枚举与取值 | 客户端 `*Type/*Enum`（388）+ 表数据 | 可得【读码】 | 枚举值以客户端枚举为准；表数据只做交叉校验 |
| 路径清单 | `ServiceCode.cs`（348）+ 活动族动态码 | 可得【统计】 | 活动族从抓包/服务端路由补，不用常量表硬凑 |
| 路径 → 请求/响应类 | 客户端调用点 | **几乎不可得**（字面量 0 处、`BindToResponse` 28 处）【统计】 | 三源合并：①仓库 `CS:` 注释（446 类型，覆盖率 433/762）②抓包（请求体→类字段匹配）③命名约定（如 `XxxRequest` ↔ `/xxx/yyy`）+ 人工复核 |
| 必选性/默认值 | C# 声明 | 不可得（无 Required） | 抓包全量字段覆盖率 + 表数据校验 + 规则需要 |
| multipart 端点 | 无系统清单 | 只知 `savePixelArt` 一例【读码+实测】 | 抓包筛 `Content-Type: multipart/form-data`；生成器为每个端点保留 multipart 变体 |
| 真实请求样本 | `tmp/capture/index.db`（47,249 条） | 可得【统计】 | 作为 round-trip 语料与字段覆盖率基线 |
| 响应黄金样本 | 抓包响应 + `tests/http` 断言 | 部分可得 | 用设计文档 §6.3 的第 2 条验收（语义等价重编码） |

> 关键结论：**生成器的瓶颈不是「解析 C#」，而是「路径 ↔ 类型」与「必选性」两列**。这两列在客户端侧无权威来源，必须靠 `CS:` 注释 + 抓包 + 人工复核的**三源证据链**，且必须标 `inferred` 以便回归时重审。

### 5.2 生成器输出（对齐 `docs/design.md` §6.2）

1. `C2S_*/S2C_*` 结构体 + 解码/编码器（字段名 = JSON 键，类型 = §4.1 映射）；
2. 校验器（类型/范围/枚举；失败 → 业务错误码）；
3. 端点注册表：`normalized_path → (handler_id, req_type, resp_type, has_delta, is_multipart)`；
4. 错误码枚举（`ResponseStatus` + 各 `ResultCode`）；
5. 响应 schema 快照（字段/类型/必选性），作为回归基线；
6. 每端点**契约元数据**：来源证据等级（`client`/`cs-comment`/`capture`/`inferred`）。

### 5.3 不建议的做法

- ❌ 只从 `Torappu` 根命名空间生成（只有 304/299，漏掉 60% 的活动/UI 命名空间协议类）。
- ❌ 把 `ServiceCode` 当全部端点（漏 226 条活动路由与全部动态码）。
- ❌ 用 `tests/http` 反推客户端请求（它从不发 seqnum/deviceId/multipart，见结论 8）。
- ❌ 把 `deleted` 叶子或枚举字符串化口径写死（未定论/会漂移）。

---

## 六、流量与优先级依据

| 观测 | 值 | 来源 |
| --- | --- | --- |
| 游戏请求总量 / 响应字节 | 9,370 条 / 186.9 MB | research 05 §2.2 |
| `/building/sync` | **503 次 / 99.8 MB**（max 206 KB） | 同上 |
| `/account/syncData` | 53 次 / 73.8 MB（max 1.44 MB） | 同上 |
| `/account/syncPushMessage` | 302 次（次数第 2） | 同上 |
| `/u8/pay/getAllProductList` | 43 次 / 4.2 MB | 同上 |
| 响应 <1 KB 占比 | **69.9%**（6,550/9,370） | 同上 |
| 登录链路顺序 | network_config → login → syncData → syncStatus → syncPushMessage | research 04 §2.5 |

⇒ 优先级不完全等于流量：`syncData`（P0）与 `building/sync`（P1 域）合计 ≈ 174 MB，占响应字节 **93%**；但两者都是「低频大响应」，优化手段是**字节缓存/预渲染**而非提高 RPS（对齐 design.md §5.3）。【统计+文档】

---

## 七、歧义与未验证清单

| # | 项 | 现状 | 影响 | 建议 |
| ---: | --- | --- | --- | --- |
| 1 | 路径 → Request/Response 类映射 | 反编译树几乎不可见（0 处 `"/friend/` 字面量、28 处 `BindToResponse`）【统计】 | 生成器只能三源合并 | 以 `CS:` 注释（446）+ 抓包为主，命名约定为辅，全部标 `inferred` |
| 2 | `serviceCode` 前导斜杠 | 348 条中 **139 条无前导 `/`**（本文复算）；`Torappu.Network.ServiceCode.md:21` 却写「6 条」【统计·冲突】 | 拼接歧义 → 404 | 生成器输出 `normalize(code) = "/" + trim(code)`；保留原值 |
| 3 | 尾随空格/别名 | `MISSION_CONFIRMMISSION_LIST` 值含尾随空格；`/building/visitBuilding` 有 2 个常量别名 | 端点重复/匹配失败 | 归一化后去重，别名映射到同一 handler |
| 4 | `deleted` 叶子语义 | 三种口径并存【文档】 | delta 合并可能不生效 | 先按嵌套键树+null，抓包定论；做成可配置 |
| 5 | `syncStatus`/`syncPushMessage` 响应类型 | 全仓无专用 Request/Response 类【统计】 | 生成器无法从类生成 | 按 `PlayerDeltaResponse` + `api.md` 响应样例生成，抓包补字段 |
| 6 | `LOGIN` 的响应族 | `ServiceCode` 表注称「返回 `PlayerDeltaResponse` 首包」，实际 `Torappu.LoginResponse` 是平铺 5 字段【读码·冲突】 | 信封生成错误 | 以 `LoginResponse.cs` 为准；抓包复核 |
| 7 | multipart 端点集合 | 只确证 `savePixelArt`（`ActArkhubSavePixelArtRequest{brief}`）【读码+实测】 | 漏解析 → 400 | 抓包筛 multipart；端点默认产出 JSON+multipart 双解码器 |
| 8 | 活动族 serviceCode 全集 | 常量表仅 13 条 `/activity/*`；226 条活动路由来自实现面【统计】 | 契约漏项 | 从「客户端活动 Request 类 + 抓包 + 活动数据」三处收口 |
| 9 | `tests/http` 与真实请求的差距 | 0 处 seqnum/uid/deviceId/platform/multipart；登录只发 `{token}`【统计】 | 误把测试当契约 | 测试只作响应 oracle；请求契约以抓包为准 |
| 10 | `_ts_routes.json` 的静态近似 | 记录挂载相对路径（`/v2/*` 等），非最终路径；含 150 条控制面 | 路由统计偏差 | 只用于规模估计；最终路径以客户端 serviceCode 为准 |

---

## 八、复算命令（只读）

```powershell
# 1) ServiceCode：348 常量 / 347 唯一 / 无前导斜杠 139
$src='<ref>/Assembly-CSharp/Torappu.Network/ServiceCode.cs'
(Select-String -Path $src -Pattern 'public const string ([A-Z0-9_]+) = "([^"]*)"' -AllMatches).Matches.Count
# 2) 客户端协议类规模：763 Request / 702 Response / 549 delta 继承
Get-ChildItem '<ref>/Assembly-CSharp' -Recurse -Filter *.cs |
  Select-String -Pattern 'class \w+Request\b' | Measure-Object | Select-Object Count
# 3) 服务端静态路由：982 条 / 941 唯一（node 解析 tmp/_ts_routes.json 的 [源文件,路径] 二元组）
node -e "const j=require('<repo>/tmp/_ts_routes.json');const s=new Set(j.map(x=>x[1]));console.log(j.length,s.size)"
# 4) 活动族常量：13 条
(Select-String -Path $src -Pattern '= "/activity/').Matches.Count
```

> 口径提醒：本文件所有计数均为**本轮快照**（2026-11-03）；`tmp/` 产物 gitignored，跨轮引用前先确认存在（`tmp/cs-annotate/inventory.json` 当前**不存在**，需重跑 `scripts/cs-annotate/inventory.mjs`）。

## /gallery 模块服务码补充（2026-11-17）

ArtMagazine 使用独立 `Torappu.UI.ArtMagazine.ArtMagazineServiceCode`，不在全局 ServiceCode 表内。已在端点清单以 generic surface 登记 `getFirstRewards`、`changeMagazineSquad`、`saveDiyMagazineV1/V2`、`getThumbnailUrl`、`getCollectionRewards` 六条 POST，按原生请求／响应类实现 delta 信封；图片使用本地辅助 GET `/gallery/thumbnail`。规则、协议依据和验证边界见 [gallery 专题](../../../audit/gallery-2026-11-17.md)。
