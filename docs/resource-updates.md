# 资源自动更新

若需要按 Git 提交查找旧关卡、旧表或已删除路径，见[国服资源历史索引](../tools/resource-history/README.md)。该索引仅供追溯，不参与运行时发布。

`data-package update` 将官方 Excel 与辅助 JSON 构建成不可变资源发布，全部校验后原子切换 `current.json`。服务端启动时更新并校验发布，再把商店、卡池等资源以一笔事务导入配置库。运行中的服务继续使用启动时的数据，重启后应用新发布。

## 准备与启动

在仓库根目录执行：

```powershell
. ./scripts/env.ps1
cargo build -p data-package -p dtnext-bin

# schema 是构建输入，不从不明地址自动下载。指定匹配客户端版本的 schema JSON 目录。
# 本机已有 DoctorateTs 时可一次性复制；换机器需改成自己的来源。
New-Item -ItemType Directory -Force data/schemas | Out-Null
Copy-Item ../DoctorateTs/scripts/vendor/fbs-schemas/*.json data/schemas/

# 检查 config/resources.toml 中的源路径与客户端版本，然后更新一次。
./target/debug/data-package.exe update --config config/resources.toml

# 样例服务配置已启用启动检查；两个 exe 应放在同一目录。
./target/debug/dtnext.exe --config config/dtnext.toml
```

运行配置中的 `[resource_update]`：

| 字段 | 默认值 | 含义 |
| --- | --- | --- |
| `config` | `config/resources.toml` | 传给更新器的配置路径 |
| `root` | `data/resources` | 服务端读取发布的位置，须与更新器输出一致 |
| `on_start` | `true` | 启动时执行更新器；设为 false 仅加载现有发布 |
| `required` | `false` | true 时更新失败或没有发布则拒绝启动 |
| `updater` | 服务端同目录 `data-package(.exe)` | 可显式指定更新器路径 |

删除 `[resource_update]` 则保持原有加载行为。配置中的路径按服务端工作目录解析；更新器 TOML 内的路径按该 TOML 所在目录解析。

默认更新失败会继续使用调用更新器前已校验的发布；首次无发布则使用原 `package` 和迁移源。已经存在但损坏的发布会明确阻止启动。显式 `--package` 必须与发布包指向同一目录，避免把新商店／卡池配置搭配旧表；要固定旧包可禁用整个资源发布接线。

## Excel 来源与校验

默认链路：官方 Windows `version` → 相同 `resVersion` 下的 `hot_update_list.json` → 全部 `anon/*.bin` 对应 `.dat`。表名藏在 bundle 内，不能仅下载上一版本识别到的表，否则会漏掉新增或换名的表。

- `version_url` 和含 `{resVersion}` 的 `assets_url` 可配置，便于使用受信任镜像。
- `client_version` 可固定兼容版本；样例固定 `2.7.91`。官方客户端版本变化时先核对 schema，再调整配置。
- 清单 `totalSize` 是 ZIP 长度，`abSize` 是解压后的 bundle 长度。完整 MD5 存在且 `meta&1 == 0` 时校验 MD5；anon 的四位短令牌不是完整 MD5。文件名中的 32hex 也不是下载内容 MD5。
- 所有下载校验 ZIP 单条目、大小及 CRC；缓存 sidecar 同时绑定清单条目的元数据和本地 SHA-256。缓存不完整或摘要不符时重新下载。
- 必须包含工具白名单全部 63 张表，FBO 表必须有匹配 schema 并成功生成容器索引，之后执行 `verify` 和实际 `Package::open`。缺表／缺 schema 不发布半个包。
- 清单和 schema 摘要都未变化时复用已校验包，不重新生成索引；资源发布 ID 由完整 manifest 的 SHA-256 决定，相同输入得到相同发布。

schema 漂移的自动校验只能发现缺失和解析错误，不能证明所有字段语义仍兼容。schema 应通过客户端契约或内容包核验后更新，不自动猜测新字段布局。

## 商店、卡池及其他 JSON

这些资源并不全在 Excel 内。默认 `[[directory]]` 跟踪仓库 `data/shop`、`data/gacha`、`data/depot`、`data/crisis`、`data/crisisV2` 下的 JSON，文件变化会在下一次成功发布／启动后覆盖已有配置库对应行。它们仍是原有迁移或抓包来源，不能因为自动导入就视为最新官方全量数据。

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

支持配置库键 `shop/*.json`、`gacha/*.json`、`depot/*.json`、`crisis/*.json`、`crisisV2/*.json`。`shop/shop-schedule.json` 可配置商店列表生成器与窗口投影；缺失时使用兼容默认策略。目录不存在、配置源重复、下载失败、JSON 无效或必需形状不符时整批不发布。单文件大小限制为 64 MiB。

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

没有无需认证的官方公开商店／卡池详情静态源。设置 `official_session` 后可用**专门提供的现成官服会话**同步；更新器不执行手机号／密码登录，不从客户端进程读取凭据。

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

```powershell
# 每小时检查一次；最小间隔60秒。Ctrl+C停止。
./target/debug/data-package.exe update --config config/resources.toml --watch 3600
```

定时模式只准备下一发布，运行中的服务重启后生效。通过同一个输出根目录／缓存目录的系统文件锁避免并发更新；进程退出自动释放锁。公开资源 GET 有限重试，下载先写临时文件，失败不会替换已发布资源。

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

本次实施与实测范围见[验证记录](archive/resource-updates-2026-11-17.md)。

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
- 要让客户端使用本服务，客户端已信任的接入配置必须将资源 `hu` 和版本 `hv` 指向此入口。可选 `network_config` 指向已有的签名文件，服务原样提供给 `/config/prod/official/network_config`，不生成签名，也不替客户端修改信任。TLS 按现有接入/反代部署；现有 PC 本机接入脚本不重定向资源。旧版本若需要旧客户端或旧后端契约，必须另行匹配，不能靠热更降级可执行文件。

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

```powershell
dtnext --asset-profile data/resource-cache/resource-history/profiles/android-cn-patch.toml --check-asset-distribution --asset-conflicts
```

报告列明冲突文件、候选版本、实际保留的来源和原因。报告是离线计划，不保证历史 CDN 对象仍可下载，也不改变已保存的配置。
