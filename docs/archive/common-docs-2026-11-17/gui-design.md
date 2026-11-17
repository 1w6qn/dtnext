> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../gui-design.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# DoctorateNext · GUI 约束（管理面 / Web 控制台 / 桌面启动器）

> 状态：约束清单（未实现）。这里只记录不可违反的边界；端点、命令目录、WAL op 编号、页面与切片等细节，实现时随切片再定。

## 一句话

管理面负责全部运营语义（鉴权、读模型、命令、审计）；Web 控制台与桌面启动器都是薄客户端，只做展示、确认与导航。

## 不可变约束

1. **独立监听、独立凭据**：`admin_listen` 缺省不监听；开启后只绑回环，必须 token，默认只读，写需显式开启。管理 token 与游戏 `dev_secret` 完全分离，不复用、不打印到日志。
2. **写 = 管理命令 → 分片 → WAL**：新增 `OP_ADMIN_*`；HTTP 层不得直接改 redb、WAL 或存档字节。新 op 必须同时实现重放分支（旧二进制会静默忽略未知 op），审计与重放同源。
3. **读 = 分片控制通道**：管理线程不持有玩家状态指针，不跨分片共享可变状态；读走每条分片的有界控制队列（小深度、限流、超时）。
4. **管理面嵌入主进程、独立线程与监听**：不引入第二写者，不做独立进程 + IPC；管理面故障或卡死不得影响游戏面。
5. **控制面状态单独存放**：审计、幂等键、账号限制等放独立 redb，不塞进玩家存档或快照。
6. **与游戏面隔离**：游戏端口上不存在 `/admin` 路径（仍 404）；管理 API 用自己的信封与错误码，不复用 `playerDataDelta`。
7. **Web 控制台 = SSR + 原生 JS/CSS**：零 Node 构建链、无 CDN、可离线，静态资源编进二进制。
8. **桌面启动器 = 原生 Rust 单 exe**：只做进程生命周期、配置、内容包校验、日志、指标、打开控制台；不复制运营 UI、不改存档。停止走管理面 shutdown 命令（release 为 panic=abort，信号不等同优雅关停）。
9. **分发不引入运行时依赖**：服务端 + 启动器 + 内容包 = 一个 zip；不依赖 Node、JRE、WebView、外部数据库。
10. **命令白名单编译期固定**：无运行时插件/脚本；需要新能力就发新二进制。
11. **内容包只读展示**：不提供热切换（留 v2）。
12. **失败必须显性**：存储打开失败（无持久化）等降级状态要在管理面显性告警，不能静默。
13. **危险写操作**：dry-run 预览 + 二次确认 + 审计（request_id、操作者、wal_seq）。
14. **不写自动化测试**：验收 = 手工步骤 + bench + WAL 重放对拍。

## 实现进度（2026-11-13，G0/G1）

已落地（仅读路径，管理面默认只读）：

- `crates/dtnext-core`：`Config.admin_listen` + `[manage]` 子表（`ManageConfig`，全字段带默认值）。
- `crates/dtnext-shard`：每分片第二条有界控制通道（深度 32）+ 只读控制命令 `Stats / ListPlayers / PlayerMeta / ReadPartition / Ping`；控制 drain 只在玩家请求间隙（超时空档 ≤8 条、单请求后 ≤2 条），玩家热路径优先。
- `crates/dtnext-manage`：`/admin/v1` 的 health / overview / shards / shards/{id} / players / players/{uid} / players/{uid}/partitions/{key} / metrics / config，以及 ticket→login→logout 会话；Bearer 或 HttpOnly Cookie；Origin 校验、CSRF、2s 后端超时、请求体上限、安全头；内置控制台（`/console`，手写 HTML/CSS/JS，编进二进制）。
- `crates/dtnext-bin`：管理面独立 OS 线程 + 独立 current_thread runtime；绑定或 token 失败只禁用管理面，不影响游戏面；关停先停管理面再落分片快照。`manage_backend.rs` 把分片控制句柄桥接为管理面 `Backend`。

本机手工验收（18443/18444，2 分片）：health 200、无凭据 401、Bearer 读 200、玩家物化后 overview/players/player/partition 一致、缺失分区 404、非法 Origin 403、超限请求体 413、DELETE 405、ticket 重放 401、无 CSRF 登出 403、登出后 401、游戏端口 `/admin/*` 仍 404。

### G2 抓包（2026-11-13）

- `crates/dtnext-net::capture`：游戏端口常开的有界抓包环（容量 200、单条 body ≤ 16 KiB、JSON/urlencoded 自动脱敏、gzip 有界解压、超限/非 UTF-8 只记原因），随进程退出丢弃、不落盘；管理面通过 `Arc<Capture>` 只读快照。抓包环常开但内存有上界（约 6 MiB 量级），即使管理面关闭也不影响游戏面。
- `crates/dtnext-manage`：`GET /admin/v1/capture`（`limit/offset/method/status/text/since`）、`GET /admin/v1/capture/{seq}`（含 body）、`GET /admin/v1/capture/export`（最多 200 条含 body，供导出）、`POST /admin/v1/capture/clear`（只清内存环，只读模式也允许，需 CSRF）。
- 控制台新增「抓包」面板：3s 轮询、路径/uid/查询串过滤、2xx/4xx/5xx 筛选、单条详情（请求/响应 body pretty JSON、耗时、字节数、说明）、暂停、清空、导出 `.jsonl`。
- 边界：记录的是**服务端解密后的 HTTP**（客户端 → 私服），不是网卡原始报文——Windows 下 Npcap/WinDivert 需要驱动与管理权限、回环流量抓取不可靠，且违反「不引入运行时依赖」；真实客户端 HTTPS/官服抓包仍走客户端侧改造或代理路线。真机（游戏客户端）验收未做。

暂未实现：写命令目录（`OP_ADMIN_*`）、审计/幂等/control.redb、踢下线、桌面启动器（G7）、`/admin/v1/shutdown`（等启动器切片一起做）。
