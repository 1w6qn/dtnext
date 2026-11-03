# 04 · 客户端协议与线上硬约束（2.7.71 / 2.7.81 实测口径）

> 调研对象：明日方舟客户端网络层（反编译 `reference/arknights-2.7.71-csharp` 的 `Torappu.Network` 两程序集）+ 已完成抓包/真机验证的私服侧实现（`reference/opendoctoratepy-ex-public`，下称 ODPY）+ 本仓 `docs/` 既有实测记录。
> 目的：给出**新服务端不能违背的线上约束**，作为协议层与传输层设计的输入；不涉及业务数值。
> 证据等级：【读码】源码/常量直读；【实测】本仓或参考实现实际量测/抓包；【文档】既有文档结论；【推断】由读码推出、未复现；【未验证】无反例也没证据。
> 口径警告：`Torappu.Common` 是**桩程序集**（方法体多为 `return null`），`Torappu.Network` 横跨两程序集，**声明可读、实现不可读**（见 `docs/cs-annotations/findings/网络层发现.md` F-007）。凡"行为"级结论只能到调用契约层。

---

## 一、结论先行

1. **游戏 HTTP API 只认 JSON，不认 protobuf/FBS。** 请求体是 Newtonsoft 序列化的字符串（`MsgBundle.Serialize`），响应体是字符串反序列化（`RespMsgBundle.Deserialize`）。FBS/FlatBuffers 只用于**表数据**（61 个 `*_table.fbs`），与线上协议无关——设计私有二进制协议等于客户端不认。【读码】

2. **单玩家在协议层就是"准串行"的，且这是客户端内建机制。** 登录响应体给 `secret`、**响应头给 `seqnum`**；之后每个请求带 `uid/secret/seqnum` 三个头，官方会回写 `seqnum`，客户端据此推进。这条约束使"同一玩家并发多连接"在语义上不可用，**可以放心采用"每 uid 单写者"的服务端模型**。【读码+实测】

3. **真正的性能量纲是字节，不是请求数。** 单次 `/account/syncData` 响应 1.29–1.46 MB（gzip 后 ~200 KB），热更清单 3.2 MB（gzip 976 KB），首装资源 10+ GB。客户端大厅面板几乎**全部本地渲染**，登录后业务请求很稀疏 ⇒ 吞吐 = Σ(在线人数 × 单玩家字节速率)，热点是序列化/压缩/发送路径。【实测+文档】

4. **gzip 可用，但客户端是"自带解码路径"而非纯靠 HTTP 头。** 客户端有 `CONTENT_ENCODING_GZIP`、`GZIP_MAGIC_BYTES`、`_CheckIfGZip`、`_ReadWebRequestResponse(enableGZip)` ⇒ 它对响应做**魔数嗅探 + 手动解压**（【推断】：方法体在桩程序集，只能从常量名+签名推出）。但**不要对 `/assetbundle/*` 开 gzip**——会让响应变 chunked，破坏 Range 续传与回压。【读码+本仓实测】

5. **资源下载是与游戏 API 完全分离的第二条通道。** 形态是 `GET /assetbundle/official/{platform}/assets/{assetsHash}/{fileName}`，清单为 `hot_update_list.json`；客户端**用 Range 断点续传、会中途 abort、会对大包发 HEAD**；下载器是原生 SDK（taskId + Pause/Resume/GetDownloadSpeed）。这条链路的服务端形态是"静态文件 + CDN 语义"，不是业务 API。【读码+实测】

6. **登录链路 8 步，其中第 0 步 `network_config` 是硬门槛**：响应 `{sign, content}`，`sign` 用**客户端内置公钥**做 MD5-RSA 验签，失败直接抛异常。私服要么用配对私钥重签，要么改客户端公钥/hook。`content.configs` 的键必须是客户端的 `CUR_FUNC_VER`（2.7.81 = V078）。【读码+文档】

7. **协议红线集中在"客户端解析器只接受一种形状"**：字段类型不可变（`ItemBundle.type` 必须字符串）、`playerDataDelta`/`pushMessage` 不可缺、错误不能回 HTML 500、`ERROR_RELOGIN` 会把客户端拉回登录场景。这些不是"风格"，是**会导致死界面/停机的硬失败**。【读码】

8. **对高性能设计的直接含义**：协议层没有可选快路径，能优化的只有 ①预序列化/字节缓存 ②压缩分流 ③零拷贝静态下发 ④把每玩家状态做成单线程 actors、按 uid 分片 ⑤连接数≈在线数，长连接成本要算进容量模型。

---

## 二、事实与证据

### 2.1 请求/响应编码

| 事实 | 证据 |
| --- | --- |
| 游戏 API 全部 **POST**，仅 GET/POST 两种方法（`HttpMethod { NONE, GET, POST }`） | 【读码】`Torappu.Common/Torappu.Network/Networker.cs:20-28`；`docs/api.md:5` |
| Content-Type 常量只有三种：`application/json` / `image/jpeg` / `multipart/form-data` | 【读码】`Networker.cs:1357-1363` |
| 请求体与响应体都是**字符串**进出口：`MsgBundle<T>.Serialize(JsonSerializerSettings)`、`RespMsgBundle<T>.Deserialize(string text, ...)`，序列化器 Newtonsoft | 【读码】`Torappu.Common/Torappu.Network/MsgBundle.cs:8-35`、`RespMsgBundle.cs:7-33` |
| 大请求分流：请求体 ≥ `LARGE_REQUEST_THRESHOLD = 61440`（60 KB）走 `_CheckIfUseExtraLargeRequest`→`_PostExtraLargeReqeust`；multipart 的 JSON 部件名 `json`、文件名 `json_info` | 【读码】`Networker.cs:1390`、`:1399-1402`、`:1946-1962` |
| 二进制附件模型 `BinaryData { fileName, fileBytes, contentType, fieldName }`；入口 `SendMultiFormRequest(Request, BinaryData[])` | 【读码】`Torappu.Common/Torappu.Network/BinaryData.cs:6-22`、`Networker.cs:1793` |
| 已确认真实存在的 multipart 端点：`POST /activity/arkhub/savePixelArt`（抓包 2106 B）；官方返回 **HTTP 200 + body.statusCode**（业务失败也 200） | 【读码+实测】`app/ops/admin/official-ops.ts:250-258`、`app/server.ts:246-248` |
| **FBS/FlatBuffers 与线上协议无关**：61 个 schema 全是 `*_table`（activity/character/buff/enemy_database…），用途是把 `excel/*.json` 转 FBO | 【读码】`reference/OpenArknightsFBS-main/README.md:1-67` + `**/*.fbs` 文件名 |
| protobuf 只出现在**旁路 TCP 网关**（arkhub 30000 端口，长度前缀帧+protobuf payload），不是游戏 HTTP 链路 | 【文档】`docs/arkhub-gateway-protocol.md` §1-§3 |
| 反编译树里`*Request`/`*Response` 类规模巨大（数百到上千），但都是 JSON 结构体；无任何"请求体写成 FlatBuffers"的路径 | 【读码】`docs/archive/references/decompiled-source-analysis-2026-09-13.md:777-779`（含 greps 复算口径） |

> 设计含义：**线上协议没有第二选项**。私有二进制（存档/DB/内网 RPC）可以做，但对外必须 JSON。

### 2.2 一次业务请求的线上形状（含 seqnum，最关键）

| 事实 | 证据 |
| --- | --- |
| 请求头实测有效集合：`uid`、`secret`、`seqnum`、`Content-Type: application/json`、`X-Unity-Version: 2017.4.39f1`、`User-Agent: Dalvik/...`、`Connection: Keep-Alive` | 【读码+实测】`scripts/official-api.ts:259-272`；`app/ops/admin/official-ops.ts:225-233`（该文件是**私服以官服客户端身份**跑通的会话实现） |
| `POST /account/login` **响应头带 `seqnum`**，后续请求必须递增；缺头时本地 +1 | 【读码+实测】`scripts/official-api.ts:231-237`、`app/ops/admin/official-ops.ts:242-246` |
| 客户端 `Networker` 有 `m_seqNum` / `m_latestSucceedSeqNum` / `m_lastSeqNumFailed` 三个序号字段 | 【读码】`Networker.cs:1424-1436` |
| 响应信封：成功 `{"result":0,...}`；业务响应统一带 `playerDataDelta: {modified, deleted}` 与 `pushMessage: [{path,payload}]` | 【读码】`Assembly-CSharp/Torappu/PlayerDeltaResponse.cs:8-19`；【实测统计】`Assembly-CSharp` 内 **549** 处 `class ... : PlayerDeltaResponse`（grep 复算） |
| 全量初始化响应是另一族：`PlayerInitResponse { user: JObject, pushMessage }`；`SyncDataResponse : PlayerInitResponse { result, ts }` | 【读码】`Assembly-CSharp/Torappu/PlayerInitResponse.cs:9-19`、`SyncDataResponse.cs`（total 24 行） |
| 错误分层：`ResponseStatus`（`OK/ERROR_IGNORE/ERROR_RETRY/ERROR_SYNC_DATA/ERROR_RELOGIN/ERROR_TIMEOUT/ERROR_CLIENT/CANCEL/ERROR_SECURE_SYS/ERROR_UNKNOW`）+ `ResponseError{statusCode,error,message,code,level,errorStatus}` | 【读码】`Torappu.Common/Torappu.Network/ResponseStatus.cs`、`ResponseError.cs` |

**关于"单玩家串行/几个连接"的可判定结论**（区分证据等级）：

- 【读码】客户端存在**并发调度器** `UISender.SenderContext { preSendingObjs, sendingServices, pendingServices, HasBusyServices() }`，并给每个请求标 `ConcurrentType { NONE, ABORT, ENQUEUE, PARALLEL }` —— 说明**语法上允许并发**。
- 【读码】但交互层用 `Networker.isBusy` 直接封按钮：`if (!GameFlowController.isTransiting && !Networker.isBusy)` 才放行点击（两处）。即"有请求在飞"时绝大多数 UI 入口不可点。
- 【推断】`seqnum` 是会话级单调令牌，官方按响应头回写 ⇒ 同一会话内**并行发两个业务请求会打乱序号推进**，实务上只有同一时刻最多 1 个在飞的业务请求才安全。
- 【未验证】具体连接数：客户端同时内置 **BestHTTP + UnityWebRequest** 两套栈（`CheckIfUseBestHttp(url, isRetry)` 二选一），BestHTTP 有 `HTTPManager.MaxConnectionPerServer`（byte 类型，默认值未还原）。因此"几条 TCP"无法从反编译定量，**只能按"每在线玩家约 1 条长连接 + 偶发短连接"做容量规划**。

### 2.3 压缩与缓存

| 事实 | 证据 |
| --- | --- |
| 客户端**自带 gzip 解码路径**：`CONTENT_ENCODING_GZIP = "gzip"`、私有 `GZIP_MAGIC_BYTES`、`_CheckIfGZip`、`_ReadWebRequestResponse(request, enableGZip, ...)` | 【读码】`Networker.cs:1366`、`:1369`、`:1975`、`:1982` |
| 官方 CDN 的 `hot_update_list.json` 确实以 `Content-Encoding: gzip` 下发：3,240,080 B → **976,185 B** | 【实测】`docs/hot_update_list-与官方差异审查-2026-10-11.md:38` |
| 本仓实测压缩收益：`/account/syncData` 1,464,505 B → **200,039 B（7.3×）**，代价 +3.4 ms（p50 11.59→15.02 ms）；`/building/sync` 8.5× | 【实测】`docs/archive/architecture/性能调研-2026-10-10.md:107-114` |
| 压缩被明确**排除**两类路径：`/stream`（SSE）与 `/assetbundle/`——后者"再 gzip 只烧 CPU/事件循环，还把响应变成 chunked，破坏 Range 与回压语义" | 【读码】`app/server.ts:229-243` |
| 游戏 API 的 ETag **无意义**：全是 POST，客户端从不发条件请求 ⇒ Express 缺省为每次 `res.send` 算 sha1 弱 ETag（1.26 MB 体 1.62 ms）纯浪费；本仓已 `app.set("etag", false)` | 【实测+读码】`app/game/app.ts:25-30`、`性能调研-2026-10-10.md:15/312` |
| 资源侧反过来**依赖 CDN 缓存头**：ODPY 伪造 `Accept-Ranges/ETag/Last-Modified/Server: tencent-cos` 等一整套 CDN 头来喂客户端 | 【读码】`reference/opendoctoratepy-ex-public/server/other.py:30-42` |
| keep-alive：客户端显式发 `Connection: Keep-Alive`；服务端侧已配 `keepAliveTimeout: 65s`、`noDelay` | 【读码】`scripts/official-api.ts:270`、`docs/archive/architecture/性能优化-2026-10-21.md:163` |

> 结论：**压缩按端点分流**——游戏 JSON 开（收益 7×，CPU 可接受）、资源包/流式响应关；**ETag 只对 GET 静态资源有意义，POST 一律关掉**。

### 2.4 资源下载形态与并发

| 事实 | 证据 |
| --- | --- |
| URL 形态：`GET /assetbundle/official/{system}/assets/{assetsHash}/{fileName}`（ODPY 路由 + 本仓同形） | 【读码】`reference/opendoctoratepy-ex-public/server/app.py:232`、`app/ops/assets/asset.ts:141` |
| 清单 `hot_update_list.json` 实测 3,211,956 B（Android）；顶层 `versionId, abInfos, manifestName, manifestVersion, packInfos`，`abInfos` **15,308** 条、`packInfos` 57 条 | 【实测】`docs/hot_update_list-与官方差异审查-2026-10-11.md:29-32`、`docs/android-debug-workflow.md:552` |
| 客户端**用 Range 断点续传，且会中途 abort**；服务端必须正确处理 `close` 与回压（只等 `drain` 会永久挂住 handler） | 【读码+实测】`app/ops/assets/asset.ts:120-131、187-199` |
| 客户端/工具对**大包发 HEAD**；HEAD 必须只回头、不能把几百 MB 响应体读完（修复前 >30 s 超时） | 【实测】`docs/android-debug-workflow.md:555`、`asset.ts:157-162` |
| 单文件量级：`lpack_crart1/2.dat` = 372,877,145 / 375,175,433 B（`Content-Range` 总长与官方一致）；"客户端首次要下 10+ GB" | 【实测】`docs/android-debug-workflow.md:553`、`app/server.ts:238-239` |
| 下载器是**原生 SDK**，不是 C# 网络层：`HGGameUpdateSDK.Init/GetLatestGame/Update(updateType,useMobileData)→taskId/GetTaskState/Pause/Resume/Cancel/GetDownloadSpeed/GetDownloadedSize/GetTotalDownloadSize` | 【读码】`Hypergryph.GameUpdate/Hypergryph.SDK/HGGameUpdateSDK.cs:32-130` |
| 并发文件数：**未取证**（在 native 侧）；只能确认是"批量任务 + 进度查询"模型，非一次性单文件 | 【未验证】同上（C# 层无并发参数） |
| 客户端另有"资源修复"全量本地校验（一次 12,863 项、不耗流量）⇒ 服务器下发字节必须与清单 `totalSize/hash` 自洽 | 【实测】`docs/android-debug-workflow.md:556` |

### 2.5 登录与初始化链路（实测顺序）

真机抓包（Android 2.7.81 版本、私服）完整链路【实测】`docs/android-debug-workflow.md:516-530`：

```
(前置) GET  /config/prod/official/network_config         ← {sign, content}，MD5-RSA 验签
(前置) 热更：GET /assetbundle/.../hot_update_list.json   ← 3.2 MB（gzip 976 KB）
       POST /general/v1/send_phone_code
       GET  /user/info/v1/basic?token=...
       POST /user/oauth2/v2/grant
       POST /u8/user/v1/getToken
       POST /user/auth/v1/token_by_phone_password
       POST /account/login                                ← 返回 secret + 响应头 seqnum
       POST /account/syncData                             ← 返回 user 全量（1.3–1.4 MB）
       POST /account/syncStatus
       POST /account/syncPushMessage
       POST /user/online/v1/loginout
```

| 环节 | 约束 | 证据 |
| --- | --- | --- |
| `network_config` | `{sign, content}`；`sign` 为 `content` 的 MD5-RSA 签名，用客户端内置公钥校验，失败抛异常；`configs` 键 = `VersionCompat.CUR_FUNC_VER`（2.7.81 = V078） | 【读码】`docs/archive/references/decompiled-source-analysis-2026-09-13.md:730-743`、`docs/android-debug-workflow.md:506` |
| `/account/login` 请求体 | `{networkVersion:"5", uid, token, assetsVersion, clientVersion, platform:1, deviceId, deviceId2, deviceId3}` | 【读码+实测】`scripts/official-api.ts:213-227` |
| `/account/login` 响应 | `{result, uid, secret, serviceLicenseVersion, majorVersion}`（4+1 个字段，全平铺） | 【读码】`Assembly-CSharp/Torappu/LoginResponse.cs` |
| `/account/syncData` 请求 | 仅 `{platform: 1}`（极轻请求） | 【读码+实测】`scripts/official-api.ts:272` |
| `/account/syncData` 响应 | `user` 全量 + `ts` + `result` + `pushMessage`；本仓实测 1,290–1,465 KB | 【读码+实测】`PlayerInitResponse.cs:13-18`、`docs/design-spec.md:1793`、`性能调研-2026-10-10.md:13` |
| 登录后请求密度 | 大厅各面板**全部本地渲染**（数据来自一次 syncData），点开不产生请求；只有副作用动作（抽卡确认/进关/基建排班/签到）才打服务端 | 【实测】`docs/android-debug-workflow.md:566-569、623-625` |
| 失败语义 | 登录失败 `{"result":3}`（提示重新输入）；业务失败可能是 HTTP 200 + body `statusCode` | 【读码+文档】`docs/api.md:143`、`official-ops.ts:250-258` |

### 2.6 协议不允许做的事（红线清单）

| # | 红线 | 后果 | 证据 |
| ---: | --- | --- | --- |
| 1 | **不能改字段类型**（典型：`ItemBundle.type` 必须是字符串，客户端用 `StringEnumConverter`） | 反序列化异常 → 界面不渲染/卡住 | 【读码】`Assembly-CSharp/Torappu/ItemBundle.cs:14-23` |
| 2 | **不能缺 `playerDataDelta` / `pushMessage`**（几乎全员继承） | delta 不生效 → 客户端与服务器状态分叉 | 【读码】`PlayerDeltaResponse.cs:8-19`；grep 549 处继承 |
| 3 | `pushMessage.path` 必须落在客户端白名单（131 条 `UIPushMsgPath`） | 未知 path 被忽略或报错，推送失效 | 【文档】`docs/cs-annotations/契约速查-面向私服.md:22` |
| 4 | **不能对 POST 回 HTML 500**（Express 默认错误页） | 客户端 JSON 解析失败 → 直接报错界面 | 【读码】`app/game/app.ts:172-180` 注释 |
| 5 | **不能随手回 `ERROR_RELOGIN`**：客户端回调 `_ReloginCallback` → `GameFlowController.StartSceneAnyway("login")` | 玩家被踢回登录场景（重登/黑屏） | 【读码】`Assembly-CSharp/Torappu.UI/UISender.cs:601-610` |
| 6 | `serviceCode` **不能假设都有前导 `/`**：348 个常量里 **139 个不带**（如 `building/buildRoom`）；另有 1 条值带尾随空格（`MISSION_CONFIRMMISSION_LIST = "mission/confirmMissionList "`） | URL 拼错 → 404 → 功能不可用 | 【实测】grep `ServiceCode.cs`：348 常量/139 无斜杠；`:422` 尾随空格（复算命令见文末） |
| 7 | **不能改响应顺序/连接语义**（如资源包开 gzip 变 chunked） | 破坏 Range/续传/回压，客户端反复重试 | 【读码】`app/server.ts:237-240` |
| 8 | **表数据格式错误 = 客户端停机**（`DBLoader._DISPOSED_AlertDBFailedAndHalt()`） | 无法进入游戏 | 【文档】`契约速查-面向私服.md:49` |
| 9 | `deleted` 叶子取值口径（`null` / 键树 / boolean）**仓库有 3 种**，未定论 | 删物品/删关卡可能不生效 | 【文档】`契约速查-面向私服.md:19`（需抓包定论） |
| 10 | 不能依赖 304/ETag 省流量（POST 永不 304） | 纯浪费 CPU | 【实测】`性能调研-2026-10-10.md:15` |

**客户端解析成本**：1.4 MB JSON 在**服务端 V8** 上 `JSON.parse` = **5.68 ms / 1.26 MB**（222 MB/s），`JSON.stringify` = 4.85 ms（260 MB/s）【实测】`性能调研-2026-10-10.md:92-96`。客户端是 IL2CPP + Newtonsoft（比 V8 慢一个档），但**真机耗时无实测数据** ⇒ 只能确定方向：**响应体越大，客户端主线程卡顿越久**，这是"少发字节"而非"多发字段"的硬理由。【推断+未验证】

---

## 三、对高性能设计的启示（按可落地决策排序）

1. **传输层建模：每玩家 = 一条逻辑串行通道。** `seqnum` 顺序推进 + UI busies 门控 ⇒ 服务端可以也应当把同一 uid 的请求**串行排队**（单写者 actor），不需要为同一玩家设计并发写合并；不同玩家之间必须完全并行。这既符合协议，也让"无锁读 + 单写"成为可能。【推论自 §2.2】

2. **吞吐模型按字节建，不按 RPS 建。** 容量 = `在线数 × (syncData 频率 × 1.4 MB + 资源下载速率)`。登录风暴场景下 syncData 是唯一重端点（p50 11.6 ms/1.4 MB，本仓数据），优化优先级：**响应字节缓存（identity + gzip 双份）> 预序列化 > 压缩分级 > 其他**。【实测 §2.3】

3. **JSON 序列化是核心热点，做"一次序列化、多次发送"。** 状态未变时复用上一条响应字节（本仓已有 identity 字节缓存思路，`性能优化-2026-10-21.md:15`）；不要把 `stringify` 放在每请求路径上，更不要每请求重算 ETag/gzip。

4. **压缩策略：按端点分组，不做全局一刀切。** 游戏 JSON（>1 KB）走 gzip level 1（7.3×、+3.4 ms 可接受）；`/assetbundle/*`、SSE/长轮询必须 identity + `Content-Length`；不要给 POST 配 ETag。【实测 §2.3】

5. **静态资源必须按"CDN 语义"实现，不能按"业务 API"实现**：支持 `Range`（`206 + Content-Range`）、`HEAD`（只回头）、`ETag/Last-Modified`、`Accept-Ranges: bytes`；边收边发/零拷贝，禁止整包进内存；客户端 abort 时立刻释放上游。资源路径与游戏 API 应**分域/分端口/分进程**部署。【读码 §2.4】

6. **登录链路要能在"无热更"模式下被判定为"无需更新"**：`assetsVersion/clientVersion` 与 `HGGameUpdateInterface` 相邻；`network_config` 若是真验签就得换公钥或改签，否则登录前就卡死。这决定"自签证书/域名/公钥"三件套是**启动前置条件**，不是运维细节。【读码+文档】

7. **协议层不要设计"私有二进制 + 客户端插件"路线**：客户端解析器固定（Newtonsoft/JsonConvert），FBS 只吃表数据。若想省字节，正确做法是**减少下发字段/缩短键名（不可）/换传输编码（gzip）**，而不是换序列化格式。

8. **错误路径要按协议分层**：业务失败用 HTTP 200 + `result/statusCode`；只有真正的鉴权失效才考虑 `ERROR_RELOGIN`（会踢回登录场景）；所有异常必须回可解析 JSON（禁止 HTML 500），并保证 `playerDataDelta` 仍在信封内。

9. **服务端要做"seqnum 权威"**：为每个会话维护单调计数，登录时在响应头下发初始值，每次响应回写下一个值；对不连续/重复的 seqnum 做丢弃或重同步（`ERROR_SYNC_DATA`）策略——这是防重放与丢包重试的天然机制。

10. **长连接成本是容量模型的一等公民**：客户端显式 `Connection: Keep-Alive`，且每玩家近似常驻一条连接 ⇒ 在线 10 万人 ≈ 10 万条长连接（fd + 内核缓冲 + 每连接心跳）。这直接决定"每连接内存预算"和"是否用多进程 SO_REUSEPORT"。

---

## 四、未验证 / 风险

| # | 事项 | 现状 | 建议 |
| ---: | --- | --- | --- |
| 1 | **单玩家真实并发连接数** | BestHTTP 有 `MaxConnectionPerServer`（byte，默认值未还原）；UnityWebRequest 另一套；二者按 URL 二选一 | 真机抓包统计同 uid 的 TCP 并发数；规划按 1–2 条/人做上界 |
| 2 | **gzip 在真实客户端的接受度** | 客户端有 gzip 魔数嗅探与手动解压路径，但"是否默认发 `Accept-Encoding: gzip`"未抓包确认；本仓实测是**显式构造 Accept-Encoding** | 灰度：先只对大 JSON 端点开 gzip，抓包核对 `Content-Encoding` 与客户端解析 |
| 3 | **seqnum 的校验强度** | 客户端字段名/官方回写头已确证；"服务端是否强校验、跳号是否导致 `ERROR_SYNC_DATA`"未取证 | 私服先"接受并回写"，再逐步加强；保留跳号审计日志 |
| 4 | **multipart 的具体端点集合** | `SendMultiFormRequest` 在反编译树 0 调用点（调用方在未恢复方法体/Lua 内）；已实测 `arkhub/savePixelArt` | 按"任意端点都可能收到 multipart"做防御；解析器要支持 `boundary` 与二进制部件 |
| 5 | **`deleted` 叶子取值** | 仓库三口径并存，未抓包定论 | 新服务端先按"嵌套键树 + null 叶子"实现，抓包后对齐 |
| 6 | **客户端解析 1.4 MB JSON 的真机耗时** | 无实测；仅知服务端 V8 5.68 ms 为下界 | 用 Frida/Unity profiler 打点；同时按"字节数"而非"字段数"做预算 |
| 7 | **资源下载并发数与超时** | 原生 SDK 内部，C# 层无参数；本仓观察到"首字节等不到就重试" | 服务端必须保证**首字节延迟**（禁止整包读入再发）与 Range 正确性 |
| 8 | **`serviceCode` 前导斜杠的口径冲突** | 本文件实测 348/139；`docs/cs-annotations/findings/网络层发现.md` F-002 称"仅 6 条无前导斜杠"，`decompiled-source-analysis-2026-09-13.md:715` 称 139 —— **两文档互相矛盾** | 以本文件复算为准（139）；服务端统一做"补/去前导斜杠 + trim"归一化 |
| 9 | **`network_config` 真验签方案** | 本仓为占位 `sign`，靠 hook/换公钥绕过；"用私钥重签"未实现 | 若要免 hook，需生成与客户端公钥配对的密钥并重打包（见 `docs/apk-workflow.md`） |

**复算命令**（只读，供复核）：

```powershell
# ServiceCode 常量数 / 无前导斜杠数
Select-String -Path '<ref>/Assembly-CSharp/Torappu.Network/ServiceCode.cs' -Pattern 'public const string .* = "' |
  Measure-Object | Select-Object Count
# PlayerDeltaResponse 继承数（Assembly-CSharp）
Get-ChildItem '<ref>/Assembly-CSharp' -Recurse -Filter *.cs |
  Select-String -Pattern ': PlayerDeltaResponse' | Measure-Object | Select-Object Count
```

> 口径提醒：本文所有"字节数/毫秒数"要么来自本仓 `docs/` 的实测记录（带日期），要么标注为【未验证】；反编译源码只用于**契约形状**，不用于性能判断。
