# /homeTheme 路由检查与验证（2026-11-16）

状态：**已完成，1 / 1 条路由**：`POST /homeTheme/change`。

## 修复

旧规则只检查主题是否存在于 `display_meta_table.HomeBackgroundData.ThemeList`，不检查玩家解锁。修复前对条件未满足、没有 `unlock` 的 `tm_sui_1` 请求得到 HTTP 200，且 `homeTheme.selected` 被写为该主题；复现后立即恢复原主题。

现在同时要求主题存在、`homeTheme.themes[themeId].unlock > 0`，否则 HTTP 400、状态不变。修改位于 `crates/dtnext-rules/src/account/home.rs::set_home_theme`，HTTP、分片和 WAL 沿用既有链路。

## 验证

- 本机隔离 UID `1`，真实 PC 客户端 `2.7.91`，通过原生 `LuaSender.SendRequest` 发请求；服务端抓包确认 `/homeTheme/change` 与 `BestHTTP` UA。
- 客户端选择已解锁 `tm_rhodes_night` 后，响应 delta、服务端分区和原生 `playerHomeTheme.selectedId` 一致；重复设置返回空 delta。
- 本域 8 项边界检查全部通过：锁定／未知主题、缺字段、字段类型错误、数组、非法 JSON、无鉴权、幂等。拒绝类输入通过直接本机 HTTP 验证，避免触发客户端错误弹窗。
- 正常退出客户端、Ctrl+C 优雅停止服务后重启，客户端尚未登录时读回的 `homeTheme` 与停服前完整一致；重新登录后的原生模型仍为修改后的主题。
- 最后通过客户端恢复 `tm_rogue_4`，完整 `homeTheme` 分区与首次基线相同。

## 证据与范围

共享证据目录：`run/client-service/four-domains-2026-11-16/`。

- `home-theme-before-fix.json`：锁定主题被接受的旧行为。
- `boundaries.json`：最终构建 40 项检查，其中本域 8 项。
- `client-successes.json`：原生客户端主题切换与幂等。
- `client-held-state.json`、`recovered-state.json`、`native-recovered.json`：磁盘恢复及原生读回。
- `restoration.json`、`restored-state.json`：恢复原配置。

最终实测服务 SHA256：`9c440426c4d71caa2df5700c50c53487303d42d7e540f895bccaa90305575a56`。桥 DLL 未修改，SHA256 为 `bca297803429fc41a4fd01d01fb77564da9c2ab3526ff6eb64306a73ae0387d4`。

生产构建、契约生成检查通过。未新增永久测试、未运行 `cargo test`、未提交 Git；本轮临时脚本清理后仅保留证据。该完成标记仅覆盖本域，不代表客户端整体稳定性验收。
