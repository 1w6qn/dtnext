# 06 · OpenBachelorS 调研（Python 全量私服，FastAPI/PostgreSQL）

> 调研对象：D:\develop\DoctorateNext\tmp\obs\OpenBachelorS-master（从 reference\obs\OpenBachelorS-master.zip 解出；未跑 git）。
> 调研口径：只读快照 + 静态量测；未启动服务。规模【统计】：src/openbachelors 62 个 .py / 11,770 行（bp 34 文件/8,935 行，util 1,831 行），仓库 420.3 MB（res/excel 145.5 MB/59 文件、res_2461 92.5 MB/52 文件、data 6.5 MB）。
> 证据等级：读码=源码直读；统计=本轮只读量测；文档=README/CI/文档所述；推断=由读码与常识推出、未复现；未验证=无运行环境验证。
> 交叉参考：01-opendoctoratepy.md（ODPY，Flask 参考实现）、05-doctorate-ts-baseline.md（DoctorateTs 现状基线）。

---

## 一、结论先行

1. 身份确认：它不是 "PvZ Online"，而是明日方舟（Arknights）CN/EN 私服。README 第 3 行 "For PvZ Online" 是 OpenBachelor 全家族（C/S/SS/G/M 五个仓库）统一的玩笑文案；实际证据是一整条明日方舟 SDK/资源/协议链（§2.1）。不要被 README 误导。

2. 它比 ODPY 先进一代，但也不是高性能实现：FastAPI（async）+ uvicorn 开发态 / hypercorn -w 16 生产态（pyproject.toml:43-44），持久化用 PostgreSQL 的 3 个 json 列（db_manager.py:50-73），响应走 orjson（player_data.py:1303）。相对 ODPY（Flask 开发服务器 + 单份 5.27 MB JSON 读写）是架构性升级，但全仓 0 gzip、0 middleware、0 exception_handler、0 账号锁（grep 实测）。

3. 它最大的设计资产是"静态模板 + 稀疏 delta 覆盖层"存档模型：玩家存档只持久化 modified/deleted 两棵树（相对 data/tmpl.json + 各表派生的模板），由 OverlayJson 提供读写视图（player_data.py:827-916）。这天然比 ODPY 的"全量存档"小一个数量级，也是 ODPY/DoctorateTs 都可对照的第三条路。

4. 持久化写入是"每请求无条件读-改-写整行"：player_data_decorator 在每个受装饰端点末尾执行 build_delta_response() + await player_data.save()（player_data.py:1293-1294），无 dirty 判断、无防抖、无 per-uid 锁；DB 模式 = 1 次 SELECT（create_user）+ 1 次 SELECT（aggregator.load）+ 1 次 UPDATE（3 列全量覆盖）+ commit（player_data.py:1116-1121、1083-1096）。同账号并发请求会丢更新。

5. /account/syncData 是全量重活：它 player_data.copy() 深拷贝整棵模板树（内含全部干员/关卡/基建/肉鸽/沙盒派生数据）后整包返回（bp_account.py:54、player_data.py:888-895）；对比 ODPY 实测 2.52 MB 响应，OBS 模板更大（data/*.json 模板 1.6 MB + excel 派生），推断响应量级 3-8 MB 且未压缩。这是 Rust 侧必须做响应缓存/压缩的最强证据。

6. 模块划分清晰、数据驱动程度高：271 条路由（grep @router.get/post），其中 226 条挂 @player_data_decorator；肉鸽 5 套主题 Manager、抽卡 8 套卡池 Manager、沙盒 V2/V3 全部由 data/rlv2_data.json(498 KB)/crisisV2_tmpl/sandbox_tmpl(580 KB) 等数据驱动（§2.8）。但战斗结算普遍是桩（/quest/battleFinish 返回固定空奖励，bp_quest.py:66-98）。

7. 资源/Mod/热更三件套值得整套借鉴：bp_assetbundle 提供"本地缓存 + 文件锁 + aria2c 下载 + 可选 302 回源"（bp_assetbundle.py:118-191）；mod_loader 把 mod/*.dat（zip）里的 AB 名映射成伪 hot_update_list 条目并伪造递增 cid（mod_loader.py:83-110）；配合 mod 开关给客户端返回带随机后缀的 resVersion 触发全量热更（bp_config.py:64-89）。Chronosphere 类 mod 正是靠这条链挂进服务端。

8. 不可照搬的反面清单：16 worker × 每进程构建模板（内存放大，§2.2）；无 gzip/ETag；每请求无条件写库；读操作会往 delta 里写空 dict 占位（player_data.py:761-768）；商店等大量响应是硬编码陈旧数据（bp_shop.py:45-463）；244 处 await request.json() + 262 处裸下标取值，零 schema 校验；/user/login 固定 UID 123456789、secret 头即账号（bp_account.py:21-34、bp_user.py:113-168）。

---

## 二、事实与证据

### 2.1 "PvZ Online" 是玩笑：明日方舟证据链

| 证据 | 位置 |
| --- | --- |
| 资源 CDN 前缀：CN https://ak.hycdn.cn、EN https://ark-us-static-online.yo-star.com（ak=Arknights） | bp_assetbundle.py:37-46 |
| 版本号自动更新直接打官方接口 https://ak-conf.hypergryph.com/config/prod/official/Android/version | tool/version_updater.py:11-17 |
| 登录头 game_tag: "Arknights_EN"、version: 1.8.1 | util/helper.py:363-380 |
| 协议端点全为明日方舟形状：/account/login 与 /account/syncData、/gacha/*、/rlv2/*、/sandboxPerm/*、/building/*、/charBuild/*、/u8/*、/user/oauth2/v2/grant | src/openbachelors/bp/*（271 条路由） |
| 数据表来自 Kengxxiao/ArknightsGameData 的 zh_CN/gamedata/excel/（CI 每天拉取） | .github/workflows/update.yml:32-37 |
| 干员 ID/战斗日志密钥 char_...、AK_BATTLE_LOG_KEY、AES 解密 battle log | util/helper.py:29-34、248-265 |
| 玩家存档键名 troop/rlv2/sandboxPerm/crisisV2/building/dungeon；模板表白名单 | util/player_data.py:71-711、data/tmpl.json |
| 兄弟仓库 OpenBachelorM 文档明示 "chronosphere mod"、"official apk" | tmp/obs/OpenBachelorM-master/README.md |

结论：OpenBachelorS = 明日方舟私服主服务端，conf/version.json 声明 clientVersion 2.7.81 / resVersion 26-10-22-...、funcVer V070（对当前客户端版本的兼容性未验证）。

### 2.2 运行时与并发模型

| 事实 | 证据 |
| --- | --- |
| FastAPI 应用，lifespan 中打开/关闭 psycopg AsyncConnectionPool 与共享 httpx client | app.py:52-66 |
| 33 个 APIRouter 全量 include，truststore.inject_into_ssl() | app.py:72-106 |
| 开发：uvicorn --reload；生产：hypercorn -w 16（16 个 worker 进程） | pyproject.toml:43-44、start-dev.cmd:1、start-prod.cmd:1-3、Makefile prod 目标 |
| 有 WindowsSelectorEventLoopPolicy 特例（Windows 上 asyncio 兼容） | app.py:4-5 |
| 无 gzip/压缩、无 add_middleware、无 exception_handler、无自定义超时 | grep 实测 0 命中 |
| 仅两处显式超时：DB connect_timeout=3；工具脚本 requests 60s | db_manager.py:21、version_updater.py:8、link_updater.py:16 |
| 无账号级/全局锁（asyncio.Lock/threading.Lock 0 命中）；唯一锁是资源下载的文件锁 | util/helper.py:156-193 |
| 进程模型推论：模板在 import 期构建（player_data.py:714），16 worker 各自解析一遍 145.5 MB excel | 推断（结合 pyproject:44 与模块级构建点）；内存约 0.4-0.6 GB/进程 ⇒ 6-10 GB 总量，未实测 |
| 无鉴权：secret 请求头百分号编码截断 64 字符即账号名；/account/login 恒返回 uid=123456789、secret=token | helper.py:42-47、bp_account.py:21-34 |
| 错误处理=FastAPI 默认 500；无 body 校验（244 处 await request.json() 后直接裸下标） | grep 实测；bp_rlv2.py:1445-1462 仅对 MONTH_TEAM/CHALLENGE 返回 404 |

### 2.3 模块划分与 DoctorateTs 对应关系

| OBS 路径 | 职责 | DoctorateTs 对应 |
| --- | --- | --- |
| src/openbachelors/app.py | FastAPI 组合根、router 装配、lifespan | app/server.ts + app/game/routes.ts |
| bp/*.py（34 文件/8,935 行/271 路由） | 端点：account/user/gacha/rlv2/sandboxPerm/shop/quest/building/tower/crisisV2/活动族/SDK 静态响应 | app/game/modules/*（49 模块/583 文件） |
| util/player_data.py（1,308 行） | 模板构建、DeltaJson/OverlayJson、PlayerData 组合根、请求装饰器 | kernel/player-data-manager.ts + player-status.ts + response-projection.ts |
| util/db_manager.py、extra_save.py、battle_replay_manager.py | PG 连接池/建库建表、多用户存档、回放存取（DB/文件双实现） | core/db/player-data-repo.ts、replays 表 |
| util/const_json_loader.py | 扫描 conf/data/res、LazyLoadedConstJson 懒加载 + ConstJson 只读代理 | excel.ts eager/lazy 两档 |
| util/mod_loader.py + bp/bp_assetbundle.py | AB 名→mod 文件、伪热更清单、资源缓存/回源 | app/ops/assets/*、asset-hooks |
| util/helper.py | 回放编解码、AES battle log、文件名/版本校验、文件锁、aria2c 下载 | core/util/* |
| tool/console.py | Click CLI 直接改档（char/sandbox/rlv2/reset_key/reset_all/reset_db） | app/ops admin/TUI |
| perf/*.js | k6 压测脚本（见 §2.6） | scripts/bench、抓包回放 |
| const/filepath.py、const/region.py | 单点路径/区域常量（CN/EN、Windows/Android、data/、res/、sav/） | config 常量层 |

评价【读码】：分层是"薄 util + 厚 bp"，没有 ODPY 的 adminKey/事件循环回填等隐式全局；但 const_json_loader 用相对路径扫描 conf/data/res（const_json_loader.py:120-137），强依赖 cwd=仓库根，所有启动脚本都按这个假设写。

### 2.4 数据与持久化

存档模型（核心）

- 模板：build_player_data_template() 在 import 期从 excel 表派生整份初始玩家数据（全干员 90 级/满潜满专三、全关卡已通、全皮肤/家具/勋章解锁、固定时间戳 1700000000），返回 ConstJson（player_data.py:71-714）。
- 覆盖层：PlayerData = OverlayJson(OverlayJson(template, sav_delta), sav_pending_delta)（player_data.py:1186-1187）。DeltaJson 持有 modified_dict/deleted_dict；__getitem__ 读到 dict 时返回子 OverlayJson（player_data.py:735-916）。
- 持久化的只有 delta：文件模式 sav/delta.json + sav/pending_delta.json + sav/extra.json；DB 模式 player_data(delta, pending_delta, extra) 三个 json 列（db_manager.py:50-60、993-1055、1058-1096）。
- 回放：客户端传 base64(zip(json))，服务端 base64encode(zipfile.writestr("default_entry", json.dumps(...)))（helper.py:57-69）；DB 模式存 battle_replay(username, stage_id, json)（db_manager.py:62-71、battle_replay_manager.py:58-101）。

DB schema 与读写时机【读码】

    CREATE TABLE player_data (username varchar(1024) PRIMARY KEY, delta json, pending_delta json, extra json);
    CREATE TABLE battle_replay (username varchar(1024), stage_id varchar(1024), battle_replay json, PRIMARY KEY(username, stage_id));

- 启动：if config.use_db: init_db() 在 import 期同步建库建表，失败仅 warning 并回退文件存档（db_manager.py:102-110）——静默降级，运维上会"看起来正常但换了存储"。
- 每请求：create_user_if_necessary（SELECT→可能 INSERT，并发竞态）→ DBSaveAggregator.load（一次 SELECT 取 3 列）→ 业务 → build_delta_response → UPDATE 3 列 + commit（player_data.py:76-94、1069-1081、1083-1096、1293-1294）。
- 存档并发：无行锁/CAS/版本号，两个并发请求各自读到旧 delta、各自整列覆盖 ⇒ 后写覆盖先写（丢更新）。文件模式更差：aiofiles.open(path,"w") 截断后写（helper.py:132-137、extra_save.py:39-44），无 tmp+rename、无 fsync，多 worker 同写同一文件可能交错。
- 降级路径：use_db=false（仓库默认 config.json:4）+ multi_user=true（config.json:7）⇒ 每账号 multi_sav/<username>/；若把 config.json:7 改为 false 则单机单档 sav/delta.json。
- 读放大 bug：DeltaJson.get_child_delta_json 在读嵌套键时也向 modified_dict/deleted_dict 插入空 {}（player_data.py:761-768），而 build_delta_response 只折叠 deleted 不折叠 modified（1229-1233）⇒ 纯读请求也会把空 dict 持久化进 delta，长期缓慢膨胀【读码+推断影响量级】。

### 2.5 协议与响应形状

- 271 条路由，覆盖率明显窄于 ODPY 记录到的 688 条 add_url_rule【01 号文档】；未实现端点返回 {} + 空 delta（200），而非 404（grep：Response(status_code=404) 仅 2 处）。
- 两种响应形状：
  1. /account/syncData：{result, ts, user: <整棵玩家数据>, playerDataDelta:{modified:{},deleted:{}}}（bp_account.py:37-71）——首登/重登的全量同步。
  2. 其余 226 个受装饰端点：业务返回 dict → 自动附加 playerDataDelta（仅本次 pending 改动）→ Response(orjson.dumps(...))（player_data.py:1276-1308）。
- 编码：请求 await request.json()（stdlib）；响应 orjson.dumps（快），但未压缩、无 ETag/缓存头；/account/syncData 在 IS_DEBUG 时还会把整份 player_data 以 indent=4 写 tmp/player_data.json（bp_account.py:56-63）——默认 config debug=true（config.json:9），开发档每同步一次多一次 MB 级磁盘写。
- 渠道差异：同一进程内同时服务游戏协议与 Yostar SDK 协议（/common/* 是 bp_common.py 里约 1,360 行内联静态 SDK 配置、错误码表，bp_common.py:12-276、315-1363），/u8/* 为支付/协议桥（bp_u8.py），/yostar/get-auth（bp_yostar.py）。SDK 侧全部是常量响应。
- 登录/身份：/user/login 与 quick-login/detail 固定返回 ID/UID2/PID="US-ARKNIGHTS"、Token 原样回显（bp_user.py:113-168）；后续请求用 secret 头识别账号，任意客户端可换成任意 secret 访问他人存档（私服场景可接受，但要写进红线）。

### 2.6 性能相关（perf/ 与代码内手法）

- perf/account_syncData.js、perf/shop_getSkinGoodList.js：k6 脚本（import http from 'k6/http'），各自 vus: 30, duration: "10s"，每 VU 用独立 secret: k6_<vu_id> 模拟多用户，请求 POST http://127.0.0.1:8443<path>，只做 check(status==200)；无 thresholds/无断言门禁，未接入 Makefile/CI/poe（grep 仅 perf 目录出现 k6），本机未装 k6【统计+读码】。用途是手工跑：k6 run perf/account_syncData.js。
- 代码里能算"性能手法"的只有四处：
  1. orjson 编解码 + 手工 Response(bytes) 绕开 FastAPI 默认序列化（player_data.py:1303）；
  2. LazyLoadedConstJson：const_json_loader 只登记路径，首次访问才 json.load（const_json_loader.py:87-118）——但 build_player_data_template() 在 import 期触碰十几张大表，事实上变成 eager；
  3. delta 只回传改动（build_delta_response），把"响应体=改动量"而不是全量；
  4. functools.lru_cache 只用于共享 httpx client（helper.py:354-356）。
- 明确缺失（对 Rust 设计是反向清单）：无响应字节缓存、无 gzip/br、无 ETag/304、无 per-uid 锁/单写者、无写合并防抖、无连接池上限显式配置（AsyncConnectionPool(db_url, open=False) 用默认值，db_manager.py:34；16 worker × 默认 max≈10 ⇒ 可能触到 PG max_connections=100，【推断】）、无 metrics/tracing、无 slow-request 分段计时。
- 单请求固定成本（DB 模式，【读码】）：1 次用户存在性 SELECT + 1 次三列 SELECT + 1 次三列 UPDATE + commit；叠加 OverlayJson 每次嵌套读取新建对象 + 装饰器 inspect.signature 仅在 import 期做一次（1276-1283）。
- 重活归因（【推断】）：syncData 的 OverlayJson.copy() 深拷贝整棵模板 + orjson.dumps 整包；其余端点响应极小（{}+delta），但每请求都写库，QPS 上限更多受 DB 往返与锁竞争限制，而非 CPU。

### 2.7 资源、Mod 与热更版本

| 机制 | 事实 | 证据 |
| --- | --- | --- |
| 资源 URL 兼容 | 暴露 /assetbundle/official/{platform}/assets/{res_version}/{asset_filename}，与官方 CDN 同形 | bp_assetbundle.py:173-191 |
| 本地缓存 | 命中 asset/<res_version>/<file> → FileResponse；未命中：HEAD 校验（404 透传）→ aria2c 下载到 tmp/ → os.replace 原子落位 | bp_assetbundle.py:143-168、helper.py:196-229 |
| 回源两种模式 | redirect_asset=true 且非清单 → 302 官方 CDN（服务端零带宽）；默认 false → 落地缓存 | bp_assetbundle.py:154-158、config.json:8 |
| 并发同文件 | 以 URL 哈希做 tmp/*.lock 文件锁；抢不到 await asyncio.sleep(10) 轮询等待（10s 粒度、无超时） | bp_assetbundle.py:149-150、helper.py:156-193 |
| 热更清单 | 请求 hot_update_list.json：mod_loader.hot_update_list.copy() + 改 versionId，debug 时 dump 到 tmp | bp_assetbundle.py:94-105 |
| mod 注入 | 扫描 mod/*.dat（zip）→ 每个 AB 记录 md5/abSize/totalSize → 从清单剔除同名项 → 追加 cid 从 1000000 递增的伪条目 → 缓存 ConstJson | mod_loader.py:22-110 |
| mod 生效条件 | config.mod=true 时仅当请求的 res_version != 服务端版本 才尝试 mod；mod 未命中回退官方版本 | bp_assetbundle.py:132-141 |
| 触发客户端补齐 | mod 开启时 /config/.../version 返回随机后缀 resVersion（uuid4().hex[:6]）⇒ 客户端走热更流程拿到伪造清单 | bp_config.py:64-89 |
| 批量下载工具 | asset-downloader：ProcessPoolExecutor 8 进程 + 每进程独立 event loop；先用本机 APK/exe 里的 hot_update_list 做差集；pack 命中率 >80% 下整包、50-80% 附带整包，其余单文件 | tool/asset_downloader.py:30、73-171 |
| 版本矩阵 | conf/version.json(CN 2.7.81)、version_en.json、version_windows.json、version_en_windows.json、version_2461.json；区域由 const/region.py:9 硬编码 CN | conf/*、const/filepath.py:3-20 |
| 冻结自动更新 | res_lock 文件存 epoch；CI 仅在 now >= res_lock 时提交每日数据更新；res-locker 写当天 23:59:59 | res_lock:1（1700000000）、tool/res_locker.py:6-11、.github/workflows/update.yml:39-40 |
| 冗余数据 | res_2461（52 文件/92.5 MB，对应 version_2461.json 的 2.4.61）在 src 中 0 处引用（grep 2461 无命中）⇒ 疑似历史版本数据残留/手工切换用 | 【统计+读码】 |

### 2.8 游戏逻辑深度与硬编码

- 数据驱动状态机：Rlv2BasicManager 基类 + Rlv2Theme1/2/4/5/6BasicManager（bp_rlv2.py:45-1442）；AdvancedGachaBasicManager + Simple/Double/Single/Newbee/Limited/Normal/Linkage 7 个子类（bp_gacha.py:406-1569）；SandboxBasicManager 覆盖 V2/V3 全流程（bp_sandboxPerm.py:27-1519）。分派按 theme_id/卡池类型 if-else（bp_rlv2.py:1430-1442、bp_gacha.py:1569-1601）——Rust 侧可用 enum/trait 静态分派替代。
- 数据文件：data/rlv2_data.json 498 KB、data/gacha_data.json 17 KB、data/gacha_pool.json 10.5 KB、data/crisisV2/crisis_v2_season_{1..5}_1.json 0.76-1.08 MB/个、data/sandbox_tmpl.json 580 KB、data/rlv2_tmpl.json 787 KB【统计】。这些正是 LazyLoadedConstJson 的懒加载对象（按玩法首次进入才解析）。
- 战斗结算：/quest/battleStart 只记 cur_stage_id 并返回固定 battleId（bp_quest.py:47-63）；battleFinish 解 battle log（仅 debug 日志）后返回固定奖励空表（66-98）；saveBattleReplay/getBattleReplay 真正持久化回放（201-232）。沙盒 battleFinish 会按 sandboxV2Data.placedItems 回放建造/拆除（bp_sandboxPerm.py:103-150）——服务端校验的是"结算后的状态差异"，不校验战斗过程。
- 反作弊只有一处玩具实现：validate_is_cheat 把 battle_id 每字符 +7 后 base64 比对（helper.py:279-284）；battle log 用静态 key + 用户 pushFlags.status 派生 AES key 解密（248-265），不参与判定。
- 硬编码陈旧数据：/shop/getLowGoodList 400 多行内联商品表（bp_shop.py:45-463，含中文 displayName）、/common/config 整份 Yostar SDK 配置（bp_common.py:12-276）、活动/排行/匹配结果大量固定值（misc_bp.py:490-518）——升级客户端版本后极易与客户端数据校验冲突【推断】。
- 社交/多人：好友与排行桩实现（bp_social.py:12-63 返回空列表）；合作/对抗匹配由外部会话服承接：返回 serverAddress=multiplayer_addr（127.0.0.1:8543）或 icebreaker_addr（:8544）+ serverToken（misc_bp.py:462-487、650-696、config.json:13-14）——即 Python 侧只做 HTTP 状态机，实时对战不在本仓库（对应兄弟仓库 OpenBachelorSS，Go）。

### 2.9 工具链、CI、测试

- CLI（poetry scripts，pyproject.toml:47-52）：console（Click+prompt_toolkit，交互式改档：char/sandbox enemy_rush/season、rlv2 relic_layer/difficulty/char_buff、reset_key/reset_all/reset_db；console.py:32-406）、asset-downloader、link-updater（自动抓 APK/PC/MuMu/雷电下载链接写 link/*.txt）、res-locker、version-updater。
- 打包：PyInstaller（main.spec，两个 exe：main/console）+ 复制 conf/data/res/aria2c.exe（build_exe.ps1:1-3）；CI build_win.yml 仅在 commit message 含 [build] 时产出 Windows artifact（.github/workflows/build_win.yml:9-21）。
- 每日更新：update.yml 每 12 小时跑 version-updater && link-updater，并从 ArknightsGameData 拉 res/excel，在 res_lock 到期后自动 commit（update.yml:30-40）。
- 测试【读码】：6 个测试文件、约 280 行；test_player_data.py 是唯一有含金量的（209 行，覆盖 DeltaJson/OverlayJson 嵌套语义 + 装饰器 delta 断言）；test_db.py 依赖真实 PG、test_mod.py 与 test_download_file.py 访问外网（CDN/Chrome MSI）；CI 无 test job，测试靠手工 poe test。

---

## 三、与 ODPY / DoctorateTs 的差异与可借鉴点（结论）

1. 框架代际：ODPY = Flask 开发服务器 + thread-per-request；OBS = FastAPI async + 生产态 16 worker + 异步 PG 池。OBS 是"可多 worker 的原型"，但每 worker 重复加载模板与数据表，内存换并发。
2. 存档模型代际：ODPY 全量存档读改写（实测 5.27 MB 写/2.52 MB 回）；OBS 模板 + delta 覆盖层（持久化=改动量）。OBS 的模型对"玩家数据 = 模板全解锁 + 少量个性化"的私服场景高度契合，值得作为 Rust 存档设计的候选基座。
3. 写路径：ODPY 响应后异步写盘（线程池）；OBS 每请求同步 UPDATE 后返回。两者都没有并发正确性；OBS 多了 PG 的原子单语句，但仍丢更新。
4. 缓存：ODPY 全开/全关 memory_cache；OBS per-process 懒加载常驻、无驱逐、无字节预算。DoctorateTs 的 eager/lazy + TTL 驱逐 + 响应字节缓存是三者中最完整的。
5. 资源：ODPY 默认 302 CDN；OBS 默认本地缓存（aria2c + 文件锁 + 原子 rename + 可选 302）。OBS 的"缓存 + 回源开关"更工程化，但锁等待/无超时/10s 轮询是缺陷。
6. Mod/热更：OBS 独有"伪 hot_update_list + 随机 resVersion 后缀"的 mod 注入链，是 Chronosphere 类 mod 落地的关键，DoctorateTs 的 asset-hooks 可对照补齐。
7. 端点覆盖：OBS 271 条 << ODPY 688 条 << DoctorateTs 冒烟 988 条。Rust 侧必须用"客户端抓包端点矩阵"驱动实现，不能以 OBS 的覆盖率为目标。
8. 业务深度：OBS 在肉鸽/沙盒/抽卡状态机上比"纯桩"深（Manager 家族 + 大数据 JSON），但战斗/社交/支付/活动排行仍是桩；DoctorateTs 的模块面更宽。
9. 可观测性三者都弱；OBS 连 gzip/ETag 都没有，是"功能可用、性能未工程化"的典型。
10. 运维形态：OBS 有单文件 PyInstaller 分发 + 自动版本/链接更新 + 控制台改档，这条"开箱即用的私服分发"链路值得 Rust 版借鉴（doctorate.exe + 内置 console/TUI）。

## 四、对 Rust 高性能服务端设计的启示

1. 存档 = 静态基座 + 稀疏补丁（OBS 已验证可行）：把"全解锁模板"编译成只读、可 mmap/零拷贝的二进制资产（rkyv/postcard），玩家行只存补丁树。OBS 证明客户端接受"全量 syncData + 增量 playerDataDelta"这套协议，Rust 侧可在此之上把模板常驻共享（Arc/mmap）而非每进程解析 JSON。
2. 进程模型反过来选：OBS -w 16 × 每进程模板 ⇒ 内存×16（推断 6-10 GB）。Rust 应"单进程 + 多线程（tokio multi-thread）"，只读数据共享一份；若要多进程，必须共享内存/预编译资产或按 uid 分片并让每分片只加载必需表。
3. 每账号单写者：OBS 无锁导致丢更新。Rust 用 DashMap<Uid, Arc<Mutex<PlayerState>>> 或 actor（每账号一个任务/队列）串行化读改写，并把"响应 delta 生成"放在锁内、DB 写放在锁外，保证内存状态先一致。
4. 持久化写路径：防抖 + 合并 + 分区列：OBS 每请求整行 3 列覆写 + commit。Rust 应 200-500ms 防抖批量写、按顶层分区（troop/dungeon/rlv2/sandbox/building...）分列或单列 BLOB、只写脏分区、单写者 FIFO；DB 用 sqlx/deadpool 显式 max_connections，避免 16 worker × pool 默认值打爆 PG。
5. syncData 是首要性能靶子：OBS 每走一次深拷贝整树 + 未压缩。Rust 应：预序列化模板字节缓存 + 每账号 delta 合并层 + bytes 级缓存（版本号失效）+ gzip/br（level 1-3）+ ETag/304；目标对齐 DoctorateTs 的"0.5-1.0 ms 命中缓存"口径。
6. 请求收口与校验：OBS 用 Python 装饰器统一 load→handler→delta→save（好），但零 schema 校验（坏）。Rust 用 serde 结构体 + 显式 4xx 错误码，把"用户不存在/字段缺失/状态非法"从 500 里摘出来；错误码表可对照 bp_common.py 的 400+ 条 SDK CodeList。
7. 资源服务：Rust 直接实现 OBS 的三态（302 回源 / 本地缓存 / 边下边发）。用 tokio::fs 流式 + 临时文件原子 rename + 每 URL 单飞（single-flight）而不是 10s 轮询文件锁；FileResponse 等价物带 ETag/Last-Modified/304，热更新清单预序列化缓存（OBS 每次 copy()+重编码）。
8. Mod 链照抄语义、重写实现：Rust 用 zip crate 读 mod/*.dat，构建"AB 名→(mod 文件, md5, size)"索引，生成伪 hot_update_list（cid 递增、versionId 覆写），配 mod 开关 + 随机 resVersion 后缀触发客户端拉取；注意 OBS 的 md5 是全文件内存读取（mod_loader.py:60），大 mod 会有内存峰值，Rust 用流式哈希。
9. 数据驱动分派：把 Rlv2ThemeN/AdvancedGachaXxx 的 Python 继承家族映射为 Rust enum + trait，表数据编译期生成/启动期解析成强类型结构（serde + #[serde(deny_unknown_fields)] 过度会阻碍版本兼容，建议 permissive + 显式校验），避免 OBS 那种 400 行硬编码商店表。
10. 可观测性从 Day 1 建：OBS 只有 logger.debug(delta) 与 tmp/player_data.json dump；Rust 侧应内置 tracing span（auth→load→handler→delta→save→db）、每端点 p50/p95/p99 与 body 字节数，并把 k6 的 30 VU×10s 升级为带 thresholds 的 CI 门禁。

## 五、未验证 / 风险

1. 未启动服务、未跑 k6：本文所有吞吐/内存/启动耗时均为静态推断；启动时间、模板构建耗时、syncData 实际响应字节数【未验证】。建议后续用 ODPY 实测口径（2.52 MB）与 data/tmpl.json + excel 派生量估算交叉验证。
2. psycopg_pool 默认 min=4/max=10 来自上游文档，仓库未显式配置；16 worker × 默认池 vs PG max_connections 的冲突为【推断】。
3. hypercorn -w 16 的 worker 导入行为（是否 fork 后共享、是否每 worker 重新构建模板）为【推断】，需实测 RSS。
4. res_2461 用途：src 0 引用，判定为历史版本数据残留/手工切换备件，未验证。
5. 对客户端 2.7.81（resVersion 26-10-22）的兼容性未验证：funcVer V070、端点形状是否被当前客户端接受，需真实登录验证。
6. 硬编码响应与版本漂移：商店/活动/排行/签到等固定数据在客户端升级后可能触发本地校验失败或显示异常【推断】，未在真机复现。
7. 安全红线：secret 头即账号（可读他人存档）、无鉴权/限流、SDK 静态配置含疑似真实 key（bp_common.py:82-86 的 SLS AccessKey 等），仅可作研究用途；服务默认只绑 127.0.0.1:8443（config.json:2-3），对外暴露需另行加固。
8. 版权/合规：数据与资源全部来自官方 CDN 与 ArknightsGameData 镜像，仅限学习研究，不可分发。
9. 测试不可作为质量证据：6 个测试文件、无 CI test job，test_db/test_mod/test_download_file 依赖外网与真实 PG；覆盖不到 271 路由的绝大多数。
10. "PvZ Online" 文案已按玩笑处理；但同家族其余仓库（C/SS/G/M）README 同样写 "For PvZ Online"，引用时需注明。

## 六、关键文件索引（便于复核）

- 入口/框架：app.py、pyproject.toml:41-52、start-dev.cmd、start-prod.cmd、Makefile
- 存档核心：util/player_data.py:71-714/735-916/1099-1308、util/const_json_loader.py
- 持久化：util/db_manager.py、util/extra_save.py、util/battle_replay_manager.py
- 资源/Mod：bp/bp_assetbundle.py、util/mod_loader.py、util/helper.py:140-245、tool/asset_downloader.py、bp/bp_config.py
- 协议：bp/bp_account.py、bp/bp_user.py、bp/bp_quest.py、bp/bp_rlv2.py、bp/bp_gacha.py、bp/bp_sandboxPerm.py、bp/bp_shop.py、bp/misc_bp.py
- 数据/版本：conf/config.json、conf/version*.json、res_lock、data/*.json、.github/workflows/*.yml
- 压测/测试：perf/account_syncData.js、perf/shop_getSkinGoodList.js、test/test_player_data.py
