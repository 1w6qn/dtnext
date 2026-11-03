# 04 · 资源 / 热更 / 数据包结构

> 目的：把「资源面 + 官方数据包」清点成可直接生成代码/工具的结构清单（配合 [00-index](00-index.md) 与 [design.md §7/§10](../design.md)）。
> 口径：只读 `D:\develop\DoctorateTs` 与其 `reference/` 快照；未执行下载/解码/服务，未改任何文件。
> 证据：【读码】源码/注释直接可见；【统计】本轮对 JSON/目录的只读量测；【文档】仓库既有归档所述（带日期）；【方案】本设计的提案；【推断】由证据推出未复现；【未验证】无环境复现。
> 主快照：`reference/hotupdate/hot_update_list_26-10-29-15-35-15-96278206.json`（3,301,386 B，Windows；与 `data/config.json` 的 `version.windows.resVersion` 一致）。量测脚本口径见 §8。

---

## 一、结论先行

1. **热更清单是唯一「资源目录」**：顶层只有五个键 `versionId / abInfos / manifestName / manifestVersion / packInfos`；当前快照 15,623 条 `abInfos`、80 条 `packInfos`，`abInfos` 的 `totalSize` 合计 25,396 MB、`abSize` 合计 28,549 MB。【统计】
2. **`abInfos` 只靠 7 个字段描述一切**：基座 `name/hash/md5/totalSize/abSize`（+ `cid`），按资源类型追加 `pid/cat/meta/type`；四元组口径（`hash` 身份、`md5` 内容、`totalSize`=zip、`abSize`=解压后）是客户端校验/进度/续传的全部依据，抄错就静默失败。【读码+统计】
3. **`.dat` 是「单条目 ZIP」的下载产物**：文件名 = 清单 `name` 按 `/→_`、`#→__`、扩展名→`.dat` 转义；zip 内唯一条目是**目标 bundle 本体**（UnityFS）。本批 352 个样本里 337 个条目名为 `anon/<md5>.bin`、15 个为裸 `<md5>` ⇒ **读取方不能依赖条目名**，只取唯一首条目。【统计+读码】
4. **表数据在 anon bundle 的 TextAsset 里**：UnityFS v8（块信息 LZ4、数据块不压缩）→ SerializedFile v22 → TextAsset(ClassID 49) 的 `m_Name` 形如 `<表名><6位hex>`，`m_Script` 统一以 **128 B 签名头**开头，其后是 FBO（FlatBuffer）、AES-CBC JSON，或 BSON 三种载荷之一。【读码+文档】
5. **63 张表 ≠ 63 张 schema**：`OpenArknightsFBS` 61 个 `.fbs` = 57 张表 + `bake_muzzle_data` + `prts___levels` + `resource_manifest`；63 张表里恰好 6 张**没有 FBO schema**（`handbook_table/player_avatar_table/range_table/roguelike_table/tech_buff_table/uniequip_data`），走 AES-CBC JSON 分支。【统计+读码】
6. **`.idx` 是主清单**：`manifestName` 指向它，本身也是 `abInfos[0]`（`cid=1`、`versionId` 是其 `hash`、`abSize`≈35.8 MB 解压后）。内容 = `[128B 签名][resource_manifest FBO]`，schema 只有三个表：`BundleMeta{name,props,sccIndex,allDependencies}` / `AssetToBundleMeta{assetName,bundleIndex,name,path}` / 根对象 `{rawCount,bundles,assetToBundleList}`。客户端寻址链是「资产名 → bundleIndex → bundle 名」。【读码+文档】
7. **新设计的 data-package 应当是「构建期一次编译、运行期 mmap 只读」**：输入一个 resVersion 的清单 + anon bundle；输出 `pkg/<content_hash>/`（`tables/*.fbo` + 每表 `index sidecar` + `manifest.json`）。运行期零 JSON、零解析，冷启动 = 校验 manifest + mmap + 读索引头。【方案，design.md:290-306】
8. **资源服务按 CDN 语义、与 API 分离**：`GET /assetbundle/official/{platform}/assets/{resVersion}/{fileName}`；必须支持 `Range: bytes`（206 + Content-Range）、`HEAD` 只回头、连接 abort 立即释放、大文件边收边发；**禁止对 `.dat`/包做 gzip**（会变 chunked、破坏 Range/回压）。【读码+文档】
9. **mod 覆盖 = 只读索引 + 清单改写**：`mod/<platform>/*.dat`（ZIP，单条目 = bundle）→ 启动扫描成 `AssetOverrideIndex`；命中同名官方条目时**保留官方身份字段**（`name/hash/cid/cat/meta/pid/type`），只换内容字段；新增条目只在 `.idx` 已引用时才可能被加载 ⇒ 「mod 不能新增资产」是硬边界。【读码+文档】
10. **版本是四层绑定**：`clientVersion`（2.7.91）→ `manifestVersion`（V079，对应 `gamedata_const.DataVersion=79.0.0`）→ `resVersion`（26-10-29-…）→ 我们的 `content_hash`。内容包只服务「契约版本 + 数据版本 + resVersion」三者都匹配的客户端，否则启动即拒绝。【读码+方案】
11. **最大的数据风险不是格式，而是「静默沿用旧数据」**：anon 是内容寻址名，换内容即换文件名；若跳过判据只看「解码产物是否存在」，新 bundle 会被静默跳过（2026-10-09 实测 V077→V078：51 个新 bundle 未解码、整链沿用旧表）。跳过判据必须绑定「源 bundle 标识」。【文档+读码】

---

## 二、hot_update_list（热更清单）

### 2.1 顶层字段

| 键 | 类型 | 语义 | 证据/实例 |
| --- | --- | --- | --- |
| `versionId` | string | 资源版本（= 客户端 resVersion）。客户端靠它判断「要不要重新拉清单」；同时是 `abInfos[0].hash`（24 字符旧格式时代） | 当前 `26-10-29-15-35-15-96278206`；形态换代见 2.5 |
| `abInfos` | array | 全部可下载 bundle/产物条目（含主清单 itself），下载顺序/任务即其 `cid` | 15,623 条 |
| `manifestName` | string | 主清单 `.idx` 的文件名（32hex + `.idx`），等于 `abInfos[0].name` | `9728fde8c8a21ff89af7d61c2402efff.idx` |
| `manifestVersion` | string | 数据版本（表结构/内容批次），与客户端契约侧 `DataVersion` 对齐 | `V079` ↔ `gamedata_const.DataVersion="79.0.0"`、`data_version.txt` `VersionControl:79.0.0` |
| `packInfos` | array | 大包（`lpack_*`）聚合下载条目 | 80 条 |

- 体积：7 个快照 3,206,765 / 3,210,691 / 3,239,559 / 3,238,372 / 3,263,317 / 3,301,386 B（官方对 26-10-08 快照 gzip 3,240,080 → 976,185 B）。JSON 可无损 round-trip ⇒ 无 mod 时服务端可预生成/逐字节透传，无需重序列化。【统计+文档 `research/04:71`、`hot_update_list-与官方差异审查:40,207`】

### 2.2 `abInfos` 条目字段

| 字段 | 类型 | 出现 | 语义 | 客户端用法 |
| --- | --- | --- | --- | --- |
| `name` | string | 必有 | bundle 名：`<目录>/<文件名>`，可含 `#`；`anon/<32hex>.bin` 为内容寻址匿名包 | 决定落盘名与加载名；**必须与 `.idx` 引用名一致**才被加载 |
| `hash` | string | 必有 | bundle **身份**。普通 = 32hex（≠md5，稳定身份键）；anon = 4 字符内容令牌（`hash==md5`）；主清单条目 = `versionId` | 本地缓存/身份比较 |
| `md5` | string | 必有 | 内容校验。普通 = 32hex md5；anon = 4 字符短令牌（`meta&1` 时客户端**跳过** md5 校验） | 下载校验 |
| `totalSize` | int | 必有 | **可下载产物（`.dat` zip）**字节数 | 下载完成判据；服务端 Content-Length 必须等于它 |
| `abSize` | int | 必有 | **解压后 bundle** 字节数 | `fileInfo.Length == abSize` 一致性校验；不相等会被判脏/重下 |
| `cid` | int | 当前 100% | 全局序号：`abInfos` 1..N，`packInfos` N+1..N+M（全清单唯一）；决定下载任务 code | 任务管理/进度；mod 追加必须避开 |
| `pid` | string | 可选 | 所属大包名（`lpack_*`）：该条目随大包下载，不单独下 | 选择下载粒度 |
| `cat` | int | 可选 | 类别标记（1/2）；anon 中仅部分带，**不是**独立下载标记 | 分类/展示 |
| `meta` | int | 可选 | 位标志；`1 = ABMetaFlag.IGNORE_MD5`，同时表示「独立下载项」（anon 均带） | 决定是否单独请求 |
| `type` | string | 可选 | `voice_jp/voice_cn/voice_kr/voice_en/voice_custom/voice_basic/dyn_illust/video` | 包/优先级 |
| `thash` | string | 仅历史 | 2022-2024 清单出现，当前无 | — |

当前快照（26-10-29）字段组合分布【统计】：

| 组合（省 `cid`） | 条数 | 典型 |
| --- | --- | --- |
| `(base)`（无 pid/type/cat/meta） | 1,359 | 独立 `.ab`（shaders 等） |
| `+pid` | 11,969 | 打入 `lpack_*` 的普通 .ab |
| `+pid,type` | 2,127 | 语音、动态立绘、视频 |
| `+meta` | 127 | anon 表/配置（无 cat） |
| `+cat,meta` | 25 | anon 资源 |
| `+type` | 14 | `raw/video/*.usm` |
| `+cat` | 2 | 主清单 `.idx` 等 |

- 统计：`pid` 14,096 条；`anon/*` 152 条（`meta=1` 全命中，`hash/md5` 全为 4 字符）；`cat` 分布 `{1:19,2:8}`；`type` 2,141 条（`voice_cn/jp/en/kr` 各 468–495、`dyn_illust` 102、`video` 14）。【统计】
- 名称前缀 Top：`scenes` 4,975 / `audio` 2,810 / `avg` 2,645 / `arts` 1,420 / `battle` 702 / `building` 597 / `anon` 152 / `shaders` 19 / `raw` 15。【统计】

### 2.3 `packInfos` 条目字段

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `name` | string | 大包名 `lpack_*`（`init1..11/misc1..23/lcom/retro/dynilst1..2/char/furn/lart1..3/music1..3/vc*/scene1..18/v079`） |
| `hash` / `md5` | string | **恒为空串**（当前 80 条全部）；大包不做内容校验 |
| `totalSize` | int | 整个大包 `.dat` 字节数（实测 280–375 MB/包；`lpack_crart1/2` = 372,877,145 / 375,175,433 B【文档 research/04:88】） |
| `abSize` | int | 恒为 0（解压后语义对大包不适用） |
| `cid` | int | 续 `abInfos` 的全局序号（当前 15,624–15,703） |

- 合计 `totalSize` 21,759 MB；客户端按 `pid` 决定「下大包 vs 下单个 .dat」。服务端对大包只能原样透传，**不能通过改清单覆盖包内条目**（能力边界，见 §6.5）。【统计+文档】

### 2.4 主清单 `.idx` 条目

`abInfos[0]`（当前）：`{"name":"9728fde8…idx","hash":"26-10-29-15-35-15-96278206","md5":"ad02…","totalSize":3723695,"abSize":35820220,"cid":1,"cat":1}`。【统计】

- 下载名 = `<32hex>.dat`；zip 内条目 = `<32hex>.idx`，内容 = `[128 B 签名][ResourceManifest FlatBuffer]`（无 UnityFS 包装）。【读码 OBS-M `helper.py:565-595`；文档 `arknights-7z-analysis:156-166`：`idx_size`=34.8 MB 即解压后大小】
- schema：`reference/OpenArknightsFBS-main/FBS/resource_manifest.fbs` —— `BundleMeta{name,props,sccIndex,allDependencies:[int]}`、`AssetToBundleMeta{assetName,bundleIndex,name,path}`、根 `{rawCount,bundles,assetToBundleList}`。
- 寻址链：`assetName → assetToBundleList[i].bundleIndex → bundles[b].name → 该 bundle 文件`。**替换一个 bundle 必须让下发条目 `name` 等于 `.idx` 引用的官方名**；未引用的新条目「下载了也不会被加载」。【文档 `hot_update_list-与官方差异审查:101-107,147`】

### 2.5 版本与格式代际（实测 7 个快照）【统计】

| 快照 | manifestVersion | abInfos | packInfos | `abInfos[0].hash` 长度 | 主清单 |
| --- | --- | --- | --- | --- | --- |
| 26-08-07-10-51-39 | V077 | 15,151 | 81 | 24 | d2d36329….idx |
| 26-09-03-04-06-11_79371a | V077 | 15,151 | 81 | 24（与上一行字节相同，冗余文件） | d2d36329….idx |
| 26-09-09-08-18-15_d25676 | V077 | 15,167 | 81 | 24 | 8e12a09d….idx |
| 26-09-22-07-42-22_40345d | V077 | 15,298 | 78 | 24 | 084680bd….idx |
| 26-10-08-04-48-58-88290222 | V078 | 15,308 | 77 | 26 | f2cb10f8….idx |
| 26-10-22-13-56-52-86025105 | V078 | 15,424 | 73 | 26 | 6060387c….idx |
| 26-10-29-15-35-15-96278206 | V079 | 15,623 | 80 | 26 | 9728fde8….idx |

- resVersion 两代形态：旧 `YY-MM-DD-HH-mm-ss_<6hex>`（24 字符）、新 `YY-MM-DD-HH-mm-ss-<8hex>`（26 字符）；服务端若自造 mod 版本串必须保持对应分隔符与后缀长度（追加 `-m` 会让客户端静默跳过热更）。【文档 `hot_update_list-与官方差异审查:151-186`】
- 清单格式史：2020-07 只有 `fullPack/versionId/abInfos`；2022-03 起增 `packInfos` 与 `cid/pid/type/thash`；2025-09 起固定为当前五键（去 `fullPack`，增 `manifestName/manifestVersion`）。【文档 `hotupdate-scan-2026-10-06:157-168`】
- 表载体命名迁移：2024-10-30 起 excel 从 `gamedata/excel/*.ab` 迁到 `anon/*.bin`（此前 82 个 anon、gamedata 归零）⇒ 历史数据溯源要按两段式分别匹配。【文档 同上:168】

---

## 三、bundle / AB 层

### 3.1 `.dat` 容器与命名

- URL 文件名 = `transName(abInfos[i].name)`：扩展名替换为 `.dat`，`/`→`_`，`#`→`__`（例：`arts/dynchars/char_003_kalts_boc#6.ab` → `arts_dynchars_char_003_kalts_boc__6.dat`；`anon/<md5>.bin` → `anon_<md5>.dat`；`lpack_init1` → `lpack_init1.dat`）。【读码 `scripts/official-excel.ts:121-123`；OBS-S `util/helper.py:240-245` 同规则】
- 容器 = **单条目 ZIP**（`PK\x03\x04`；method 8 deflate 或 0 stored），条目内容 = 目标 bundle 字节。本批采样：60/60 单条目；全量 352 个中 337 个条目名 `anon/<md5>.bin`、15 个为裸 `<md5>`（历史/特殊形态）⇒ **读取方取唯一首条目，不匹配条目名**（`scripts/lib/dat-io.ts:95-102` 正是这么做的）。【统计+读码】
- 快路径：单条目 + deflate + 无 data descriptor + 非 zip64 时用原生 `inflateRawSync`（实测 472 MB/s vs pako 278 MB/s）；其余形态回退 JSZip。这条对 Rust 实现是直接参考（`zlib`/miniz 等价）。【读码 `dat-io.ts:1-101`】
- `totalSize` = 该 `.dat` 文件字节数（实测：`anon_0004793c….dat` 1,136,884 B 对应内层 1,147,060 B UnityFS）。【统计】

### 3.2 内层 AB（UnityFS）

- 已解析的 excel bundle 均为 **UnityFS v8**：头部大端；块信息 LZ4-block 压缩（infoMode 2/3），**数据块不压缩**（mode 0）；`flags&0x80` 时块信息在文件尾部；v7+ 16 字节对齐。→ SerializedFile **v22** → TextAsset(**ClassID 49**) 对象。旧/特殊 bundle 可能用 LZ4AK 模式，解析器需按 mode 分派、未知 mode 直接报错。【读码 `scripts/vendor/unityfs.ts:1-123`】
- TextAsset 对象字段序固定：`m_Name`(AlignedString) → `m_Script`(ByteArray) → `m_PathName`。m_Name 例：`character_table9fc534`、`buff_template_data`、`data_version`、`level_*/`skin_*` 等。【读码 `unityfs.ts:247-416`；统计 `textasset-names.json`】
- 解析器还支持 AssetBundle(142) 的 `m_Container`（key → pathId）——Lua 资产重打包用；**pathId 是 64 位散列（>2^53），必须保持 bigint/原值**，否则重打包后资产查找失败（实测症状 `Failed to load asset`）。【读码 `unityfs.ts:255-398`】

### 3.3 TextAsset 载荷布局（三类）

| 类型 | 布局 | 识别 | 典型表 | 证据 |
| --- | --- | --- | --- | --- |
| FBO（只签不加密） | `[128 B 签名][FlatBuffer]` | `script[128:132]` 小端 u32 = root uoffset，且 `0 < off < 4096` | 57 张有 schema 的表、`prts___levels` | 【读码】`official-excel.ts:204-218`；【文档】`ace-kill-criterion:249-254` |
| AES-CBC JSON | `[128 B 签名][16 B IV⊕mask][AES-128-CBC/PKCS7(JSON)]` | 上述 heuristic 不成立 → 解密后 JSON 解析成功 | 6 张无 schema 的表（§3.4） | 【读码】`official-excel.ts:184-202`；`lua-crypt.ts:2-36`；OBS-M `helper.py:245-269` |
| BSON | `[128 B 签名][16 B IV⊕mask][AES(AES-128-CBC/BSON)]`；`buff_template_data` 为**无 128 头**的裸 BSON | 解密后非 UTF-8/JSON | `battle_misc_table`、`buff_template_data`（服务端当前 63 表白名单不含，可暂不支持） | 【读码】OBS-M `helper.py:496-510`；【推断】服务端不消费 |

- 128 B 头 = **RSA-1024 / PKCS#1 v1.5 / MD5 签名**（覆盖 `script[128:]`）；Lua 同类布局 `[128 签名][16 IV⊕mask][AES 密文]`。【读码 `scripts/vendor/lua-crypt.ts:1-20,92`；文档 `ace-kill-criterion:249-268`】
- 当前 excel 管线只**读取**（跳过 128 B），不关心签名是否有效；若要**重打包/写回**，签名与信任锚是另一条链（换公钥/免验签），见 §8。

### 3.4 表格与资源的区分【统计】

- 服务端表集合 = 63 张（`scripts/official-excel.ts:80-98` 的 `TABLE_WHITELIST`），与 `reference/hotupdate/excel_json`、`data/excel` 的 63 个 JSON 完全一致（98.6 MB）。
- FBS：`reference/OpenArknightsFBS-main/FBS` 共 **61** 个 = 57 张表 schema + `bake_muzzle_data` + `prts___levels` + `resource_manifest`；**6 张表无 schema**：`handbook_table / player_avatar_table / range_table / roguelike_table / tech_buff_table / uniequip_data` ⇒ 走 AES-JSON 分支（与 OBS-M 的 AES 表名单几乎一致，差异见 §8）。
- 表名归一化：TextAsset `m_Name` 末尾 6 位 hex 是 bundle 侧后缀，`replace(/[0-9a-f]{6}$/,"")` 得表名（`schema-audit.ts:133`）；因此**不能硬编码 `character_table`**，必须「去后缀 + 白名单校验 + 唯一性校验」。
- `textasset-names.json` 是「dat 文件名 → {TextAsset 名, mtime}」缓存：35,703 B / 352 键 / 157 个不同名（63 表 + 关卡/皮肤/配置），mtime 用于失效。资源（非表）只能**解包后看 TextAsset 名**判定——`anon/*`+`meta:1` 既装表也装 Lua/关卡/皮肤，不能只看清单字段。【统计；读码 `official-excel.ts:148-182`】

---

## 四、data-package（新设计：构建期数据包）

### 4.1 构建流程（每 resVersion 一次）

1. 取该平台最新清单（或离线快照），按 `manifestVersion`/`clientVersion` 选定契约版本与 schema 版本。
2. 从 `abInfos` 过滤 `anon/*` + `meta:1`，下载 `.dat`（或复用缓存，校验 `totalSize`）→ 读唯一首条目 → 解析 UnityFS → 取第一个 TextAsset → `m_Name` 去 6hex 后缀，校验白名单且唯一。
3. 分派解码：`rootOff` heuristic → FBO；否则 AES-CBC（见 4.5）→ JSON；否则报错（BSON 暂不支持，显式失败）。
4. 产物：`tables/<table>.fbo`（**去掉 128 B 头**的纯 FBO 字节）+ `index/<table>.idx`（§4.3）+ `schemas/<table>.fbs`（或 schema 哈希引用）。
5. 生成 `manifest.json`（§4.4）并计算 `content_hash`（§7.2），原子落盘到 `pkg/<content_hash>/`。
6. 校验（63 张表全在、FBO 可读 root、记录数>0、索引可二分命中全部主键、sha256 重算一致）→ 原子写 `pkg/current` 指针 → mmap；旧包保留给 in-flight 玩家。任一失败不产出半包。

### 4.2 目录结构【方案】

    pkg/<content_hash>/
      manifest.json            # 版本、来源、每表 hash/解码方式/索引信息（§4.4）
      tables/character_table.fbo
      tables/item_table.fbo
      index/character_table.idx
      index/item_table.idx
      schemas/character_table.fbs   # 可选：生成期 schema 快照，便于复算
      source/tables.lock            # 可选：源 .dat 名 + md5 + totalSize（血缘，构建后可删）

- 运行期只 mmap：`manifest.json`（小，启动读一次）+ `tables/*.fbo` + `index/*.idx`；不读 `schemas/`、`source/`。
- `.fbo` 文件建议按页对齐起始（mmap 起点即 8 字节对齐，FlatBuffers 根 uoffset 读取安全）。

### 4.3 索引 sidecar 格式（`index/<table>.idx`）【方案】

    [0..4)  magic "DPI1" | [4..6) format_version=1 | [6] key_kind(0=u32,1=utf8) | [7] flags(bit0=已排序)
    [8..12) count u32 | [12..16) key_bytes u32 | [16..24) fbo_bytes u64 | [24..32) reserved
    [32 .. 32+4c)            record_offset u32[count]（记录在 .fbo 内的相对偏移）
    [32+4c .. 32+8c)         key_offset    u32[count]（字符串键池偏移；u32 键省略）
    [32+8c .. 32+8c+key_bytes) key_pool    UTF-8 键池（无 NUL；长度用 key_len 数组或 (off,len) 对）

- 查找：对 `key_offset/key_pool` 做二分（UTF-8 字节序）→ 得 i → `record_offset[i]` → 在 `.fbo` 上 `flatbuffers::Table::new(fbo, off)`，调用生成 accessor；整型键直接对 `u32[count]` 二分。
- 为什么需要它：表在 FlatBuffer 里通常是「键值对 vector」（`dict__string__clz_X`），线性扫描是 O(n)；sidecar 把主键排序/偏移搬到构建期，运行期 O(log n) 且零分配。
- v1 只做**主键索引**；跨表引用（char→skill、stage→enemy）由生成 accessor 按嵌套结构访问，热点连接再单独加 `ref/*.idx`（同一格式，key=源 id，value=目标记录偏移数组）。

### 4.4 `manifest.json` 字段【方案】

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `format_version` | int | 数据包格式版本（与 Rust 访问器版本绑定；不兼容就拒绝加载） |
| `content_hash` | string | `blake3:<hex>`，见 §7.2；目录名同值 |
| `generator` | object | `{name:"data-package", version:"x.y.z", built_at:"..."}` |
| `client_version` / `major_version` | string | 生成时对齐的客户端版本（2.7.91 / 2.7.91） |
| `res_version` | object | `{windows:"26-10-29-15-35-15-96278206", android:"..."}`（哪些平台的数据被合并；表内容跨平台一致，见 §8） |
| `data_version` | string | 清单 `manifestVersion`（V079） |
| `gamedata_data_version` | string | `gamedata_const.DataVersion`（79.0.0），与 `data_version.txt` `VersionControl` 一致 |
| `manifest_name` | string | 源主清单 `.idx` 名（血缘/排障） |
| `schema_set` | object | `{name:"OpenArknightsFBS", sha256:"..."}` —— 生成期 schema 集合指纹 |
| `tables` | array | 每表一条（见下） |
| `checks` | object | `{tables_expected:63, tables_present:63, total_bytes:N}` |

每表条目：`{name, textasset_name, source:{dat, ab, md5, totalSize, abSize}, decode:"fbo"|"aes-json", fbo:"tables/<name>.fbo", fbo_sha256, fbo_bytes, index:{file, key:"string"|"u32", count, sha256}, schema:{file, sha256}|null}`。

### 4.5 解码分派与 AES/BSON

- 分派顺序（必须 fail-fast，不做「猜两次」）：① `len(script) < 128+4` → 报错；② `script[128:132]` uoffset 合法（`0<off<4096` 且 `128+off` 可读）→ 用 schema 建 FBO 并**立即 verifier/root 读取**，失败则报错（不回退 AES，避免把 AES 误判成 FBO 后静默错位）；③ 否则 AES-CBC 解密（key = mask[0:16]，IV = `script[128:144] ⊕ mask[16:32]`，密文 `script[144:]`，PKCS7 去填充），JSON 解析成功即 AES 表，UTF-8 非法 → 判定 BSON 未支持并显式失败。【读码 `official-excel.ts:184-222`；`lua-crypt.ts:34-59`】
- AES 表同样要生成 FBO 才有统一零拷贝：构建期用对应 `.fbs` 把 JSON 编码成 FBO（等价 OBS-M 的 `flatc --binary`）；若该表无 schema（当前 6 张正是无 schema），则**保留原始 JSON 字节 + 专用访问器**并在 manifest 标 `decode:"aes-json"`，运行期不得进 flatbuffers 路径。JSON→FBO 的往返必须做 golden 对拍（同一 bundle 先 decode 再 encode，再 decode 与首解逐字段相等）。
- 密钥属游戏常量（`lua-crypt.ts:34` 的 mask 与 excel 管线共用）：**只允许出现在构建期工具源码/构建机环境，不得进入运行期二进制、日志与产物**。【方案+安全】

### 4.6 失败模式（必须显式失败，禁止静默降级）

| 失败 | 症状/历史证据 | 处理 |
| --- | --- | --- |
| anon 内容寻址名轮换 + 只看产物存在 | V077→V078：51 个新 bundle 未解码，整链沿用旧表（2026-10-09 实测）【文档 `excel-decode-cache.ts:1-16`】 | 跳过判据 = 产物存在 **且** 记录的源 bundle 标识一致（source sidecar） |
| 旧 schema 解新表（slot 漂移） | 2.7.71 `Torappu.ItemData` 新增字段 → 向量长度天文数字 → V8 `Invalid string length`/OOM【文档 `数据更新流程审查:222`】 | schema 与 `manifestVersion` 绑定；解码后 verifier + 记录数/边界检查；失败 fail-fast |
| 并发写 schema 期间解码 | 个别表 `Invalid string length`，更多是 NUL/键错乱的**静默错位**【文档 `data-workflow.md:28`】 | 构建工具单写者、schema 快照不可变 |
| `.dat` 非单条目/带 data descriptor/zip64 | 解析异常/尺寸不符 | 严格结构判定，不符合即报错，不猜 |
| TextAsset 缺失/多个/名后缀误判 | bundle 可能是皮肤/关卡容器；`<table><6hex>` 易误取 | 白名单表必须命中且唯一；去 6hex 后缀 + 白名单 + 唯一性，禁止 startswith 盲取；其余跳过并记 reason |
| FBO vs AES 误判 | AES 首 4 字节偶尔像合法 uoffset | ② 失败即报错，不回退；或用「FBO 解码后全字段可读」作为第二判据 |
| `manifestVersion`/schema 不匹配 | 数据批次漂移 | 版本三元组校验失败 → 拒绝出包 |
| BSON 表出现在白名单 | 当前不会（白名单不含） | 显式报 "BSON unsupported"，保留原始字节兜底需设计确认 |
| `.idx` 未重写就新增资产 | 客户端下载了但永不加载（P1）【文档 `hot_update_list-与官方差异审查:97-107`】 | 构建期只允许「同名替换 + 已引用名追加」；新增资产 = v2 |

---

## 五、资源服务结构

### 5.1 URL 与路径

- 形态与官方 CDN 同形：`GET /assetbundle/official/{platform}/assets/{resVersion}/{fileName}`，另加 `GET …/{resVersion}/hot_update_list.json`；`platform ∈ {Android, Windows}`。【读码 `app/ops/assets/asset.ts:81-99`；`research/04:84`】
- 路径参数先校验：`fileName` 不得含 NUL、`.`/`..` 段（Express 通配段会被 `%2f` 绕过，必须显式拒绝 + 落点 `isWithin` 双校验）；`resVersion` 只接受 `[0-9A-Fa-f-_]`。【读码 `asset.ts:49-99`；OBS-S `util/helper.py:232-237`】
- 文件名映射：清单 `name` → 下载名（`/→_`、`#→__`、→`.dat`）；服务端目录按 `resVersion` 分目录，**不要**让不同平台/版本共用缓存路径（历史 P4：跨平台互踩 + ETag 抖动【文档 `hot_update_list-与官方差异审查:125-128`】）。

### 5.2 响应语义（客户端实测行为驱动）

| 语义 | 要求 | 证据 |
| --- | --- | --- |
| `Range: bytes=` | 断点续传会频繁使用：`206 Partial Content` + `Content-Range: bytes a-b/total` + `Content-Length`；`Accept-Ranges: bytes` | 【文档】`research/04:86`；`asset.ts:120-131,187-199` |
| `HEAD` | 只回头，**不得读/转发响应体**（修复前 355 MB 大包 HEAD >30 s 超时） | 【文档】`research/04:87`；`asset.ts:157-162` |
| 中途 abort | 监听 `close` 立即释放上游/停止读；等回压时必须同时等 `drain` 与 `close`（只等 drain 会永久挂住） | 【读码】`asset.ts:175-205` |
| gzip | **禁止**对 `.dat`/资源包压缩：破坏 Range 与回压、变 chunked；`/assetbundle/` 整段排除压缩 | 【读码】`app/server.ts:229-244`；【文档】`research/04:73,151` |
| ETag/Last-Modified | 资源侧按 CDN 语义提供（ETag 可用内容 sha256 前 16B 或 `"<md5>"`；Last-Modified = 构建时间）；客户端是否发条件请求未取证 | 【方案+未验证】`research/04:75,155` |
| `totalSize` 自洽 | 下发字节数必须等于清单 `totalSize`；客户端「资源修复」会全量核对（一次 12,863 项） | 【文档】`research/04:91` |
| 首字节延迟 | 必须边收边发/零拷贝；整包缓冲会拖到「全部下完」才发首字节 → 客户端超时重试 | 【读码+文档】`asset.ts:164-167`；`research/04:175` |

### 5.3 存储布局【方案】

    res/
      blobs/<sha256>                        # 不可变 .dat 字节（内容寻址）
      versions/<resVersion>/hot_update_list.json(+.gz)
      versions/<resVersion>/assets.bin      # 预生成：fileName → {blob,totalSize,abSize,etag}
      overlay/<platform>/                    # mod 命中项（.dat zip，见 §6）；current/<platform> 原子切换

- 构建期预生成：清单可先压缩成 `.gz`（官方行为），`assets.bin` 是定长/偏移数组，运行时一次 mmap；请求 = 查索引 → `sendfile(blob)`。页缓存即缓存，不做应用层 LRU。【方案，design.md:437-445】
- 回源：默认 302 官方 CDN（零带宽）；需要本地化时 singleflight 下载 → `blobs/` 原子 rename；禁止「文件锁 + 10s 轮询」这类旧实现。【方案+读码 OBS-S `bp_assetbundle.py:149-150`】

### 5.4 监听/端口划分

| 端口/通道 | 用途 | 证据 |
| --- | --- | --- |
| 8443 HTTP | 游戏 API + （当前实现）资源同端口 `/assetbundle` | `data/config.json` PORT=8443；`server.ts:380` |
| 8543 TCP | `enemyDuel` 实时会话（长度前缀帧），HTTP 侧下发 `serverAddress=host:port` | 【读码】`server.ts:350-363` |
| 30000 WS | arkhub 网关（enterHall 的 `endpoint` 被改写指回本服；多实例自动避让 30001…） | 【读码】`server.ts:313-332,339-349` |
| 8544 | icebreaker 模式（OBS-S/C 客户端脚本的第三通道） | 【读码】OBS-S `conf/config.json`、OBS-C `main.py:111-120` |

- 新设计：资源面建议**独立监听**（同二进制、独立 listener/线程；或前置 Caddy），与 API 的 JSON/压缩路径彻底分开；API 端口保持 8443，资源可用同端口不同路径（兼容）或独立端口（推荐，便于限流/带宽/回源策略独立）。【方案】

---

## 六、mod 覆盖结构

### 6.1 `mod/*.dat` 布局

- 与官方 `.dat` 同构：**单条目 ZIP**，条目内容 = 目标 bundle 字节；条目名**约定**为目标 bundle 名（OBS-M 写 `ab_name`，官方实测也以 `anon/<md5>.bin` 为主），但读取端必须以「唯一首条目」为准（§3.1）。【读码 OBS-M `resource.py:299-324`；`helper.py:560-562`】
- 文件名 = 目标下载名（转义规则同上）；一个 mod 目录可含多个 `.dat`；平台目录：`mod/`（Android）/`mod_windows/`（Windows）。【读码 OBS-S `mod_loader.py:119`；design.md:445】

### 6.2 `AssetOverrideIndex` 字段【方案，对齐 OBS-S 实测】

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `asset_filename` | string | 清单推导出的下载名（`/`→`_`、`#`→`__`、→`.dat`）——请求匹配键 |
| `ab_name` | string | zip 内条目名（记录但不作为匹配键） |
| `zip_path` | path | mod `.dat` 绝对路径（直接 sendfile 下发） |
| `zip_size` | u64 | `totalSize` 口径（= 文件字节数） |
| `ab_size` | u64 | `abSize` 口径（= 解压后内层字节数） |
| `ab_md5` | [u8;16] | `md5` 口径（对**内层**字节计算） |
| `source_priority` | u8 | 多目录优先级（平台目录 > 共享根 > rebuilt；同名先到者胜，冲突记 WARN/拒绝） |

- 构建时机：启动扫描一次（只 stat + 解析 zip 中央目录；全量 md5 可懒算或构建期预算），之后**不可变**发布（`ArcSwap`），请求期零目录扫描；运行时变更通过文件指纹（path|mtime|size）触发整体重载。【读码 `asset.ts:421-499`】

### 6.3 清单合并与四元组

- 命中同名官方条目：保留官方身份字段 `name/hash/cid/cat/meta/pid/type`，只覆盖 `md5/totalSize/abSize`；anon 保持「短令牌同形」：`hash = md5 = <mod 内层 md5 前 4 位>`。【读码 `asset.ts:595-605`；文档 `hot_update_list-与官方差异审查:68,79-83`】
- 无同名官方条目的 mod：追加 `{name,hash:md5,md5,totalSize,abSize,cid:max(abInfos∪packInfos)+1,…}`；仅 `anon/` 前缀补 `cat:1,meta:1`（否则客户端不认领）。**注意：追加项不被 `.idx` 引用 ⇒ 永不加载**（只对 Lua/替换类有效）。【读码 `asset.ts:758-783`；文档 同上:44-50,84-90】
- `cid`：官方 = `abInfos` 1..N + `packInfos` N+1..N+M（当前 N=15,623、M=80、cidMax=15,703）；mod 追加必须 `> max`，设计取 `max(1_000_000, max+1)` 并按 asset 名排序稳定分配（避免与未来官方/ pack 撞号）。【统计+方案；历史撞号事故见 `asset.ts:528-538`】
- `versionId`：客户端靠它判断「清单是否变化」。做法：`suffix = md5(MOD_INJECT_FORMAT | sorted(name|entry_md5))` 取 6 hex，**替换**官方 `resVersion` 的末段哈希（保持 24/26 字符形态与分隔符）；mod 集合或内容变化 ⇒ 后缀变化 ⇒ 客户端重拉清单。【读码 `asset.ts:607-635`】

### 6.4 fail-closed 校验规则

| 规则 | 说明 |
| --- | --- |
| 路径 | 拒绝 `..`、绝对路径、NUL、反斜杠段；落点必须在 mod/资源根内（双校验） |
| ZIP | 必须单条目、非 zip64/无 data descriptor（或走完整解析）、压缩/解压尺寸上限（如内层 ≤ 2 GB）、CRC 校验、解压总量上限 |
| 名称/内容 | `asset_filename` 白名单字符、`ab_name` 可被清单解释、同名冲突按优先级；内层须为合法 UnityFS（`UnityFS\0`）或允许类型，长度 == `abSize`，md5 重算 |
| 清单 | 命中条目必须存在于官方清单（否则只允许 `anon/` 追加并显著 WARN）；`cid` 唯一；不得改 `manifestName/manifestVersion/packInfos` |
| 服务 | mod 声明的资源缺失时 **404 而不是回落官方 CDN**（回落会让客户端把资源标脏/拉黑）。【读码 `asset.ts:255-263`】 |

### 6.5 边界（必须写进文档，避免重复踩）

- **不能新增资产**：`.idx` 是唯一寻址源，新增资产需要重写 `resource_manifest`（可照 OBS-M `ManifestMerger`：追加 bundle/依赖/sccIndex/assetToBundleList，并处理签名）——v2 再做。【文档 `hot_update_list-与官方差异审查:145-147`；`research/08 §2.2`】
- **不能覆盖 `lpack_*` 包内条目**：门控在 `packInfos` 与 `.idx`，改 `abInfos` 对已由大包分发的条目「可能无感」（P3 未决）。【文档 同上:118-123】
- 不能改 `manifestName/manifestVersion/packInfos`（会破坏寻址）。【同上:91】

---

## 七、版本与发布

### 7.1 四层版本

| 概念 | 载体 | 当前值 | 绑定关系 |
| --- | --- | --- | --- |
| 客户端版本 `clientVersion`/`majorVersion` | `/config/prod/official/{platform}/version` 响应、`data/config.json` | 2.7.91 | 契约 crate 版本 |
| 数据版本 `manifestVersion` | 热更清单 | V079 | ↔ `gamedata_const.DataVersion="79.0.0"` ↔ `data_version.txt` `VersionControl:79.0.0`（`Stream://torappu-data/v079/rel79.0`） |
| 资源版本 `resVersion` | 清单 `versionId`、文件名、路径 | Windows `26-10-29-15-35-15-96278206`；Android `26-10-29-15-36-11-33649006` | 平台各自独立；mod 签名版替换末段哈希 |
| 内容包 `content_hash` | `pkg/<hash>/` | 构建生成 | 一个数据包 = 一组 (clientVersion, dataVersion, resVersion, schema 集) |

- 版本端点只返回 `{clientVersion, resVersion}`（无平台子对象）；服务端必须按平台返回各自 resVersion，并把 mod 签名拼回同形态。【读码 `app/core/config/prod.ts:14-84`】
- 运行时校验：启动时比对 `manifest.json` 的 clientVersion/majorVersion/dataVersion 与契约 crate/配置；不匹配拒绝启动（或显式进入只读兼容模式）。进行中的长流程（战斗/肉鸽）记录入局时 content_hash，恢复时包缺失则**显式拒绝续局**。【方案，design.md:312-317】

### 7.2 `content_hash` 定义【方案】

    content_hash = "blake3:" + hex(blake3("DNPKG1\n" + format_version + "\n" + data_version + "\n" +
        sort(tables).map(t => t.name+":"+t.decode+":"+t.fbo_sha256+":"+t.index.sha256+"\n").join("")))

- 每表 `fbo_sha256`/`index.sha256` 也在 manifest 中单独保存，供加载时逐文件校验（发现损坏即失败，不静默）。
- `content_hash` 只覆盖「载荷 + 解码方式」，不覆盖构建时间/机器：同输入应得同 hash（可复算）。
- 发布：新包落盘并自检 → 原子切换 `current` → 旧包保留 N 天；回滚 = 切回旧 hash。资源侧同理用 `resVersion` 目录 + 内容寻址 blob。

### 7.3 与客户端热更的对齐

- 客户端只认清单：`versionId` 变 → 重新拉清单 → 按 `cid` 重建下载任务；任一条目 `totalSize/abSize/md5` 与本地不符 → 重下/修复。⇒ 服务端更换资源包**必须**同步清单（含 mod 注入后的字段）并保证字节自洽。【读码+文档 `research/04:91`】
- 表数据与资源是两条链：本数据包只影响服务端规则，不会自动让客户端加载新表；客户端表来自它自己的热更（`.idx` + anon）。**服务端数据包版本必须与客户端实际热更版本一致**，否则「服务端按 V079 算、客户端按 V078 显示」。【方案+推断】

---

## 八、未验证 / 风险

1. **签名写回未验证**：128 B 头是 RSA-1024/MD5 签名；OBS-M 重写表时填零是否被官方客户端接受未复现。新设计只读提取不受影响；若将来要服务端改表/新增 mod 表，需决策「换公钥 / 免验签 / 不写回」。【未验证；文档 `ace-kill-criterion:249-268`、`apk-standalone.md:38`】
2. **`roguelike_topic_table` 解码分支矛盾**：DoctorateTs 注释称其为「AES-CBC 加密 JSON（非 FBS）」（`excel-server-adapt.ts:95-99`），但 schema 集合里存在同名 `.fbs`（不在 6 张缺 schema 之列）。→ 不要硬编码表→分支映射，用 §4.5 的探测 + verifier 判据，并记录每表实测结果。【未决】
3. **BSON 未支持**：`battle_misc_table`/`buff_template_data` 不在 63 白名单，服务端当前不消费；若将来需要，必须另做解码器 + 原始字节兜底。【未验证】
4. **大包内层格式未验证**：`lpack_*.dat` 只确认是「单文件下载、Range 正常、totalSize 与包体一致」（355 MB 级）；其内部如何组织 bundle（多条目 ZIP？）未解析，故 mod 不能覆盖包内条目。【未验证】
5. **两个 mod 未决项**：① 改 `pid` 条目是否触发客户端重下/加载（历史注释冲突，需设备实验，`hot_update_list-与官方差异审查:118-123`）；② 26 字符时代 24 字符 mod 版本串是否仍被接受（同上:262）。
6. **ETag 与跨平台一致性**：ETag 是否被客户端用于条件请求未取证（按 CDN 语义给即可，不要指望 304 省流量）；Android/Windows anon 表数量一致（历史 149=149）是推断，表内容按平台无关设计但未逐字节对比。【未验证/推断】
7. **密钥/签名材料**：AES mask、公钥/私钥属游戏常量与敏感材料；只允许留在构建工具/构建机，不得进运行期二进制、产物、日志或仓库文档。发布 Rust 二进制时应剔除构建期工具链与其常量。【方案+安全】
8. **量测口径**：本文数字来自 7 个 Windows 快照与 `downloads/` 352 个 `.dat`（`reference/hotupdate`，2026-11-01 快照）；`android/CN` 的 354 个历史清单未逐一统计，仅引用既有归档结论。跨服（TC/EN/KR）清单形态可能缺 `packInfos`，解析必须可缺省。【统计+文档】
