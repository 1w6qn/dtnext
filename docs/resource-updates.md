# 资源自动更新

若需要按 Git 提交查找旧关卡、旧表或已删除路径，见[国服资源历史索引](../tools/data-package/history/README.md)。该索引仅供追溯，不参与运行时发布。

`data-package update` 将官方 Excel 与辅助 JSON 构建成不可变资源发布，验签并核对所有引用后原子切换 `current.json`。服务端默认使用模板中指定的本机资源库，启动时校验已有发布，再把商店、卡池等资源以一笔事务导入配置库。运行中的服务继续使用启动时的数据，重启后应用新发布。

## 发布发现与内容包读取

资源库根目录含 `current.json` 和 `releases/`；一份发布由 `releases/<发布ID>/release.json` 标识。给只读表工具的 `--package` 是实际内容包目录 `pkg/<content_hash>`，不是资源库、发布目录或游戏安装目录。相同内容包可被不同发布引用；不能只用 `content_hash` 判定商店、卡池等辅助数据也相同。

- **列版本**时，桌面端核对发布 ID、热更版本、内容包清单与表摘要的对应关系，并检查文件是否齐全。列表不重算载荷摘要。
- **导入或更新**时，逐文件核对最终发布的 SHA-256。相同发布 ID 已在本机时，直接校验并复用本机副本。
- **启动服务**时，核对 `release.json` 的 SHA-256、文件是否齐全和包内引用，加载索引、schema 和配置。普通启动与固定发布都信任已安装的不可变文件，不逐文件重算摘要。更新器返回相同发布 ID 时复用已打开的内容包。若怀疑文件被原地改写，使用下方的 `inspect-release` 完整校验。固定发布不会切换 `current.json`，独立内容包也不能覆盖带包发布而继续使用另一发布的辅助数据。
- **读表**：选定包后，服务端及离线工具使用同一内容包读表器；部分工具只加载自己的业务表。玩家存档不在内容包中，普通档不会因换资源而自动切换。

本地检查用新版 `data-package`。两条命令只读，不启动服务或更新资源；输出为 JSON。

```sh
data-package inspect-release --root data/resources
data-package inspect-installed --game-dir "<Windows 游戏目录>"
```

`inspect-release` 默认选 `current.json`，也可用 `--release <发布ID>` 检查明确的发布。指针不存在时返回 `null`，指针或载荷损坏则报错，不把损坏当作没有安装。适用于脚本检查；桌面列表不会对每份候选都做完整载荷校验。

## 版本变化时的服务端行为

先区分三条独立的版本线：

| 版本 | 代表什么 | 谁负责切换 |
| --- | --- | --- |
| `clientVersion` | 特定平台的客户端程序版本；热更不能替换或降级可执行文件 | 客户端更新渠道；服务端先验证协议、schema 和 PC 桥兼容性 |
| `resVersion` | 特定平台和地区的客户端资源清单及可下载对象 | 官方资源通道，或私服显式启用的 `asset_distribution` |
| 发布 ID / `content_hash` | 服务端实际使用的内容。发布 ID 还覆盖辅助 JSON，`content_hash` 标识 Excel 内容包 | 更新器生成发布，服务端在启动时选用并加载 |

登录响应里的配置项 `major_version` 只是业务字段 `majorVersion`，不是上述三者，也不是客户端兼容性校验。不要只改它来处理客户端换版。

### 已实现

- **仅资源版本变化**：在启用资源更新时，更新器按平台读取版本和对应清单，下载、校验并生成新的不可变发布；直到全部通过才替换 `current.json`。旧定时更新会更新磁盘指针，运行中的分片和分发器不会读盘切换。若发布仅变更辅助 JSON，发布 ID 可以变化而 Excel 内容包 hash 不变。
- **客户端程序版本变化**：更新器配置固定了 `client_version` 时，上游版本不同就拒绝生成新发布，先核对 schema、协议契约和本地桥接，再显式调整固定值。游戏 API 本身没有按来访客户端的 `clientVersion`／`resVersion` 执行全局版本门禁；旧版或新版能登录并不能证明可用。已存在但校验失败的发布会阻止启动，更新器失败且 `required = false` 时只回退到更新前已校验发布；没有发布时使用原配置。显式 `--package` 与发布包冲突时启动拒绝混用。
- **私服与官服资源路由**：PC 私服接入默认只改游戏业务地址，版本查询和资源下载仍走原通道；须显式开启历史资源路由且服务端存在有效分发配置，客户端才读私服版本接口。启用分发时，版本接口返回选定的一对 `clientVersion`／`resVersion`；已登记的旧版本可按旧 URL 获取。未登记版本或文件不从其它版本找同名对象。历史／补丁分发独立于业务内容包，选了旧清单不会自动加载旧规则或打开旧活动。
- **玩家状态**：更新器不会改玩家存档、发奖或扣资源。新进程仍从原存档和恢复日志恢复；其中的活动会话、关卡进度和旧配置可能依赖原内容，不能把「旧存档还能打开」视为完整回归。

### 候选与信任边界

普通桌面用户从「本机资源 → 从游戏读取」准备，不需要发布密钥。非默认资源库先点「扫描并保存」，缓存跟随所选目录；CLI 等价入口是 `data-package prepare --game-dir <安装目录> --installed-client-version <PC版本> --library-root <已存在的目录>`。本机索引按文件标识、变更时间、写入时间及长度复用 SHA-256，缺少可靠文件标识则重新读取。选中来源、清单和包身份在提交前复核。即使后续缺少表结构，已完成的扫描也会保留。来源不全时按错误列出的 PC 版本、资源版本和文件补齐，或者从同一页面导入匹配的完整发布。

发布者使用 `update` 或定时更新前须在[更新配置](../config/resources.toml)中预置信任的 Ed25519 公钥与签名来源。签名覆盖候选 `release.json` 的**原始字节**，不能重排键、改换行或只签摘要。签名文件是 128 位十六进制文本；路径可用 `{release}` 代入清单 SHA-256。签名可来自本地文件或 HTTPS；从安装目录准备时只接受本地文件。未配置时，`prepare` 可生成供核对的候选，`update` 拒绝自动发布。信任公钥不能从候选下载或由客户端自行生成。上游没有提供该项目的独立签名时，需要维护者先核验并签发候选。

包下载按清单条目复用已验证的本地结果。中断时保留断点；服务器提供强 ETag 或条目有完整摘要时才请求剩余字节，拒绝错误范围。服务器忽略断点则从头写新文件，不在旧片段后拼接。传输、展开、签名、依赖和内容校验都通过后才切换指针。相同内容在支持硬链接的资源库共享实际存储；不同发布各保留自己的指纹和路径。不支持硬链接时保留独立副本。不要手工编辑不可变发布中的文件。

从「本机资源」可按旧指纹查找已折叠项。移除前会核对本机存档的已知使用记录、活动槽和录像原始发布；未记录的来源显示未知，不能据此认定可删除。回收仅隐藏，不擦除资源。录像与活动引用会阻止误移除。

### 建议的切换顺序

1. **准备**：统一运行 `dtnext --config <配置> --prepare-resources`（见下）。仅变更资源时，直接生成和检查候选。发现 `clientVersion` 变化则按旧 pin 拒绝；先核对新客户端的协议字段、FlatBuffers schema 和 PC 桥，再更新准备配置里的版本 pin 和 schema 后重跑。不要用改登录的 `majorVersion` 或伪报客户端版本代替兼容验证。
2. **验收**：用候选 ID 和同一分发 profile 启动隔离实例（独立端口、配置库和存档目录）。核对版本接口、清单和实际 bundle，用匹配客户端走登录、`syncData` 和受影响玩法；客户端二进制变化后要再确认所用代理和 DLL。准备命令不会取消真实客户端验收，也不会为会话启用版本门禁。
3. **上线与回退**：备份生产状态、排空进行中的会话，再用验收过的 ID 和分发 profile 重启。确认服务实际提供的版本，让客户端重新走版本检查和登录。需要回退时，用旧发布 ID 和原分发 profile 重启；应确认准备报告的旧 ID 是实际线上基线，不是此前更新器留在磁盘上的另一个版本。旧版本重放新存档／WAL 要另行验证，资源回退不能代替业务状态回退。

## 准备与启动

先创建 `run/` 和 `data/schemas/`，将与客户端版本匹配的 schema JSON 放入后者。若已有 DoctorateTs，可从 `../DoctorateTs/scripts/vendor/fbs-schemas/` 复制。工具不会自动下载这些文件。

在仓库根目录准备候选并将报告保存为 JSON。

```sh
cargo xtask build data-package server
cargo xtask run server --config config/dtnext.toml --prepare-resources > run/resource-plan.json
```

仅在命令成功且候选通过隔离验收后，将下方占位符替换为报告中的 `candidate.release`。两份配置的 `resource_update.root` 应指向同一资源库。明确选版不会改动全局 `current.json`。

```sh
cargo xtask run server --config config/dtnext.toml --resource-release "<候选发布 ID>"
```

准备命令从 `[resource_update].config` 一次获取目标版本、构建并完整校验 Excel/辅助 JSON，写入 `releases/<id>`，但**不会写 `current.json`、开监听、访问玩家存档或配置库**。已经知道目标时可加 `--expect-res-version <版本>`，避免准备过程中上游切版；没有此参数时以本次读到的版本对为准。缺少固定的 `client_version`、版本不匹配、资源校验失败、根目录不一致或分发配置不可加载时返回非零。准备不消费带序号的官服会话；有这类配置时，另用可信 JSON 快照的准备配置；若还要继承已发布卡池详情，在准备配置显式设置 `preserve_gacha_history = true`。

报告有磁盘基线与候选 ID、客户端版本、资源版本、内容 hash、辅助配置键数量和变化标志；还会用**启动时的同一加载器**校验可选 `--asset-profile` 或内嵌分发配置。Windows/国服当前模式必须与候选的两个版本及清单摘要一致；历史、补丁模式可有意不同，其实际版本、摘要和冲突报告单列；其它平台的版本不与 Windows 内容发布直接比较。此步骤不下载分发器的全部游戏资源、不验证 profile 在准备后未被修改，也不代表实际客户端已验收。没有分发配置时，报告该项为 `null`。

`--resource-release <ID>` 从同一资源库直接读取并完整验证候选或旧发布，不读取或替换 `current.json`，也不运行启动更新器。沿用该参数运行 `--check-asset-distribution` 可以对固定发布再次做离线验证。只需生成候选、无需按服务配置检查分发时，可直接调用 `data-package prepare --config ...`。原 `data-package update` 仍会更新磁盘指针，只在确实要走指针式发布时使用。

模板显式关闭启动更新（`on_start = false`）。没有可信签名源时，用以上准备命令和 `--resource-release` 选择已核验的版本。需要在服务启动时自动更新的维护者，先按[信任配置](#候选与信任边界)填好发布者公钥和签名来源，再在自己的 `[resource_update]` 中设 `on_start = true`。升级不会覆盖已有配置。

运行配置中的 `[resource_update]`（下表为字段省略时的默认值）：

| 字段 | 默认值 | 含义 |
| --- | --- | --- |
| `config` | `config/resources.toml` | 传给更新器的配置路径 |
| `root` | `data/resources` | 服务端读取发布的位置，须与更新器输出一致 |
| `on_start` | `true` | 启动时执行更新器；当前模板显式为 `false`，仅加载已有发布 |
| `required` | `false` | true 时更新失败或没有发布则拒绝启动 |
| `updater` | 服务端同目录 `data-package(.exe)` | 可显式指定更新器路径 |

删除 `[resource_update]` 则保持原有加载行为。配置中的路径按服务端工作目录解析；更新器 TOML 内的路径按该 TOML 所在目录解析。

开启启动更新但没有设为必需时，更新失败会继续使用调用更新器前已校验的发布；首次无发布则使用原 `package` 和迁移源。已经存在但损坏的发布会明确阻止启动。显式 `--package` 必须与发布包指向同一目录，避免把新商店／卡池配置搭配旧表；要固定旧包可禁用整个资源发布接线。

## Excel 来源与校验

默认链路：官方 Windows `version` → 相同 `resVersion` 下的 `hot_update_list.json` → 全部 `anon/*.bin` 对应 `.dat`。表名藏在 bundle 内，不能仅下载上一版本识别到的表，否则会漏掉新增或换名的表。

- `version_url` 和含 `{resVersion}` 的 `assets_url` 可配置，便于使用受信任镜像。
- `client_version` 可固定兼容版本；样例固定国服 Windows `2.8.01`。官方客户端版本变化时先核对 schema，再调整配置。
- 清单 `totalSize` 是 ZIP 长度，`abSize` 是解压后的 bundle 长度。完整 MD5 存在且 `meta&1 == 0` 时校验 MD5；anon 的四位短令牌不是完整 MD5。文件名中的 32hex 也不是下载内容 MD5。
- 下载时校验 ZIP 单条目、大小及 CRC。缓存记录绑定清单条目、文件标识、变更时间、写入时间、长度和 SHA-256。文件身份与时间均未变时跳过整包读取，无法确认时复算摘要，内容不符则重新下载。
- 必须包含工具白名单全部 63 张表，FBO 表必须有匹配 schema 并成功生成容器索引，之后执行 `verify` 和实际 `Package::open`。缺表／缺 schema 不发布半个包。
- 下载模式在清单和 schema 摘要都未变化时复用已校验的 Excel 内容包。从 PC 安装目录准备还要匹配客户端版本、清单来源（出厂或热更）和实际选中表包的 SHA-256；旧缓存首次会重建。准备结束前再次核对来源，缺包、解析失败或读取期间换包均不发布。准备候选时仍会读取并校验本次的辅助 JSON。资源发布 ID 由完整 manifest 的 SHA-256 决定，相同输入得到相同发布。

Windows 2.8.01 / V080 已对资源版本 `26-11-27-15-08-30-14016618` 验证：63 张表、257 个索引通过校验；隔离服用明确的候选发布 ID 验证了 Windows 版本接口、清单摘要、测试账号登录和 `syncData`。这不代表已在真实客户端验证新 UI、桥接或所有协议。

同机 PC 元数据的 `ServiceCode` 对照显示，2.8.01 新增 `/charRotation/setPresetRandom`、`/pay/createOrderV2` 和 `/pay/pollUnconfirmedOrders`，且不再声明 `/pay/getUnconfirmedOrderIdList`。新版支付接口已接入，旧版查询入口仍保留，详见[游戏支付与商店接口](operations/external-pay.md#游戏支付与商店接口)。

schema 漂移的自动校验只能发现缺失和解析错误，不能证明所有字段语义仍兼容。schema 应通过客户端契约或内容包核验后更新，不自动猜测新字段布局。

已验证的 `gamedata_const` 布局：国服 2.7.91（2026-11-13）使用旧槽，2.8.01（2026-11-27、12-04）在抽卡日志通道与连战参数之间插入一个字段。旧 schema 声明与已核对的 FBO 特征同时匹配时，读取和索引生成会共用同一兼容逻辑，只移动源码列明的 17 个字段。正式资源包不会被原地改写；更新器下次准备候选时重新校验该 schema，不复用本修复前的索引。另有一个独立兼容点：子职业伤害类型字典的值是内联枚举，不能作为列记录偏移；生成器不再给这个字典写记录索引，读取器忽略旧的错误索引，仍能按原表向量访问。

## 商店、卡池及其他 JSON

这些资源并不全在 Excel 内。默认 `[[directory]]` 跟踪仓库 `data/shop`、`data/gacha`、`data/depot`、`data/crisis`、`data/crisisV2` 下的 JSON，文件变化会在下一次成功发布／启动后覆盖已有配置库对应行。它们仍是原有迁移或抓包来源，不能因为自动导入就视为最新官方全量数据。

服务端加载内容包时自动补齐缺失的寻访详情，详情页和单抽、十连共用生成结果。已有本池快照优先。普通池沿用私服全角色兜底，中坚、活动与新人等池按内容包补齐已知候选、UP 和自选名单。其余候选按包内获取方式和中坚信物字段推导，基础概率采用 6★ 至 3★ 的 2%、8%、50%、40%。详情页会标明私服生成来源。定向选调缺少可确认的 UP 目标时，仍可按页面概率抽取，定向保障暂停。开放时间及可用券仍由原池配置校验。默认资源配置允许 `data/gacha` 缺失或为空。[PRTS 寻访规则 r430685](https://prts.wiki/w/寻访规则?oldid=430685)

可将目录替换为自己的可信快照目录，或按文件指定 HTTP(S) 地址：

```toml
[[json]]
key = "shop/HighGoodList.json"
source = "https://your-resource-host/HighGoodList.json"
# 可选：固定快照的 SHA-256；地址是滚动更新时不要固定旧摘要。
# sha256 = "..."

[[json]]
key = "gacha/gacha_detail_table.json"
source = "../run/resource-snapshots/gacha_detail_table.json"
```

支持配置库键 `shop/*.json`、`gacha/*.json`、`depot/*.json`、`crisis/*.json`、`crisisV2/*.json`。`shop/shop-schedule.json` 配置商店列表生成器与窗口投影。省略该文件时使用默认策略。提供文件时须指定 `version: 1` 和至少一个 `stores` 条目。资源发布与服务端加载使用[同一份排期定义](../crates/dtnext-data/src/shop_schedule.rs)。`[[directory]]` 可设置 `optional = true` 允许目录不存在或没有 JSON。必需目录缺失或没有 JSON、配置源重复、下载失败、JSON 无效或必需形状不符时整批不发布。单文件大小限制为 64 MiB。

普通文件优先级为目录快照 < 官服同步 < 显式 `[[json]]`。卡池详情按池 ID 合并：开启官服同步或使用下方历史增量时，先继承上次已校验发布中的详情（优先于目录基线），再由本次官服响应更新当前开放池。因此卡池轮换后，上一轮抓到的详情不会丢失。不希望继承时，在 TOML 顶层设置 `preserve_gacha_history = false`；也可显式开启。非增量的 `[[json]]` 仍整表替换。响应信封的 `playerDataDelta` 不导入。

从可信历史快照离线补缺时，可以使用：

```toml
[[json]]
key = "gacha/gacha_detail_table.json"
source = "../run/resource-snapshots/archived-gacha.json"
merge_missing = true
sha256 = "<该文件的实际 SHA-256>"
```

历史快照使用 `{"details":{"<poolId>":{…}}}` 结构。更新器校验文件 SHA-256 及详情形状，只填补缺失的池 ID，不覆盖已有池，也不根据公告补造名单或概率。来源或旧发布校验失败时不切换 `current.json`。

### 可选官服会话同步

没有无需认证的官方公开商店／卡池详情静态源。设置 `official_session` 后可用**专门提供的现成官服会话**同步；更新器本身不执行手机号／密码登录，也不从客户端进程读取凭据。会话可由 `data-package official login` 生成（见[官服存档导入](data/02-player-state.md#官服存档导入)），桌面「官服账号」页用的是同一条命令。

```toml
official_session = "../run/official-resource-session.json"
```

把这行放在 TOML 顶层、所有 `[[directory]]` / `[[json]]` 前。会话文件格式：

```json
{
  "base_url": "https://ak-gs-gf.hypergryph.com",
  "uid": "<uid>",
  "secret": "<secret>",
  "seqnum": 1
}
```

`seqnum` 是下一请求使用的序号。会话文件含凭据，放在已忽略的 `run/` 下，不要提交，也不要和客户端共享同一会话。更新器独占会话锁，发送前原子预留序号、返回后持久化下一序号；请求结果不确定时留 `pending_seqnum` 并停止。此时需取得新会话，不能直接清掉标记重放原请求。

同步范围：High、Classic、Low、EPGS、Skin、Furni、Cash、Extra 商店列表，以及内容包中当前开放卡池的 `getPoolDetail`。去除 delta、角标等显式玩家字段，仅保留规则消费的商品字段。卡池详情按池 ID 排序，非零 `gachaObjGroupType` 不猜测其自选状态。

商店仍是抓取账号当时可见的快照，并非官方完整商品配置；该账号条件造成的不可见商品无法恢复。REP、Social、GP 有明确账号库存／等级投影，默认不从会话同步；LMTGS 使用本地规则生成，AllProductList 属于另一认证域，也不猜测获取方式。这些资源可用可信导出文件单独配置。任一会话请求失败则不发布部分批次；不自动重试带会话序号的请求。

## 定时检查与恢复

```sh
# 每小时检查一次；最小间隔60秒。Ctrl+C停止。
./target/debug/data-package.exe update --config config/resources.toml --watch 3600
```

这个旧的定时模式会更新磁盘 `current.json`，运行中的服务不会即时切换，未固定发布 ID 的服务重启时才会使用新指针。需要只准备、不改指针时，使用上面的统一准备入口。通过同一个输出根目录／缓存目录的系统文件锁避免并发更新；进程退出自动释放锁。公开资源 GET 有限重试，下载先写临时文件，失败不会替换已发布资源。

目录结构：

```text
data/resource-cache/bundles/       # 下载缓存及完整性 sidecar
data/resources/current.json       # 唯一发布指针（release ID）
data/resources/releases/<sha256>/
  release.json                    # 版本、包路径、配置键、全体文件摘要
  pkg/<content_hash>/              # Excel、schema、索引及原始清单
  configs/<namespace>/<file>.json  # 本次辅助资源
```

发布文件不可原地修改，旧发布和旧内容包保留。回滚时停止更新器，将 `current.json` 原子替换为某个已验证旧发布 ID，再以 `on_start=false` 重启服务；否则启动更新器会再次指向最新发布。

配置行和 `resources/current` 标记同一笔 redb 事务落盘，不会出现半批商品更新。相同发布不重复覆盖库内人工定制；新发布只覆盖列明的键，未列明的配置继续保留。资源更新不改玩家存档，也不发放或扣除资源。

## 运行中资源与规则诊断

管理控制台「运行概览」显示当前进程实际用的内容包摘要、由核验器记录的内容包所属发布，以及战斗规则的来源与摘要。桌面端管理服务时，在「服务端 → 总览」点「打开控制台」进入同一管理页。管理 CLI `dtnext-admin overview` 与已鉴权的 `GET /admin/v1/overview` 共用 `data.resources`（没有内容包时为 null）。公开探活及游戏 API 不返回它。

- `contentHash` 不改变原含义，标识 Excel 内容包。`packageRelease` 是内容包所属的核验发布及其中记录的客户端/资源版本，独立包为 null；不是磁盘 `current.json` 或当前向客户端分发的版本。
- `customContent` 和 `ruleData.loadedOverlay` 分开标识实际加载的自定义内容与外置规则文件。外置摘要覆盖按文件名排序的文件名和原始字节，不表示所有外置文件已被消费。
- `ruleData.battlePolicy` 标识实际被开战逻辑选中的规则原字节 SHA-256（外置或内置）和校验状态；非法外置规则不回退为内置。它不是所有业务规则的总指纹。已有战斗的结算仍遵循开战时冻结的规则。
- 新人资源关显示当前包声明的开通关卡与时长，连战显示实际接纳的新开局区间或关闭/异常；两者都从对应领域的生效规则读取。信用显示当前表阈值及未执行扣减的状态，不能视作现行余额上限。
- 只返回摘要和状态，不传规则正文、文件路径或账号数据。改磁盘文件不会改变当前进程摘要，按原方式加载新的配置才生效。

## 管理控制台实现计划

第一版拟在现有管理控制台增加“资源”页。管理员可以查到当前服务使用的一条表记录、一件商品或一个卡池，从已配置的来源更新整批资源，并判断新发布是否已生效。

1. **接入版本概览。** 启动时把实际选用的内容包和发布 ID 传给管理后端。页面分别展示运行中的发布、磁盘 `current.json` 指向的发布、客户端资源版本和内容包 hash。存在新的有效发布时显示“待重启生效”。直接用 `--package` 启动时也能浏览该包，并显示“独立内容包”。缺少更新配置时提示配置入口。
2. **浏览当前服务的资源。** 数据表按表名筛选，列出格式和可查询的索引。有索引和匹配 schema 的表可按键查看记录，JSON 表按实际结构预览，只有原始载荷的表展示元数据。商店按类别列出商品，可按商品 ID 定位价格和内容。卡池按池 ID 或名称查找，显示开放时间与已有详情，缺失详情时明确标注。商店和卡池从分片启动时装载的共享静态表提供只读视图，以反映配置库保留的历史键和人工定制。列表分页，单次详情限制大小。
3. **接入一次更新。** “更新资源”通过管理端已认证的写接口启动现有 `data-package update --config`。更新器路径和来源取自服务配置。后台执行，页面可刷新查看同一任务。重复点击返回在途任务，外部定时更新占用文件锁时提示“已有更新在运行”。任务结束后读取并校验发布指针，分别呈现内容无变化、新发布待生效或更新失败。状态刷新复用已校验发布的摘要，避免每次轮询重新读取整包。

实现时由 `dtnext-bin` 提供运行中资源视图和更新器调用入口，`dtnext-manage` 负责查询、更新任务状态和页面。内容读取沿用 `dtnext-data` 的包与索引接口，下载、缓存和原子发布继续由 `data-package` 负责。

首版完成的判断依据是同一实例上的一次版本切换。管理员能在发布 A 中定位表记录、商品和卡池，触发更新到 B 后仍能查到 A 的生效数据，并看到 B 待重启。按现有方式重启并加载 B 后，页面应显示 B 的版本和相应内容。若更新失败，页面应给出失败原因以及仍在生效的发布 ID。

## 客户端资源分发与历史配置

资源分发默认关闭，不改变游戏 API 的路由、内容包或玩家状态。启用后，一个进程发布一个平台和地区的资源视图：

- `GET/HEAD /assetbundle/official/{platform}/version`（也支持 `/config/prod/official/{platform}/version`）返回选定的客户端与资源版本。
- `GET/HEAD /assetbundle/official/{platform}/assets/{resVersion}/hot_update_list.json` 返回该版本清单，同目录的 `.dat` 可按清单下载。支持整件下载、`HEAD` 和单段 `Range`；本地不匹配文件报错，不会从另一版本找同名文件。没有本地副本时从固定官方 CDN 请求对应平台和来源版本。历史清单存在不代表 CDN 仍留有全部 `.dat`。
- 要让客户端使用本服务，客户端已信任的接入配置必须将资源 `hu` 和版本 `hv` 指向此入口。可选 `network_config` 指向已有的签名文件，服务原样提供给 `/config/prod/official/network_config`，不生成签名，也不替客户端修改信任。TLS 按现有接入/反代部署；普通 PC 本机接入默认保留原资源更新通道。旧版本若需要旧客户端或旧后端契约，必须另行匹配，不能靠热更降级可执行文件。

将配置保存在主配置的 `[asset_distribution]`，或单独存为 TOML 并通过 `--asset-profile <路径>` 加载。后者覆盖主配置中的分发区段。通过 `--check-asset-distribution` 离线校验清单和补丁、显示将生效的版本；切换文件后重启服务生效。所有路径相对于进程工作目录。保持同一进程为同一地区和平台，Windows 仅支持国服。

```toml
mode = "patch"
platform = "android"
region = "cn"
current_version = "26-11-13-06-37-23-89286612"

[[patches]]
version = "26-10-29-15-36-11-33649006"
bundles = ["pkgrps/btl_pfb_fx_enemy_19.ab"]

[[patches]]
version = "26-11-06-12-56-09-07186384"
bundles = ["pkgrps/btl_pfb_fx_enemy_19.ab", "pkgrps/btl_pfb_fx_enemy_20.ab"]

[snapshots."26-11-13-06-37-23-89286612"]
client_version = "2.7.91"
```

在该配置里，`history_root` 默认为 `data/resource-cache/resource-history`，清单默认取 `<根目录>/<Android|IOS|Windows>/<CN|EN|JP|KR|TC>/<版本>/hot_update_list.json`。每个 `[snapshots."<版本>"]` 也可指定 `manifest` 和可选 `asset_dir`（应为该版本原始 `.dat` 的只读目录；同名副本需与官方清单相符）。`client_version` 对选定版本必填；当前国服 Windows 若使用已校验的 `[resource_update]` 发布，其 `current_version`、清单和客户端版本可以从发布推导。

- **当前版**：`mode = "current"`，填写 `current_version` 和对应快照，不填 `patches`。
- **历史版**：`mode = "historical"`，填写 `historical_version` 和对应快照，不填 `patches`。原始清单不改写。
- **多版补丁**：`mode = "patch"`，保留当前版入口及资源索引，按 `[[patches]]` 顺序替换列出的同名独立 bundle，后列的兼容差异优先。不填某层的 bundles 时，自动选取该层相对当前版有差异的兼容同名项。变更后的清单公布稳定的派生版本，每个替换项跟随自己的历史来源；同一客户端仍可取得配置中声明的原始版本 URL。只接受相同清单格式、当前索引已可寻址、且双方都未打进大包的相容条目。不会合并或重签 `.idx`，也不会自动移植旧活动、业务数据、新名字或大包里的条目。混合版本即使能分发，也不等于通过游戏内资源依赖验证。

冲突默认用 `conflict_policy = "auto"`：同样的 MD5、下载大小和解压大小合并，保留已选来源；同名但不同的兼容候选由后列覆盖；索引未引用、源缺失、打包或结构不兼容的候选被跳过，保留已选或当前版。显式选择了与当前字节契约相同的文件时，也能把前层的改动退回当前。没有有效改动时继续发布当前版本。不知道客户端怎样引用的资源、清单自身的下载名碰撞，不能靠改名或请求期回落来绕过。需要把冲突当错误时用 `conflict_policy = "strict"`。

```sh
dtnext --asset-profile data/resource-cache/resource-history/profiles/android-cn-patch.toml --check-asset-distribution --asset-conflicts
```

报告列明冲突文件、候选版本、实际保留的来源和原因。报告是离线计划，不保证历史 CDN 对象仍可下载，也不改变已保存的配置。

## 版本测试账号

在测试配置顶层设置 `version_test_account_dir = "D:/develop/DoctorateNext/run/version-test"`，保留 `[resource_update]`，使用本机回环监听和 `auth_mode = "single"`。将测试配置另存于日常配置之外。不使用 `seed_save`、独立 `package`、混合资源或真实支付。启动时选当前已验证发布，也可用 `--resource-release <发布 ID>` 固定到历史发布；该发布必须包含同版本内容包。

服务启动时按发布 ID 分隔玩家、社交和配置数据库。桌面版首次打开且没有存档库清单时，默认选中「满配测试」共享槽。可在界面切换到普通档，也可用 `cargo xtask gui --no-maxed` 或直接启动前设置 `DTNEXT_GUI_MAXED=0` 选择普通开局。已有清单以保存的选择为准。

新建满配档按所选发布的实际内容包初始化，在私有分区记录内容哈希。同一共享槽跨发布沿用存档，启动时补齐解锁进度；内容哈希变化时追加缺少的可获取干员、升变职业和模组，不重置已有培养、装备选择、货币、材料或对局记录，不删除其他版本的干员。变更由所属分片写入 WAL。普通档不受影响。旧测试档和导入到测试槽的存档沿用原有解锁行为，未带托管标记时不追加干员、职业或模组。

首次账号包含内容包中可获取的干员，按各自上限配置精英化、等级、专精、潜能、信赖和模组；有升变定义时初始化各职业。每种养成材料和作战记录给 9,999，另有 1 亿龙门币、100 万合成玉、平台源石与寻访券。

满配进度包括内容包收录且已发布的主线、剧情关、资源关及活动关卡，另有回溯入口、情报处理室、干员密录与悖论模拟、训练场、剿灭、保全、卫戍协议与集成战略的局外解锁，以及时装、家具、名片等收藏。基建开放当前布局的槽位，功能舱室仍可自行布置。关卡仍按资源版本、复刻和活动日期决定可玩入口。回溯卷宗与微型故事存档沿用各自的入口和领奖记录。模板直接写入完成和解锁记录，关卡没有由此生成的代理录像。[PRTS 关卡一览](https://prts.wiki/w/%E5%85%B3%E5%8D%A1%E4%B8%80%E8%A7%88) · [PRTS 情报处理室](https://prts.wiki/w/%E6%83%85%E6%8A%A5%E5%A4%84%E7%90%86%E5%AE%A4)
