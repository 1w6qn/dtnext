# 08 · OpenBachelor 工具链调研（M / C / G / CF / Insight）

> 调研对象：`D:\develop\DoctorateNext\tmp\obs\` 下五个只读快照 `OpenBachelorM-master`、`OpenBachelorC-master`、`OpenBachelorG-master`、`OpenBachelorCF-master`、`OpenBachelorInsight-master`（同一私服生态的外围工具；同目录另有 `OpenBachelorS-master`/`OpenBachelorSS-master`，本轮仅借 S 的 `mod_loader` 作加载端对照）。
> 调研口径：只读研究；未跑 git、未执行任何工具链/脚本、未启动游戏或抓包。证据均来自源码、README、以及本机只读量测。
> 证据等级：【读码】源码/注释直接可见；【文档】仓库 README/文件头所述；【统计】本机只读量测（行数/文件数/大小）；【推断】由证据推出、未复现；【未验证】无环境复现。
> 一句话：这套东西的“故事”是明日方舟（`com.hypergryph.arknights`、`ak.hycdn.cn`、`Torappu.*`、`prts___levels`），README 里的 “PvZ Online” 是改包/改名后的对外称呼（G 把包名改成 `anime.pvz.online` 且 app_name 改成 “PvZ Online”）；本报告以代码为准。

---

## 一、结论先行

1. **五个仓库都不含服务端**：M 是**离线资源 mod 构建器**，C 是 **Frida 启动器**，G 是 **APK 改包器**，CF 是 **Fiddler 重定向插件**，Insight 是**特定玩法的数据采集+胜率+模型管线**。它们对 Rust 服务端的价值是“规格与证据”，不是可直接复用的运行时代码。

2. **M 的产物能被 S 直接加载，契约只有一个**：`mod/<mod>/*.dat` 是 ZIP，内含“AB 相对路径 → AB 字节”，文件名是转义后的 AB 路径；S 启动时扫描、建 `asset_filename → zip` 映射、重写 `hot_update_list.json`，资产请求命中就发整个 zip、否则回落官方 CDN。
   ⇒ 这是 Rust 资产层最值得直接照抄语义的一段（`S mod_loader.py:34-116` + `S bp_assetbundle.py:83-170`）。

3. **M 的核心是“官方 fbs + flatc 解码/重编码”**：AB 里的表是 TextAsset 字符串 = `0x80` 字节头 + FlatBuffer；M 用官方 CDN 下载资源、`flatc --json/--binary` 与 schema 互转、在 JSON 层改数据后写回。AES 表（部分表）与 BSON 表走另一条装饰器链。
   ⇒ Rust 侧真正需要的是 **fbs 语料与 schema 版本矩阵**（1816 个 .fbs / 38 个客户端版本），不是 Python 实现。

4. **Chronosphere 不是“一张表修改”，而是“跨版本资源合并”的 mod**：把 2.5.04~2.7.51 的 16 个旧资源版本合并进 2.7.61（更旧的 2.0~2.4 由 `chronosphere_2461` 处理），重命名/追加 bundle、合并 anon 包与活动资产映射、迁移旧关卡 FlatBuffer，最终生成让新客户端能玩旧活动的 manifest+双语资源包。这是本套工具里工程量最大、也最有参考价值的一件。

5. **C 与“客户端不改协议”前提不冲突，但它是“改 host + 关校验”**：`java.js`/`native.js` 只把 `https://任意host/path` 换成 `http://127.0.0.1:8443/path`（保留 path/query），并关掉 Android cleartext 限制与证书信任校验；`adb reverse` 暴露 8443/8543/8544。路径契约不变 ⇒ 服务端按官方路径实现即可；但客户端因此**信任任意证书**，服务端侧不能把“客户端校验”当安全边界。

6. **G 是改包链**：apktool 解包 → 注入 frida-gadget（改名 `libflorida.so`）→ smali patch 加载 `florida` + 掏空 MTP 检测 SDK → 改包名/应用名/cleartext → uber-apk-signer 重签。签名必变，靠改包名与原包共存。MuMu 变体额外 patch `okhttp3.HttpUrl.get` 做 URL 重定向、替换反作弊库名。

7. **CF 只处理两类域名**：`hypergryph.com` 与 `yostarplat.com` 的请求被改成 `http://127.0.0.1:8443`，其余 host 直接 Ignore；CONNECT 用 `x-ReplyWithTunnel` 占位放行。`url.txt`/`fc.txt` 只是 Fiddler 安装器与更新检查地址的备忘，不是规则表。

8. **Insight 是“多线作战/敌决”专项分析**：Frida hook `Torappu.Battle.Scheduler._OnActionExecuted` 与 `Torappu.DataCenter.EnemyDuelDataCenter.AddTeamData` 抓 spawn key 与左右敌人数 → Flask 收 JSONL → CSV（有符号敌人数/胜负/幸存反事实）→ 每敌人胜率表 + LightGBM 二分类（test acc 0.814 / AUC 0.890）。数据来自客户端内存，不是服务端日志。

9. **给 Rust 服务端的取舍**：吸收 M 的 schema/编码/合并规格、S 的 mod 覆盖与资产回落语义、Insight 的“原始日志→特征→离线模型”分层；**不引入** C/G/CF 的运行期与 G 的改包产物，也不要把 flatc 子进程、pandas、Frida 放进服务进程。

10. **许可证是硬约束**：五个仓库**均无 LICENSE/COPYING/NOTICE**（glob 实测仅 README.md），默认版权保留、不可再分发；内容还大量派生自游戏资源、反编译类型与硬编码密钥。只能内部只读参考，不能随产品分发。

---

## 二、事实与证据

### 2.1 总览

| 仓库 | 语言/产物 | 规模【统计】 | 角色 | 入口 |
| --- | --- | --- | --- | --- |
| M | Python 3.12 + poetry + flatc.exe | 手写 13 个 .py / 2,212 行；生成 28 个 .py / 143,665 行；fbs 1,816 个 / 38 个版本（任务描述记 1855，按实测 1816）；fbs 合计 21MB | 离线 mod 构建 | `build-*.cmd` |
| C | Python launcher + TS(Frida) | launcher 约 911 行（.py/.cmd）；`rel/*.js` 260KB/94KB/145KB/454KB；8 个 `.encrypted` 源文件 | 启动/注入/重定向 | `main.cmd` |
| G | Python + apktool/uber-apk-signer | `main.py` 318 行 + patch/脚本；jar 27.8MB | APK 改包 | `build_apk*.cmd` |
| CF | C#(FiddlerScript) | `main.cs` 26 行 + 2 个 txt | Fiddler 重定向 | 装入 Fiddler |
| Insight | Python + TS(Frida) + 数据 | 源码约 465 行；jsonl 10MB / csv 9MB / LGB 模型 5.6MB | 数据分析 | `start/inject/reader/auto.cmd` |

补充：M 的 `src/openbachelorm/fbs_codegen` 是 flatc 生成的 Python 代码（`prts___levels_generated.py` 每版本约 0.38~0.42MB），**手写代码只有 2,212 行**；读 M 的真实逻辑只需看 `helper/resource/manifest/level_helper` 与 `src/mods/*/main.py`。

### 2.2 M（Mod builder）

**数据来源与表编码【读码】**
- 官方 CDN 前缀 `https://ak.hycdn.cn/assetbundle/official`（`helper.py:18`）；`.dat` 下载后是 ZIP，解出 AB（`helper.py:87-110`），下载器是 `aria2c` 子进程（`helper.py:41-68`）。
- AB 里的表 = TextAsset 的 `m_Script` 字符串（`resource.py:34-53`），格式为 `0x80` 字节头（`helper.py:140-148`）+ FlatBuffer；`flatc --json --raw-binary` 解码、`flatc --binary` 重编码（`helper.py:175-242`）。
- 三类表编码：① flatc（多数 excel 表、`enemy_database`、`prts___levels`）；② `0x80` 头去掉后 AES-CBC 解密成 JSON（`handbook_table/player_avatar_table/range_table/roguelike_table/sandbox_table/tech_buff_table/uniequip_data`，`helper.py:478-494`）；③ BSON（`battle_misc_table` 等，`helper.py:496-510`）。AES key/IV mask 硬编码在 `helper.py:245-251`（敏感，不应外传/写进产品）。
- 资源清单 `resource_manifest` 也是 FlatBuffer（`helper.py:565-595`；schema 见 `fbs/2.7.61/resource_manifest.fbs:1-21`：`BundleMeta{name,props,sccIndex,allDependencies}` + `AssetToBundleMeta{assetName,bundleIndex,name,path}`）。
- 客户端版本 → 资源版本是**硬编码表**（`const.py:84-201`，Android/Windows 各一套，覆盖 1.8.61~2.7.61）⇒ 工具链与版本强绑定。

**mod 产物结构【读码】**
- `resource.py:56-57`、`299-324`：每个被改 AB 写成 `mod/<mod_name>/<escaped_ab_name>.dat`，`.dat` 是 ZIP，内含一条 `<ab 相对路径>` → AB 字节；转义规则 `/`→`_`、`#`→`__`（`helper.py:71-72`），与 S 端 `get_asset_filename` 完全一致（`S util/helper.py:240-245`）。
- 若改了 manifest，额外写 manifest AB；跨版本 bundle 作为 `foreign_asset` 原样写入（`resource.py:319-324`）。
- M 的 README 说明用法：把 `mod/xxx/` 里文件复制到 OBS 的 `mod/` 并在配置开 `"mod"`（`README.md:21-23`）。

**Chronosphere = 跨版本资源合并【读码】**
- 入口 `src/mods/chronosphere/main.py:6-40`：目标 `Resource("2.7.61")` + 16 个旧版本 `Resource`（2.7.51 … 2.5.04）；`chronosphere_2461` 版本对应 2.4.61 及更旧（`chronosphere_2461/main.py:6-41`）；Windows 版只到 2.6.91 之前（`chronosphere_win/main.py`）。
- 流程（`manifest.py:382-676`）：`merge_src_res`（旧版本资产进 merger tree；活动 levels bundle 按 res 版本改名避免冲突，`manifest.py:446-455`）→ `merge_special_anon_bundle`（合并 anon bundle 内容）→ `merge_act_asset_map`（合并活动资产映射）→ `prep_merger_bundle`（下载旧 bundle 到 tmp）→ `migrate_level`（旧关卡用 src 版本 fbs 解码、dst 版本 fbs 编码，`manifest.py:550-583` + `level_helper.py:143-177`）→ `build_mod`（在目标 manifest 上追加 bundle 条目、分配新 `sccIndex`、依赖闭包、`assetToBundleList`，`manifest.py:598-676`）。
- 结论：产物是“改过的 manifest + 迁移后的旧活动 AB 包”的集合，客户端视角等于“旧活动还在”。

**FBS 工具链【读码】**
- `fbs/<client_version>/*.fbs`：每版本 15→61 个，总数 1,816；2.7.61 有 61 个（含 `resource_manifest.fbs`、`prts___levels.fbs`、全部 excel 表）。
- `run-fbs-codegen.cmd:1-18`：对 18 个客户端版本各执行一次 `flatc --python --gen-onefile --gen-object-api -o src/openbachelorm/fbs_codegen/vX_Y_Z/ fbs/X.Y.Z/prts___levels.fbs`；`level_helper.py:83-141` 按客户端版本选择生成的模块，用于关卡对象级迁移（`handle_obj_in_level` 等）。
- fbs 文件头写 `auto-generated, see https://github.com/MooncellWiki/OpenArknightsFBS`（`fbs/2.7.61/resource_manifest.fbs:1`）⇒ schema 来自社区逆向工程。
- 回归测试 `test/test_known_table.py:31-63`：对 21 个 Android 版本 + 8 个 Windows 版本做全表 no-op 解码，等价于“编解码兼容性矩阵”。

**S 端加载契约【读码】**
- `ModLoader.__init__`：配置 `mod` 为真才扫描；只认 `.dat` 且 `zipfile.is_zipfile`（`mod_loader.py:34-44`）；每条 zip entry 记为 `AbInfo` 并算内层 AB 的 md5（`50-81`）。
- `build_hot_update_list`：从源热更清单剔除被覆盖的 `abInfos`，再追加 mod 项；`cid` 从 **1,000,000** 起自增；`hash/md5` = **内层 AB** md5、`totalSize` = **整个 .dat zip** 大小、`abSize` = 内层 AB 大小（`85-110`）。这四者的口径是客户端校验/进度条的关键，容易抄错。
- `bp_assetbundle.py:83-115`：首次请求热更清单时下载源清单并构建；`hot_update_list.json` 请求返回改写版并把 `versionId` 改成请求的 res 版本；资源请求命中 mod 就 `SendFile` 整个 .dat；未命中回落官方源（`132-158`），开了 `redirect_asset` 则 302 官方 URL（`155-158`）。
- 两个 mod 目录：`mod/`（Android）与 `mod_windows/`（Windows）（`S const/filepath.py:54-55`）。

### 2.3 C（Client launcher）

**它做什么【读码】**
- 启动链：找模拟器（MuMu 16384+32n / LD 5555+2n，`adb.py:45-63`）→ 上传 `frida-server-17.9.1`（改名为 `florida-17.9.1`，`adb.py:25/76-134`）→ 杀旧进程 `florida-` → 起 frida-server（或 gadget 模式跳过）→ `adb reverse` 8443/8543/8544（`main.py:111-120`、`adb.py:221-225`）→ `adb forward` 本地 27042 → 设备 9443（su）/10443（gadget）（`main.py:122-129`、`adb.py:241-252`）→ 启动游戏 → 注入 `java.js/native.js/extra.js/trainer.js`（`inject.py:121-171`）。
- 配置开关（`conf/config.json`）：`host/port(8443)/multiplayer_port(8543)/icebreaker_port(8544)/frida_port(9443)/gadget_port(10443)/use_su/use_gadget/no_spawn/attach_pc/enable_extra/enable_trainer`；`load_config_*.cmd` 用 jq 覆写三个关键开关；`main_attach_pc.cmd` 走 PC 客户端（读 `ak_exe_filepath.txt`，`main.py:209-216`），此时期望 frida remote 27042（`inject.py:21-30`）。
- 包名按模式切换：su/frida-server 用官方包 `com.hypergryph.arknights`，gadget 用改包后的 `anime.pvz.online`（`const.py:4-15`）。
- trainer 有 17 个战斗作弊命令（`main.py:29-47`），extra 有三项体验增强（`pause_deploy/3x_speed/vision`）——这些是客户端行为，与服务端协议无关。

**重定向机制（由 `rel/*.js` 编译产物取证）【读码+推断】**
- 公共函数：`no_proxy` 为真则原样返回；否则对以 `http(s)://` 开头的字符串取 `://` 后第一个 `/` 的位置，返回 `proxy_url + path`（`java.js`、`native.js` 各一处）。即**只换 origin，不动 path/query**。
- Java 层（`rel/java.js`，类/方法名经 charCode 混淆）：解出/观察到 hook 目标包括 `android.security.net.config.ConfigNetworkSecurityPolicy.isCleartextTrafficPermitted`、`libcore.net.NetworkSecurityPolicy.setInstance`、`com.hypergryph.gameupdate.utils.OkHttpUtils$TrustAllCerts`、`com.hypergryph.platform.hgsdk.http.NetworkService$TrustAllCerts.checkServerTrusted`、`com.hg.sdk.MTPProxyApplication` —— 即“允许明文 + 信任所有证书 + 改写 URL”。
- Native 层（`rel/native.js` 尾部）：`il2cpp-bridge` + `Interceptor.attach` 一个导出函数，按 Il2Cpp 字符串布局读取 UTF-16 字符串、经同一重定向函数改写后写回新字符串；另有一批 il2cpp 方法 `implementation` 直接 `return true`（校验放行）。
- 结论：C 的注入**不修改协议体和路径**，只解决“把流量导到本地 + 让客户端接受本地凭据”；但它要求服务端是 HTTP 或自签 TLS（同时客户端侧被 patch 才信任）。
- 源码封闭【读码】：`src/script/*/index.ts`、`build_js_rel.cmd`、`src/helper/*` 均以 `.encrypted` 提交；`locker.py` 用 `sha256(key_v1.png)` 作 AES-EAX key（`locker.py:14-23/36-47/86-108`），仓库无该 png ⇒ 原始 TS 无法复现（未验证）。

### 2.4 G（APK patcher）

- 流程（`main.py:287-318`）：清理 → `apktool d` → 解压 `frida-gadget-17.9.1-android-arm64.so.xz` 为 `lib/arm64-v8a/libflorida.so` + `libflorida.config.so`（listen `127.0.0.1:10443`、`on_load:wait`；`--standalone` 时 `script-directory /sdcard/openbachelor`，`main.py:105-127`）。
- smali：`smali.patch:8-13` 在 `U8UnityContext.<clinit>` 里 `System.loadLibrary("florida")`；`smali_mumu.patch:8-16` 额外先 load `il2cpp`。
- manifest（`main.py:177-239`）：包名 `com.hypergryph.arknights`→`anime.pvz.online`（EN 同理）、`usesCleartextTraffic=true`、加 `MANAGE_EXTERNAL_STORAGE`、删 provider 与包名相关 permission；`modify_name()` 把 app_name 改 “PvZ Online”（`242-256`）。
- 检测 SDK（`misc.patch`）：把 `MTPDetection.onUserLogin` 与 `MTPProxyApplication.onProxyCreate` 改成空实现；MuMu 分支再把 smali 里 `"msaoaidsec"`/`"anogs"` 库名替换成 `"xlua"`（`main.py:258-268`）。
- MuMu 分支 URL 重定向（`proxy_patch_mumu.txt:3-105`）：给 `okhttp3.HttpUrl` 加 `redirect_url(String)`（源 `http://127.0.0.1:8443`），并重写 `HttpUrl.get(String)` 走它——与 C 的 Java 层等价。
- 签名：`uber-apk-signer.jar -a ... -o ak-g-apk`（`main.py:83-94`），签名必变；靠改包名与原包共存（`README.md:5`）。默认目标 APK `arknights-hg-2506.apk`（`main.py:12`），patch 通过 `git apply` 打到所有 `smali*` 目录（`main.py:130-162`），依赖本机 Git。
- 与 C 的对接：C 的 `use_gadget=true`/`gadget_port=10443` 对应；standalone 模式由 C `standalone_helper.py:30-40` 把 `rel/*.js` 推到 `/sdcard/openbachelor`。

### 2.5 CF（Fiddler addon）

- `main.cs:7-23`：`OnBeforeRequest` 只处理 hostname 以 `hypergryph.com` / `yostarplat.com` 结尾的会话，其余 `oSession.Ignore()`；CONNECT 时设 `x-ReplyWithTunnel` 放行；其余请求 `UriScheme="http"`、`host="127.0.0.1:8443"`。
- `url.txt` = Fiddler Classic 6.0.20261.7291 安装器下载地址；`fc.txt` = `https://api.getfiddler.com/fc/latest`（Fiddler 更新检查端点）——只是环境前提的备忘（推断）。
- 它只覆盖 API/鉴权域名，**不覆盖资源 CDN `ak.hycdn.cn`** ⇒ 资源仍走服务端 hot_update_list 指向或官方直连。
- **本套工具里没有“抓包回放”能力**：CF 只是重定向器（不解析/不留存报文），真正的抓包靠 Fiddler 自带；回放管线在 DoctorateTs 的 capture 体系里，不在本次 obs 调研范围（【读码+推断】）。

### 2.6 Insight（数据分析）

- 场景：`multiOperationMatch`/`act3enemyduel`（活动敌决），stage `act3enemyduel_01b`，每局 10 轮。
- 采集：`src/inject/main.ts:30-35` hook `Torappu.Battle.Scheduler._OnActionExecuted`，从参数对象读 `randomSpawnGroupKey/randomSpawnGroupPackKey` 并 `send`；`inject.py:8-20` 以 `"key|pack"` 为键 POST 到本地 Flask `/obi/update`。`src/inject/reader.ts:32-42` hook `Torappu.DataCenter.EnemyDuelDataCenter.AddTeamData`，读 `teamLeft/teamRight` 的 enemyId/count，左正右负，`reader.py` 实时打印 LightGBM 预测。
- 服务端：`src/openbachelori/main.py:17-45` 三个端点 `/obi/begin|update|end`，end 时整局对象追加写 `data/tmp.jsonl`；端口 7443。
- 数据：`data/*.jsonl` 15 个（`01a_1` + `01b_1..14`）；实例字段实测为 `activity_id/mode_id/stage_id/stage_seed/round_0..9_seed/survive_units[10]/born_units[10]/round_0..9_victor`。CSV 列构成见下条，`aug` 版额外追加 `group_id`。
- 分析链：`to_csv.py`（有符号敌人数、victor 归一 1/-1、对幸存方做反事实增广）；CSV 71 列实测 = 67 个敌人 + 3 个设备 one-hot（形如 `g1|g16`）+ label。`winrate.py`（按敌人统计出场/胜场，连 `activity_table`+`enemy_handbook_table` 出中文名与图标 markdown；产出 `winrate/*.md` 69 个表格行 = 67 数据行 + 表头/分隔）→ `models/baseline_lgb/train.py`（LightGBM 二分类 + GroupShuffleSplit 防增广泄漏）→ `pred.py` 在线预测。指标实测：train acc 0.966、test acc 0.814、AUC 0.890（`models/..._metrics.txt:2-6/21-25`）。
- 数据来源是客户端内存（Frida），不是服务端日志；服务端若要复用该模式，需要自己产出同样的 spawn/round 数据，Insight 不能直接接。

---

## 三、对 Rust 高性能服务端的启示

### 3.1 可直接吸收（规格层）

1. **资产覆盖平面（mod）**：Rust 侧建模 `AssetOverrideIndex: HashMap<asset_filename, OverrideEntry{zip_path, ab_path, ab_md5, ab_size, zip_size}>`；启动时扫描 `mod/`、`mod_windows/` 一次构建后**不可变发布**（`ArcSwap`/读多写少），请求路径零目录扫描。hot_update_list 预生成 Android/Windows 两份，版本切换时重建；`cid` 按 asset_filename 排序稳定分配（与 S 一致从 1,000,000 起）。
2. **热更清单四元组口径必须照抄**：`hash/md5`=内层 AB、`totalSize`=zip、`abSize`=内层 AB；覆盖项从源清单剔除、按 mod 优先级合并（S 只 warning 后者覆盖，`mod_loader.py:69-74`；建议 Rust 改成拒绝或显式优先级，避免不确定）。
3. **请求路径**：命中即零拷贝发送整个 .dat（`sendfile`/异步文件流），支持 `Range`、`If-None-Match`；ETag 不能用 AB md5（那是内层文件），用 zip 的 size+mtime 或单独 hash。未命中默认 302 官方 CDN（对应 S `redirect_asset:true`，零带宽），需要本地化时用 singleflight 合并 + 流式下载到 tmp + 原子 rename——不要沿用 S 的“文件锁 + 每 10s 轮询 `asyncio.sleep`”（`bp_assetbundle.py:149-150`）。
4. **安全校验（fail-closed）**：zip 条目数/解压总量上限；条目名必须是合法 AB 相对路径（拒绝 `..`、绝对路径、驱动符）；文件名正则白名单（S `is_valid_res_version/is_valid_asset_filename` 可作最小集，`S util/helper.py:232-237`）；重复条目、跨 mod 同名冲突显式报错。mod 是任意字节注入面，绝不能让“客户端会自己校验”当防线。
5. **多端口拓扑**：C/CF 证实客户端期望 8443（主）+ 8543（multiplayer）+ 8544（icebreaker）三类端口；Rust 侧至少要有独立 listener 或统一的端口映射策略（`C main.py:111-120`、`C conf/config.json`）。

### 3.2 只借规格、不借运行代码

1. **FlatBuffers**：Rust 用 `flatbuffers`/`planus` 读 M 的 fbs（`resource_manifest`、`prts___levels`、各 excel 表）是可行且高效的；但**不要把 flatc 子进程放进请求热路径**。若只在构建期/离线校验用，写进 build.rs 或独立 CLI；服务端“资源指路 + 存档/协议”本身不需要解析表格，只有做 mod 构建校验或服务端关卡计算时才需要。
2. **密钥不内嵌**：M 的表 AES key/IV（`helper.py:245-251`）与 S 的 battle log key（`S util/helper.py:248-265`）是逆向得到的游戏常量；Rust 产品不应硬编码，必要时走部署期配置且默认不实现。
3. **Chronosphere 合并算法**：bundle 重命名、`sccIndex` 追加、依赖闭包、`assetToBundleList` 追加、旧关卡 FlatBuffer 双 schema 迁移，是一份完整的“跨版本资源合并”规格；Rust 若要做活动回溯/官方资源补丁，应把它移植成**离线工具**（输入官方清单+资源，输出 mod 包），不要放进运行期。
4. **分析管线**：Insight 的“raw JSONL → 特征 CSV → 胜率/模型”分层可作服务端战斗日志/回放 sidecar 的蓝本（Rust：追加写 JSONL/Parquet，离线 DuckDB/Polars/LightGBM），但绝不在请求线程做 pandas/训练。

### 3.3 不应引入

- **C/G/CF 的运行期**：Frida、adb、apktool、改包 APK、Fiddler 都不属于服务端；且 G 的分支里有“掏空 MTP 检测 + 替换安全 SDK 库名”的改包手法，属明确的高风险操作，不应进入代码库或分发链。
- **C 的加密 helper/locker**：不可审计（缺 key_v1.png），也无法证明其行为；服务端不要依赖它。
- **Insight 的 Frida 采集器**：与 Rust 服务端无耦合；只借数据模型分层。
- **M 的 CDN 下载器/aria2 子进程**：Rust 侧应实现异步 HTTP 客户端 + 流式缓存，而不是外挂二进制。

### 3.4 设计前提的校正

- 私服客户端是被 patch 过的（信任任意证书、允许明文），因此“客户端会校验 TLS/证书”不能作为安全边界；认证、防重放、防篡改必须由协议 token/服务端校验承担。
- C/CF 只改 host，不改 path ⇒ 只要 Rust 服务端实现官方路径集合，客户端补丁不需要随服务端演进；反过来，任何“自定义路径”都会要求再改客户端，破坏“不改协议”的前提。

---

## 四、未验证与风险

1. **未跑任何工具链【未验证】**：没有执行 M 的 `build-*.cmd`/flatc、G 的 `main.py`、C 的 launcher、CF 插件、Insight 采集；所有“能生成/能加载”均来自读码 + 契约推导。S 有 `test/test_mod.py:10-20` 的单测可作旁证，但本轮未运行。
2. **C 的核心逻辑不可完全审计【未验证】**：`src/script/*`、`src/helper/*` 是 `.encrypted` 且缺 `key_v1.png`；本报告的 Java hook 类名由 `rel/java.js` 的混淆表达式解码得到，仍有 2 处表达式未解出；`rel/native.js` 被 attach 的导出函数名未确认。
3. **版本耦合是最大落地风险**：M 快照最高 2.7.61 / res 26-08-17（`const.py:86-87/184-185`），S 快照是 2.7.81 / res 26-10-22（`S conf/version.json:2-5`），G 默认 APK 文件名 `arknights-hg-2506.apk`（对应客户端版本未验证）。fbs/codegen/关卡 schema/热更清单都会随版本变，跨版本直接套用必失败；要先对齐版本再谈 mod。
4. **改包的法律/账号风险**：G 的 `misc.patch`（关 MTP 检测）与 MuMu 分支（替换 `"msaoaidsec"/"anogs"` 库名）旨在绕过检测；分发此类 APK 或用于联网有明确风险，本轮仅记录。
5. **许可证/合规**：五仓库无 LICENSE；内容含游戏表结构（fbs）、游戏常量（AES/battle-log key）、官方 CDN 路径与改包脚本，默认不可再分发。Rust 服务端对外交付时必须自研代码、自带资源，不打包 obs 的语料/工具/密钥。
6. **README 与代码不一致**：README 写 “PvZ Online”，代码是明日方舟；本报告以代码为准，README 仅作仓库对外描述记录。
7. **Insight 指标不能外推**：test acc 0.814 是同一活动分布内评估；模型（5.6MB）/数据（19MB）只覆盖一个 stage，不能当“通用胜率预测”能力。
8. **CF 的 Fiddler 语义未实测【未验证】**：`x-ReplyWithTunnel` 放行 CONNECT 后仍能改 host/scheme 的实际效果需真实 Fiddler 复现；本报告只按源码描述“它想做什么”。
9. **mod 目录冲突**：M/S 都假设“后加载覆盖”，但 S 只打 warning（`mod_loader.py:69-74`）；多 mod 共存时的资源一致性未定义，Rust 侧需补策略。
