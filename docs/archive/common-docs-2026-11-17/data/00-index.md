> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../../data/00-index.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# 数据与结构清单 · 索引

> 目的：在开始实现（M0）之前，把服务端需要的**全部数据与结构**清点清楚：来源、格式、字段、主键/索引、版本、内存预算、以及"谁生成、谁手写"。
> 本目录是"从零设计"（docs/design.md）的实施前清单，不是调研报告；每条结论都指向可复核的来源。

## 1. 数据全景

| # | 数据/结构 | 文档 | 权威来源 | 规模（当前快照） | 更新频率 | 归属 |
| --- | --- | --- | --- | --- | --- | --- |
| 01 | 官方游戏表 | [01-tables.md](../../../data/01-tables.md) | data/excel（63 JSON：57 FBO + 6 AES-CBC）+ OpenArknightsFBS（61 FBS = 57 表 + 4 非表资产） | 98.6MB / 57 表 schema | 随客户端/活动 | 构建期 data-package |
| 02 | 玩家状态树 | [02-player-state.md](../../../data/02-player-state.md) | 真实存档 1.json + types-playerdata.ts（客户端 2.7.91） | 52 分区 / 1.32MB；类型化后约 573KiB | 每请求变更 | 运行期分片独占 |
| 02b | 真实存档形状快照 | [02b-save-shape.md](../../../data/02b-save-shape.md) | 1.json 自动分析 | 52 分区 / 1,319,181B | 快照 | 自动生成附录 |
| 03 | 协议与端点 | [03-protocol.md](../../../data/03-protocol.md) | 客户端反编译 + ServiceCode + 抓包 + docs/api.md | 348 service code（347 唯一）/ 763 请求类 / 702 响应类 / 791 游戏路由（含 219 活动） | 随客户端版本 | 生成 contract crate |
| 04 | 资源/热更/数据包 | [04-assets.md](../../../data/04-assets.md) | hot_update_list（versionId/abInfos/manifestName/manifestVersion/packInfos）+ .dat/AB/TextAsset + resource_manifest.fbs | 清单 3.3MB（15,623 abInfos / 80 packInfos；totalSize 合计 ≈25.4GB） | 每次热更 | 构建期 + 资源面 |
| 05 | 服务端运行时结构 | [05-runtime-structures.md](../../../data/05-runtime-structures.md) | 本设计 | 见文档 | 代码演进 | 手写（少量生成） |

### 1.1 规模快照（2026-11-03 于本机只读统计）

| 项 | 数量 | 复算方式 |
| --- | --- | --- |
| 官方表 JSON | 63 张 / 98.6MiB（103.4M 字节） | data/excel 非 .meta.json 文件数与字节和 |
| FBS schema | 61 个 | reference/OpenArknightsFBS-main/FBS |
| ServiceCode 常量 | 348 个（文件内字符串字面量 702 个） | ServiceCode.cs 正则计数 |
| 静态路由 | 982 条（对象数组） | tmp/_ts_routes.json |
| 玩家存档顶部分区 | 52 个（真实存档 1.32MB） | data/user/databases/1.json |
| 玩家数据类型导出 | 956 个（type/interface/class） | types-playerdata.ts |
| 热更清单 | abInfos 15,623 条 / packInfos 80 条 / 3.30MB | hot_update_list_26-10-29（旧快照 26-10-22：15,424/73） |
| 热更清单元信息 | versionId / manifestName / manifestVersion | 同上 |

> 口径说明：以上是**当前快照**，会随客户端版本与数据更新变化；文档中的字段/结构以来源文件为准，数量只作规模参考。

### 1.2 口径修正与文档冲突（以数据文档为准）

| # | 口径 | 说明 |
| ---: | --- | --- |
| 1 | 表数量/体积 | 63 张 = 管线白名单；98.6MB（约 103.4M 字节）。57 张 FBO + 6 张 AES-CBC JSON；0 张 BSON。 |
| 2 | 表 schema | 61 FBS 中只有 57 张对应 excel 表；另有 bake_muzzle_data / buff_table / prts___levels / resource_manifest 四个非表资产。 |
| 3 | 端点数量 | 982 条是静态路由记录数；唯一路径 941 条；游戏面 791 条（as 66 + gs 725，其中活动 219）。客户端 ServiceCode 只有 348 个常量（347 唯一），**不含活动族动态码**。 |
| 4 | serviceCode 前导斜杠 | 实测 348 条中 139 条无前导 /（另有 1 条尾随空格）。既有某文档写"6 条"是错的；生成器必须归一化。 |
| 5 | login 响应族 | ServiceCode 注释称返回 PlayerDeltaResponse；实际 LoginResponse 是平铺 5 字段。以反编译类为准。 |
| 6 | 存档分区 | 真实存档 52 个顶层键；客户端模型 64-65 个（含 11 个可缺席分区 + 1 个旧名），生成器必须支持"可缺席"。 |
| 7 | 玩家内存 | 类型化 + 整型 ID 化后约 587,115B（573KiB，乐观估算）；派生视图（dexNav/storyreview/medal.val/全零关卡）可再省 ~113KB。 |
| 8 | 测试套件定位 | tests/http 只能作**响应行为** oracle；它不发 seqnum/uid/deviceId/platform/multipart，不能当客户端请求契约。 |
| 9 | 热更清单字段 | 15,623 条 abInfos：name/hash/md5/totalSize/abSize/cid（可选 pid/cat/meta/type）。totalSize = 可下载 .dat zip 字节数；abSize = 解压后 bundle 字节数；md5 = 内层内容校验（anon 为 4 字符短令牌）。 |
| 10 | .dat 容器 | 单条目 ZIP；文件名 = 清单 name 转义（/→_、#→__、扩展名→.dat）；读取方取唯一首条目，不依赖条目名。 |
| 11 | 表载荷 | TextAsset m_Script = [128B 签名头] + FBO（57 张）/ AES-CBC JSON（6 张）；无 BSON 在 63 表内。表名需去 6 位 hex 后缀 + 白名单 + 唯一性校验。 |
| 12 | .idx 主清单 | resource_manifest FlatBuffer：BundleMeta{name,props,sccIndex,allDependencies} + AssetToBundleMeta{assetName,bundleIndex,name,path}；资产寻址 = assetName→bundleIndex→bundleName。 |
| 13 | mod 边界 | 只能同名替换（保留官方 name/hash/cid 等身份字段，覆盖 md5/totalSize/abSize）；未在 .idx 引用的新增条目不会被客户端加载；不能覆盖 lpack 包内条目；cid 从 max(1,000,000, 官方 max+1) 起。 |
| 14 | 版本绑定 | clientVersion(2.7.91) / manifestVersion(V079 ↔ gamedata_const.DataVersion 79.0.0) / resVersion(26-10-29-…，24/26 字符两代) / content_hash(blake3)。四者必须一致，否则拒绝启动/续局。 |


## 2. 数据流

    官方 bundle(.dat/AB/TextAsset/FBO)
        │ 构建期 data-package
        ▼
    内容包 pkg/<hash>/ (FBO + index + manifest)
        │ mmap（进程内单份，只读）
        ▼
    规则 handler ──读── 数据包视图
        │ 写
        ▼
    玩家状态（分片独占）──► dirty 位 ──► JSON 片段缓存 ──► 响应字节
        │
        └──► 命令日志（追加 + group commit）──► 快照 ──► 重放验证

    客户端请求 ──► reactor（HTTP/鉴权/路由）──► 分片（解码/规则/编码）──► reactor 写 socket

## 3. 结构设计原则（从设计推导，约束 01-05 的写法）

1. **类型化**：所有运行期数据都有确定的 Rust 类型；JSON 只是投影。
2. **ID 化**：字符串实体 ID（角色/关卡/物品/技能）在边界转换为 u32，内部只用整型。
3. **分区化**：玩家状态按客户端 user 顶层键分区；分区是缓存与 dirty 的粒度。
4. **字节化**：响应、片段、日志载荷都是字节；对象只在规则执行期短暂存在。
5. **日志化**：可变状态的每次变更必须有可重放命令；结构里记录"哪些字段由命令写"。
6. **版本化**：数据包、契约、玩家存档各有版本；三者绑定，不混用。

## 4. 命名与版本口径

| 概念 | 定义 | 版本载体 |
| --- | --- | --- |
| 契约版本 | 端点/字段/枚举的集合，来自一个客户端版本 | contract crate 的 const VERSION |
| 内容包 | 官方表数据的不可变编译产物 | pkg/<content_hash>/manifest.json |
| 数据版本 | 客户端看到的 excel/资源版本（与热更清单一致） | manifest.clientVersion / dataVersion |
| 存档版本 | 玩家状态序列化格式版本 | snapshot header.schema_version |
| 日志序号 | 每分片单调递增的命令序号 | log record.seq |

## 5. 生成 vs 手写

| 产物 | 来源 | 生成器 | 手写 |
| --- | --- | --- | --- |
| 协议结构体/校验/编码器 | 客户端 C# 类 | tools/contract-gen | 否 |
| 端点注册表 | ServiceCode + 客户端 handler 映射 | tools/contract-gen | 否 |
| 表访问器 | FBS schema | tools/tblc（flatbuffers 生成 + 包装） | 否 |
| 表索引 sidecar | 表主键 | tools/data-package | 否 |
| 玩家状态结构 | 客户端玩家数据类 | tools/contract-gen（state 模式） | 热分区局部手写 |
| 状态 JSON 编码器 | 状态结构 + 契约 | tools/contract-gen | 否 |
| 分片运行时/日志/快照 | 本设计 | 否 | 是 |
| 规则 handler | 玩法语义 | 否 | 是 |

## 6. 每份文档的验收清单

一份数据/结构文档合格的标准：

- [ ] 清单完整（数量与来源一致，能复算）；
- [ ] 每个结构有字段名、类型、可空、语义；
- [ ] 主键/索引/引用关系明确；
- [ ] 版本与更新方式明确；
- [ ] 内存/字节预算有估算；
- [ ] 标注"生成 or 手写"与生成器输入；
- [ ] 未验证项单列，不混进结论。

## 7. 已知风险（跨文档）

| 风险 | 影响 | 处理 |
| --- | --- | --- |
| 客户端版本漂移（2.7.71/2.7.81/2.7.91 混用） | 契约/数据/状态三处不一致 | 每个内容包与契约绑定单一客户端版本；启动校验 |
| 官方表有非 FBO 例外（AES/BSON） | 数据包提取失败 | 按表类型分派 + fail-fast；保留原始字节兜底 |
| 玩家存档含未知字段/版本差异 | 读档丢字段 | extra 透传 + 导入工具校验 |
| serviceCode 前导斜杠不统一 | 路由 404 | 归一化 + 生成期校验 |
| deleted 语义多口径 | 客户端删除不生效 | 抓包定论前按"键树+null 叶子"实现并锁测试 |
| 资源清单四元组口径抄错 | 客户端校验/进度异常 | 单测锁定 + 与官方清单逐字节对比 |

## 8. 下游用途

- M0：contract-gen 与 data-package 的输入规格（01/03/04）；
- M1：状态结构、日志/快照结构（02/05）；
- M2+：规则 handler 的数据依赖（01/02/03）；
- 验收：契约回放（03）、数据包校验（01/04）、状态 hash（02/05）。