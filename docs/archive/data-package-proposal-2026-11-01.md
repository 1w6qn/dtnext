# 内容包构建与索引草案（2026-11-01 调研快照）

本页保留基于 DoctorateTs 的原始格式提案。当时的输入与实测范围见[资源与热更调研](../data/04-assets.md)，DoctorateNext 现行文件格式见[官方数据表与内容包](../data/01-tables.md)。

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

- 运行时校验：启动时比对 `manifest.json` 的 clientVersion/majorVersion/dataVersion 与契约 crate/配置；不匹配拒绝启动（或显式进入只读兼容模式）。进行中的长流程（战斗/肉鸽）记录入局时 content_hash，恢复时包缺失则**显式拒绝续局**。【方案，design.md:312-317】

### 7.2 `content_hash` 定义【方案】

    content_hash = "blake3:" + hex(blake3("DNPKG1\n" + format_version + "\n" + data_version + "\n" +
        sort(tables).map(t => t.name+":"+t.decode+":"+t.fbo_sha256+":"+t.index.sha256+"\n").join("")))

- 每表 `fbo_sha256`/`index.sha256` 也在 manifest 中单独保存，供加载时逐文件校验（发现损坏即失败，不静默）。
- `content_hash` 只覆盖「载荷 + 解码方式」，不覆盖构建时间/机器：同输入应得同 hash（可复算）。
- 发布：新包落盘并自检 → 原子切换 `current` → 旧包保留 N 天；回滚 = 切回旧 hash。资源侧同理用 `resVersion` 目录 + 内容寻址 blob。
