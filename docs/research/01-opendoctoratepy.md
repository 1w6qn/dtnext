# 01 · OpenDoctoratePy-EX 调研（Python/Flask 全量私服）

> 调研对象：`D:\develop\DoctorateTs\reference\opendoctoratepy-ex-public`（pyproject 版本 **2.8.82**，下文简称 ODPY）
> 调研口径：只读快照；规模 78 个 `.py`、20,553 行（`Get-ChildItem + Measure-Object` 实测），688 处 `add_url_rule`（含 10 行注释）。
> 证据等级：【读码】= 源码直接可见；【文档】= 仓库 README/DEVELOP/账本所述；【实测】= 本机对快照做的只读量测；【推断】= 由读码/常识推出、未复现；【未验证】= 无环境复现。
> 交叉参考：`D:\develop\DoctorateTs\docs\absorb\opendoctoratepy-absorption.md`（下称「吸收账本」）。

---

## 一、结论先行

1. **它不是"高性能服务端"，而是一个"单机单人可跑通"的参考实现**：Flask 开发服务器 + `debug=True` + `threaded=True`（app.py:776），线程即请求、无 worker 上限、无队列、无错误处理器。它的价值在**协议形状与数据口径**，不在并发/吞吐。吸收账本也已把 `debug=True`、无 body 校验、单档账号模型、混淆自保护列为**红线**（账本 §七）。

2. **最大的性能问题集中在"存档即全量"**：`/account/syncData` 每请求 `read_json` 整份 5.27 MB 存档 → 注入十余张表的派生数据 → **把整个对象（compact 后实测 2,523,679 B）作为响应体返回**（account.py:43/879/885，量测见 §2.2）→ 再经 `run_after_response` 把同一份 5.27 MB **带 2 空格缩进**写回磁盘。未压缩、无 gzip 全仓 0 命中。

3. **缓存只有一档"全开或全关"**：`useMemoryCache` 打开 = 启动时把 `data/excel/*.json` 全部解析进一个裸 `dict`（README:70-72 称常驻 ≥0.4 GB）；关闭 = **每次 `get_memory` 都重新读盘解析**（utils.py:210-242），而全仓有 94 处调用点、`SyncData` 一函数内 17 处（account.py:58-68）。

4. **持久化是"读-改-写整包 + 异步落盘"，没有锁、没有原子写、没有备份**：`write_json` 直接 `open(path,"wb")` 截断写入（utils.py:75-94），失败只对 `OSError` 重试 5 次（累计约 3.0 s）。并发写同一账号 = 后写覆盖先写（丢更新）；读侧可能读到半截 JSON 且**全仓 0 个 `@app.errorhandler`**，即存档写坏后每个请求都 500。

5. **资源下发有正确的方向性取舍**：默认三态全关时对 bundle 请求**直接 302 指向官方 CDN**（assetbundle.py:64-67），服务端零带宽——这是最值得继承的一条；而 `downloadProxy`（整包入内存，assetbundle.py:49-60）与 `downloadLocally`（请求线程 `join` 等下载，assetbundle.py:145-164）是两种"有代价的本地化模式"，全仓 **0 处 `timeout=`**。

6. **msgspec 只被用在"手工编解码"路径上**：请求/响应主体仍走 Flask 默认 stdlib JSON（`MsgspecProvider` 定义了却从未注册，utils.py:52 全仓仅一处命中）；msgspec 的实际战场是 `read_json`/`write_json` 与少数 `dump_json` 端点。

7. **全仓只有一把锁**（`assetbundle.py:95`，用于合并同文件并发下载），其余共享状态（`memory_cache`、`current_app.extensions` 里的回放缓存、各模块级 `MODS_LIST`）都无锁——不是"加锁串行化"，而是"假设单人使用"。

8. **可复用度有限**：吸收账本实测 794 个 `def` 中 321 个是纯 202 桩、49 个红线，真正可吸收 423 个（账本 §三）——对 DoctorateNext 的用途是**协议形状字典**，不是实现范本。

---

## 二、事实与证据

### 2.1 运行时与并发模型

| 事实 | 证据 |
| --- | --- |
| 启动方式就是开发服务器：`app.run(host, port, debug=True, threaded=True)` | 【读码】app.py:776 |
| 启动脚本只有 `python server/app.py` / `poetry run python ./server/app.py`（cwd=仓库根，路径全为相对） | 【读码】start_local_server.cmd:4、start_server_poetry.cmd:2 |
| 初始化全部写在 `if __name__ == "__main__"` 里：`load_config → load_data → (可选) preload_json_data → 证书开关 → start_global_event_loop → character_star_calculate → load_admin_key → app.run` | 【读码】app.py:754-776 |
| 结论：**没有生产 WSGI 入口**。用 `flask run`/gunicorn 起服务会跳过上述全部初始化（内存缓存、事件循环、adminKey 都不存在） | 【推断】由 app.py:746 的分支结构推出 |
| 请求并发 = werkzeug 的 thread-per-request，无线程池上限、无排队、无背压 | 【读码】app.py:776 `threaded=True`【推断】werkzeug 语义 |
| `debug=True` 同时启用 reloader（双进程）与交互式调试器（500 页 PIN 控制台） | 【推断】Flask/Werkzeug 语义；吸收账本 §七 已将 `debug=True` 列为红线 |
| 全局事件循环：专起一个 daemon 线程 `loop.run_forever()`，`run_after_response` 用 `asyncio.run_coroutine_threadsafe` 投递，协程内 `asyncio.to_thread(func)` 落到默认线程池 | 【读码】utils.py:126-163、189-208 |
| 因此"响应后写盘"= 回落成线程池里的一次同步阻塞写；默认线程池容量 `min(32, cpu+4)`，写任务之间**无顺序、无合并** | 【推断】Python 标准库默认执行器语义；仓库内无自定义 Executor |
| 全仓唯一显式锁：`downloading_files_lock = Lock()`，只保护"同文件只下载一次"的字典 | 【读码】assetbundle.py:94-164 |
| 无 `RLock/Semaphore/Condition`、无全局数据锁；`memory_cache` 在运行期仍可能被写（`get_memory` 的 KeyError 分支会回填） | 【读码】utils.py:220-229 |
| 无 `@app.errorhandler/before_request/after_request`；20,553 行里仅 22 个 `except` | 【读码】grep 统计 |

**串行点/竞争点**：① 同一存档 `user.json` 的读-改-写（见 §2.5）；② `assetbundle.export` 里下载等待会阻塞请求线程；③ `config/prod.py` 对内存中 config 的**就地改写**（§2.6 第 6 条）。

### 2.2 序列化与协议

- **编解码器**：`Encoder(order="deterministic")`、`Encoder(order=None)`（保留插入顺序，供 `json_encode` 出 bytes）、`Decoder(strict=False)` 各一个（utils.py:29-31）。`read_json` 用 `Decoder.decode` 解析原始 bytes（utils.py:71-73）。
- **写盘带缩进**：`write_json` 先 `encode` 再 `msgspec.json.format(encoded, indent=2)` 才落盘（utils.py:75-84）→ **磁盘体积约为紧凑 JSON 的 2 倍**（实测见下）。
- **响应编码分两路**：少数端点手工 `return dump_json(obj)`（返回 str，Flask 会包成 `text/html` 的 Response）；绝大多数端点 `return dict`，走 Flask 默认 provider。`MsgspecProvider` 虽已实现但**从未挂到 `app.json`**（utils.py:52 全仓唯一命中，无注册点）⇒ 主体响应仍是 stdlib `json.dumps`。【读码 + 推断】
- **无压缩**：`gzip` 全仓 0 命中，无 `Content-Encoding` 处理。
- **请求侧**：`request.get_json()` 381 处、`request.data` 73 处，body 基本不做校验（吸收账本 §七 记为红线）。
- **实测响应体量**（对 `data/user/user.json` 直接量测，脚本只读）：

| 指标 | 数值 | 说明 |
| --- | --- | --- |
| user.json 磁盘体积 | **5,265,608 B / 201,841 行** | indent=2 的美化结果 |
| 同内容紧凑 JSON | **2,523,679 B** | `JSON.stringify` 后字节数，≈`/account/syncData` 响应主体量级 |
| `user` 顶层键 | **61 个** | 存档单层扇出很大 |
| battleReplays.json | 4,475,661 B | 另一份整包读写对象 |

> 结论：**一次 syncData ≈ 2.4 MB 未压缩响应 + 5.3 MB 缩进写盘**；客户端在登录/切页时会反复调它（吸收账本与 README 都把 `accountSyncData 函数耗时` 当基准指标，README:70-72）。

### 2.3 数据加载与缓存（`useMemoryCache`）

- **全量预载实现**：`preload_json_data()` 遍历 `data/excel` 下所有 `.json`，以**文件名去后缀为 key** 塞进模块级 `memory_cache: Dict[str, Any]`；单文件失败只记日志、不中断（utils.py:168-187）。
- **开关位置**：仅当 `server.useMemoryCache == true` 才调用它（app.py:761-763）；`load_data()` 另外无条件加载 `event_choices.json`/`shop.json`（utils.py:244-254，DEVELOP.md「load_data」节）。
- **`get_memory` 三条路径**（utils.py:210-242）：① 开关开 → 命中缓存，缺失则回填；② `key == "config"` 永远走缓存；③ 开关关 → **每次调用都 `read_json("data/excel/<key>.json")`**，不缓存。
- **调用密度**：`get_memory` 全仓 94 处；`account.py` 一个文件 17 处（`SyncData` 开头的 account.py:58-68 就占 10 处）、`rlv2.py` 16 处、`gacha.py` 10 处、`config/prod.py` 10 处。开关关闭时 `SyncData` 每请求 = 17 次整表磁盘解析 + 5 个零散 `read_json`（mails/squads/crisisV2/replay/user）。
- **README 的口径**（【文档】README:70-72）：开启后**启动常驻 ≥0.4 GB**，"略微降低 CPU 使用率与 `accountSyncData` 耗时"；关闭时启动约 100 MB、峰值约 0.2 GB。
- **启动开销线索**：预载是"串行 `os.listdir` + 逐文件 `read_json`"，无并发、无 mmap、无 schema；随后还要 `character_star_calculate()`（读 `character_table` 并重算星级，内含一段字符位移+异或的混淆校验代码，utils.py:268-297），`load_admin_key()` 打印管理密钥。【读码】启动总耗时【未验证】（未启动服务）。
- **没有的东西**：无懒加载阈值、无空闲驱逐、无按表引用计数、无缓存字节预算。全部表要么全在内存、要么每次读盘。

### 2.4 资源下发与热更（`downloadLocally` / `downloadProxy` / 302）

三种模式由 `config.assets` 决定（config/config.json:2-8 默认三者全 false），互斥关系在启动时纠正（app.py:767-769）：

| 模式 | 行为 | 证据 | 代价 |
| --- | --- | --- | --- |
| **默认（三者全关）** | 对 `/assetbundle/official/...` 非 `hot_update_list` 请求直接 `redirect(url, 302)` 到 `ak.hycdn.cn`，**服务端零流量** | assetbundle.py:62-67 | 依赖客户端能直连 CDN |
| **downloadProxy** | `requests.get(url)`（**无 `stream=True`、无 timeout**）→ `resp.content` **整包读进内存** → 以 `Response(content)` 原样回包，头从上游复制 | assetbundle.py:49-60；README:50-52 说明"不写盘、仅内存缓存并转发" | 大包（数十 MB）单请求峰值内存=包体；无背压；上游卡住则请求线程卡死 |
| **downloadLocally** | 未命中 → 起 `Thread(downloadFile)`，**请求线程 `join()` 等下载完成** 再 `send_from_directory`；用 `Lock`+`Event` 让同文件只下一次 | assetbundle.py:94-164 | 每文件 4 KB 的 `iter_content` 循环（assetbundle.py:103）；直接写目标路径、**无临时文件+rename**；多文件并行下载靠"多请求线程"，无并发上限 |
| **`/arknights/<path>` 代理** | 磁盘缓存 + 对 `.js/.css` 做 `https://web.hycdn.cn` → 本机地址的文本替换后返回 | assetbundle.py:167-201 | 同步 `requests.get` 无 timeout；吸收账本 §六 已登记 `not-copied` |

- **热更清单是最大的单点开销**：`hot_update_list` 请求每次都 `read_json(4.36 MB)` → 增删 `abInfos` → `write_json(`**约 4.26 MB 美化 JSON**`)` → `send_file`（assetbundle.py:112-143）；快照里两份清单分别 4,364,536 B / 4,264,485 B（【实测】目录量测）。
- **`downloadLocally` 模式下的隐藏线性扫描**：非清单请求会先 `read_json(./assets/<ver>/hot_update_list.json)`，再**遍历全部 `packInfos`** 比 `totalSize` 判断文件是否残缺（assetbundle.py:73-81）——按 pack 数 O(n)、按请求计 O(n)；这份清单不在 `memory_cache` 里，绕过了缓存。
- **正向手法**：`totalSize` 自愈（下载中断后下次请求能识别并重下）、`hot_update_list` 上游不可用时回退本地缓存（assetbundle.py:204-221）、`send_file/send_from_directory` 默认带 ETag/Last-Modified 支持 304【推断：Flask 3 `send_file(conditional=True)` 默认行为】。
- **安全/健壮性**：全仓 `requests.get(..., verify=False)` 遍布（assetbundle.py、config/prod.py），**0 处 `timeout=`**。

### 2.5 持久化（data/user）

- **格式**：单个巨型 JSON，顶层 `playerDataDelta/result/ts/user/pushMessage`（实测 top keys）；`user` 下 61 个键，含 `troop/building/rlv2/dungeon/gacha/...`（account.py 全函数读写）。
- **写入时机**：几乎所有写端点都是"同步 `read_json(SYNC_DATA_TEMPLATE_PATH)` → 改 dict → `run_after_response(write_json, data, 同一路径)`"，例如 user.py:792/826/842、act24side.py:118。`run_after_response` 共 **202 处**调用。
- **写入质量**（utils.py:75-94）：
  - 非原子：`open(path,"wb")` 先截断再写；无 `tmp+os.replace`、无 `fsync`、无 `.bak`、无版本号/校验和（全仓 `bak|backup` 仅 1 处无关命中）。
  - 重试语义窄：只捕获 `OSError/PermissionError`，`sleep(0.3*(attempt+1))` 重试 5 次（累计约 3.0 s），仍失败则抛给后台任务（无 `on_error`，只打 stderr）。
  - 序列化前先 `format(indent=2)`，再整块 `f.write`。
- **崩溃/并发后果**（【读码】+【推断】）：
  - 两请求并发改同一账号：各自读旧值、各自写全量 → **后写覆盖先写**（丢更新）；且两次写之间可能互相截断同一文件。
  - 写盘期间任何 `read_json` 都可能拿到半截 JSON → `msgspec` 抛解析错误 → 无 `errorhandler` → 500；仓库无自愈/回滚路径。
  - 进程被 kill 在 `f.write` 中间 → 存档永久损坏，只有手工恢复。
- **存档膨胀**：`SyncData` 把"派生数据"直接写进 `user`：基建 `building`（account.py:74）、剧情回顾 `storyreview.groups`（account.py:817-836 注入）、敌人图鉴全量（840-844）、勋章全量（847-856）、肉鸽关卡计数（860-865）、队伍 `squads`（808-810），最后整份 `return player_data` 并整份写回（879-885）。**用户态与派生态混在一份文件里**，这既是 5.27 MB 的成因，也是每次写盘代价的成因。
- **唯一的"高级"实现**（可借鉴）：战斗回放用 `stat().st_mtime_ns + st_size` 当版本号缓存解析结果，并用"读前 stat → 读 → 读后再 stat，前后一致才采用"避免撕裂读，缓存放在 `current_app.extensions`；另有 5 秒 `pendingCharConfig/pendingSince` 节流，避免同一配置哈希短时间反复重写（account.py:700-777）。
- **可观测性**：`SyncData` 用 `perf_counter` 计时后**只写一行日志**（account.py:881-883），不落指标、不分段。

### 2.6 性能缺陷清单（按影响排序）

| # | 位置 | 现象 | 后果 | 定性 |
| --- | --- | --- | --- | --- |
| 1 | account.py:43/879/885 | 每请求整包读 5.3 MB、整包回 2.5 MB、整包写 5.3 MB | 单请求 IO/CPU 与存档大小线性相关；账号越多越慢 | 【读码】+【实测】体积 |
| 2 | account.py:823-865 | 每请求重建派生结构（勋章/敌人/剧情回顾/关卡计数） | 纯 CPU 浪费，且把派生数据固化进存档 | 【读码】 |
| 3 | utils.py:83 | 落盘 `indent=2` | 磁盘与写字节数 ×2，格式化本身还多一遍遍历 | 【读码】+【实测】体积 |
| 4 | 全仓 | 0 gzip、0 `Content-Encoding` | 2.5 MB 响应裸传 | 【读码】 |
| 5 | utils.py:210-242 | 缓存开关关闭时每次 `get_memory` 都读盘 | `SyncData` 单请求 17 次整表解析 | 【读码】 |
| 6 | config/prod.py:100-103 | 把 `{server}` 就地替换进**内存中的 config** | 首个请求的 host 粘住，之后其他 host 的客户端拿到错地址（多设备/模拟器场景） | 【读码】+【推断】 |
| 7 | assetbundle.py:49-60 | proxy 模式整包入内存、无 timeout | 大包峰值内存 + 线程长时间占用 | 【读码】 |
| 8 | assetbundle.py:145-164 | 下载等待阻塞请求线程（`join`） | 慢下载期间客户端只能断等；多请求=多线程堆叠 | 【读码】 |
| 9 | assetbundle.py:73-81 | 每次 bundle 请求解析 4.36 MB 清单并线性扫 pack | `downloadLocally` 模式下的固定重税 | 【读码】+【实测】体积 |
| 10 | config/prod.py:29-53 | `autoUpdate` 分支把 `requests.Response` 直接赋给 `version` 再 `write_json` | 开了 autoUpdate 就该端点 500（不可序列化）；且无法解析出新版本 | 【读码】 |
| 11 | config/prod.py:299 | `os.makedirs(f"{cache_path}/index.html", exist_ok=True)`（目标是文件） | 第二次请求抛 `FileExistsError` → 公告页 500 | 【读码】+【推断】 |
| 12 | 全仓 | 无 `@app.errorhandler`、无统一异常包装 | 任一未捕获异常 = 调试器 HTML/500，客户端"被踹回登录页"（README 自述的短期目标正是"防 404/未知错误"） | 【读码】+【文档】 |

---

## 三、对高性能设计的启示（DoctorateNext 约束）

> 只列"可验收的约束"，不重复上节事实。每条给出 **ODPY 的坑 → DoctorateNext 的硬约束**。

1. **进程与并发**：不要复用 `Flask dev server + debug` 形态。约束：单一应用进程内**固定并发单元**（明确 worker/协程上限）、请求体大小与端点级超时、全局异常包装（任何异常都必须是可解析的协议错误，不能是 HTML 调试页）。启动/初始化必须在应用构造时完成，不依赖 `__main__` 分支，保证"被容器托管"和"本地直跑"是同一路径。

2. **每账号串行化，而不是全局串行**（这条同时参考了 DoctorateTs 的实测教训：单账号锁在 50 并发下把 p50 从 1.04 ms 拉到 30.8 ms、吞吐天花板约 1,200 req/s，见 `docs/archive/architecture/性能瓶颈实测-2026-09-24.md` §0 第 2 条）。约束：以 `accountId` 为 key 的**单飞（single-flight）串行执行体**，账号之间完全并行；存档写盘走"按账号合并的写队列"（同一账号短窗口内的多次修改合并成一次提交），而不是 ODPY 的"每次修改排队一次全量写"。**禁止**：全局锁包住请求处理。

3. **存档必须拆成"权威用户态 + 派生视图"**：只持久化用户态；派生数据（勋章全量、敌人图鉴、剧情回顾、队伍模板、关卡计数）在启动时**一次性**预计算为不可变视图，请求期只做引用/浅拷贝。验收口径：单账号存档字节数与"客户端首同步响应字节数"都要有硬预算（并写进 bench），不随仓库表膨胀线性增长。

4. **一次编码，禁止"美化写盘"**：落盘用紧凑 JSON（或二进制/列式），响应直接复用已编码 bytes，避免"编码 → 再 format → 再 f.write"三段式。**原子写**是硬性要求：`写 tmp → fsync → rename`，配 1 份 `.bak`（或按版本号保留上一版）+ 启动时校验/回滚；写坏了必须能自愈而不是 500。

5. **传输必须压缩**：2.5 MB 级响应不压缩没有生存空间。约束：对 `application/json` 与热更大清单优先 Brotli/gzip（按 `Accept-Encoding` 协商，压缩结果可缓存复用）；同时把"响应字节数"纳入端点基线表，避免出现"每次 syncData 都 2.4 MB"这种没人察觉的回归。

6. **表数据要"可驱逐的常驻"，不要"全有或全无"**：ODPY 的 `useMemoryCache` 是 0/1 开关（0.4 GB 常驻 vs 每请求读盘），中间态缺失。约束：表仓储暴露 `get(table)` 抽象，内部做懒加载 + 空闲驱逐 + 字节预算 + 命中率指标；派生索引（如按 id 建 Map）在加载时一次建成，而非每请求遍历。这条有现成量化参照：DoctorateTs 的 excel 空闲驱逐实测 heapUsed 212.1→142.7 MB（−32.7%），`docs/archive/architecture/内存与性能优化-2026-11-03.md` §0。

7. **资源分发的默认值应该是"卸载"**：继承 ODPY 最好的一条——默认 302 到 CDN / 静态托管，服务端不代理字节流。若必须本地化：`sendfile` + Range + ETag（304）+ **并发下载单飞去重** + 临时文件 `rename` 落地 + 每文件/全局并发上限（semaphore）。**禁止**：把整包读进内存再回包；**禁止**无 timeout 的上游请求（ODPY 全仓 0 处 timeout 是最容易复发的缺陷）。

8. **上游代理一律"流式 + 有界"**：任何 `fetch upstream` 必须有连接池、超时（连接/读）、最大响应体、并发上限、失败回退（ODPY 的 `_downloadHotUpdateList` 回退本地缓存是值得保留的形状）。

9. **配置渲染必须无副作用**：ODPY 把 `{server}` 就地替换进内存 config 的写法会粘住第一个 host。约束：配置在加载后 `Object.freeze`（或只读视图），响应按请求上下文（host/版本）**渲染出新对象**，并对渲染结果按 host 维度做缓存。

10. **可观测性当一等公民**：`perf_counter` 只打日志不够。约束：每端点 p50/p99、CPU/req、响应字节、存档字节、写盘次数与耗时、表命中率/常驻字节，全部进可复跑 bench；回归门禁用"配对 A/B"而不是"看起来快了"。

11. **可复用边界**：把 ODPY 当**协议形状与数据口径的字典**，不当实现范本。吸收账本 §六/§七 已明确 `/arknights/<path>` 代理 `not-copied`、支付/admin/混淆自保护/`debug=True`/无 body 校验为红线；引用它的"行为"时须逐条读码（794 def 中 321 是纯 202 桩）。

---

## 四、未验证与风险

1. **未启动服务，无端到端耗时**：`syncData` 的真实 p50/p99、启动耗时、`preload_json_data` 的常驻与加载时间都未实测。文中 2.52 MB / 5.27 MB 是**文件量测**，用于量级判断，不等于线上响应字节（响应是同一对象编码，量级一致）。
2. **0.4 GB / 100 MB / 0.2 GB 内存数字来自 README**（README:70-72），本轮未复测；`data/excel` 未随公开仓库分发，表规模无法量化，故无法把"缓存收益/代价"换算成本机数字。
3. **`debug=True` 的 reloader 是否真在双进程跑**：`app.run(debug=True)` 默认 `use_reloader=True`，属 Flask/Werkzeug 语义推断；仓库未显式传 `use_reloader`。【推断】
4. **msgspec 与 stdlib json 的实际占比**：`MsgspecProvider` 未注册是读码结论（全仓仅 1 处定义、0 处注册），但"有多少端点返回 dict vs 返回 `dump_json` 字符串"未逐端点统计；影响面结论为【推断】。
5. **失序/撕裂写导致 500 的复现**：由"非原子写 + 无锁 + 每请求读"推出，未构造并发用例复现。【推断】
6. **两处疑似 500**（`autoUpdate` 赋 `Response`、`prodGameBulletin` 对文件 `makedirs`）为读码定性，未运行触发。
7. **混淆自保护代码**（utils.py:268-297、account.py:550/709-711/762-766）经字符位移/字节异或 + `zlib.decompress` 解出内嵌字符串，用途按反混淆结果判为"许可/完整性校验"，未执行验证；按吸收账本红线**不吸收、不复刻**。【读码 + 推断】
8. **client 侧契约风险**：若 DoctorateNext 改小/改快响应（如压缩、紧凑 JSON、字段裁剪），须以真机客户端抓包验证其容忍度——ODPY 的 2.5 MB 全量响应能跑通，说明客户端接受大包，但不证明它接受"字段缺失/顺序变化"。
