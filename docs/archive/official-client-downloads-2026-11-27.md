# 《明日方舟》官方客户端下载链接

2026-11-27 核对。范围为《明日方舟》本篇的 Windows 和 Android 公开发行渠道，覆盖大陆官服、哔哩哔哩服、国际服、日服、韩服和台港澳服。固定文件链接对应核对当天取得的版本，滚动入口会随发行方更新。文件可达性通过 HTTP 响应头或小范围读取核对，商店页面的设备和地区限制以商店为准。

## 中国大陆

### 鹰角官服

| 平台 | 官方入口 | 2026-11-27 核验结果 |
| --- | --- | --- |
| Windows | [官网下载页](https://ak.hypergryph.com/download) · [公告直达启动器](https://launcher.hypergryph.com/launcher/get_latest_launcher?appcode=abYeZZ16BPluCFyT&channel=1&sub_channel=1&ta=arknights) · [官网下载页 Windows 分支](https://launcher.hypergryph.com/launcher/get_latest_launcher?appcode=abYeZZ16BPluCFyT&ta=arknights&channel=1) | 两个启动器入口均 `302` 至 `HypergryphLauncher_v1.6.0.1601_1_1_arknights.exe`，签名 CDN 响应 `206`，文件总大小 149,381,552 字节。安装后从鹰角启动器获取游戏本体。 [鹰角 PC 下载指引](https://ak.hypergryph.com/news/0717) · [PC 开放公告](https://ak.hypergryph.com/news/7388) |
| Windows 启动器 ZIP | [鹰角启动器版本接口](https://launcher.hypergryph.com/api/launcher/get_latest?appcode=abYeZZ16BPluCFyT&channel=1&sub_channel=1&target_app=Arknights) | HTTP `200` JSON 的 `zip_package_url` 指向带时效签名的 `HypergryphLauncher_v1.6.0.1601_1_1_arknights.zip`，文件响应 `206`，124,084,408 字节。 |
| Android | [鹰角官网](https://ak.hypergryph.com/) · [官网下载 APK](https://ak.hypergryph.com/downloads/android_lastest) · [鹰角 APK 解析入口](https://launcher.hypergryph.com/game/latest/GzD1CpaWgmSq1wew/1/1) | 从官网下载入口两次 `302` 返回 [官方 CDN 固定版本 APK](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/package/1/1/Android/79.0.0_R4C8v7EmosKsRK1Q/arknights-hg-2791.apk)，APK `2.7.91`，`206`，1,934,292,597 字节。 |

`/download` 是返回 HTML 的官方平台分流页，页面脚本按设备跳转。启动器 EXE 与 ZIP 的最终 `launcher-sign.hycdn.cn` 链接带时效签名，使用上表入口可以重新获取。鹰角 PC 下载指引明确，鹰角通行证和 bilibili 账号需使用对应渠道的启动器。 [官网下载页](https://ak.hypergryph.com/download) · [鹰角 PC 下载指引](https://ak.hypergryph.com/news/0717)

### bilibili 联运

| 平台 | 官方入口 | 2026-11-27 核验结果 |
| --- | --- | --- |
| Windows | [bilibili 游戏中心](https://www.biligame.com/detail/?id=117664) · [PC 游戏详情 API](https://line1-h5-pc-api.biligame.com/game/detail/gameinfo?game_base_id=117664) · [PC 详情 API 备用线路](https://line3-h5-pc-api.biligame.com/game/detail/gameinfo?game_base_id=117664) | `pc_download_link` 和 `pc_download_link2` 为游戏中心提供的 1.1.0.1102 启动器 EXE。两个 CDN 均 `206`，166,298,200 字节。 [主线路 EXE](https://pkg.biligame.com/games/HypergryphLauncher_v1.1.0.1102_2_2_arknights/112426/HypergryphLauncher_v1.1.0.1102_2_2_arknights.exe) · [备用线路 EXE](https://pkgdl.biligame.net/games/HypergryphLauncher_v1.1.0.1102_2_2_arknights/112426/HypergryphLauncher_v1.1.0.1102_2_2_arknights.exe) |
| Windows 鹰角 CDN | [B 服启动器 EXE 入口](https://launcher.hypergryph.com/launcher/get_latest_launcher?appcode=Ae1Pa3Oi2PRHpLAP&channel=2&sub_channel=2&ta=arknights) · [B 服启动器 ZIP 版本接口](https://launcher.hypergryph.com/api/launcher/get_latest?appcode=Ae1Pa3Oi2PRHpLAP&channel=2&sub_channel=2&target_app=Arknights) | 分别取得带签名的 `HypergryphLauncher_v1.6.0.1601_2_2_arknights.exe` 和同版本 ZIP，均 `206`，149,722,368 和 124,314,085 字节。 |
| Android | [bilibili 游戏中心](https://www.biligame.com/detail/?id=101772) · [移动端分享页](https://app.biligame.com/page/detail_share.html?id=101772) · [Android 游戏详情 API](https://line1-h5-pc-api.biligame.com/game/detail/gameinfo?game_base_id=101772) · [Android 详情 API 备用线路](https://line3-h5-pc-api.biligame.com/game/detail/gameinfo?game_base_id=101772) | `android_download_link` 和 `android_download_link2` 为 `com.hypergryph.arknights.bilibili` `2.7.91` APK。两个 CDN 均 `206`，1,959,715,292 字节。 [主线路 APK](https://pkg.biligame.com/games/mrfz_2.7.91_20261023_112922_95acf.apk) · [备用线路 APK](https://pkgdl.biligame.net/games/mrfz_2.7.91_20261023_112922_95acf.apk) |

鹰角还保留 [B 服 Android 解析入口](https://launcher.hypergryph.com/game/latest/GzD1CpaWgmSq1wew/2/2)。该入口 `302` 至 [鹰角 CDN 版本路径](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/package/2/2/Android/79.0.0_R4C8v7EmosKsRK1Q/arknights-bilibili-2791.apk)，终点返回 `404`。上表的 bilibili 两条 APK 直链可用。

### TapTap

| 平台 | 官方入口 | 2026-11-27 核验结果 |
| --- | --- | --- |
| Android | [TapTap 游戏页](https://www.taptap.cn/app/70253?os=android) · [鹰角官网的 TapTap 跳转](https://l.taptap.cn/H8VVNhvq?channel=rep-rep_typxbuxvnpi) | 页面 `200`，跳转 `302` 至同一游戏。Android 页面内嵌元数据为 `com.hypergryph.arknights-210.apk`，版本 `2.7.91`、包体 1,934,225,109 字节。游戏页引导通过 TapTap App 下载。 [TapTap 下载页](https://www.taptap.cn/download) |
| Windows | [TapTap 游戏页 PC 入口](https://www.taptap.cn/app/70253?os=pc) · [TapTap PC 游戏下载信息](https://www.taptap.cn/webapiv2/pc-game/v1/download?app_id=70253&platform=windows) | 游戏页 `200`，标注通过 TapTap PC 端下载。页面调用的接口返回 Windows 分发条目，响应未包含独立游戏包 URL。 [TapTap 下载页](https://www.taptap.cn/download) |

### 官网列出的 Android 模拟器合作入口

以下两个入口位于鹰角官网的下载配置，Windows 安装器用于在 PC 运行 Android 版。 [鹰角官网](https://ak.hypergryph.com/)

- [MuMu 合作下载入口](https://adl.netease.com/d/g/a11/c/yxmrfz) 返回 `200` 跳转页，其 Windows 分支指向 [MuMu 合作安装器](https://a11.gdl.netease.com/MuMuInstaller_3.1.5.0_yxmrfz2_zh-Hans_1689598660.exe)，安装器响应 `206`，5,564,920 字节。
- [雷电合作下载入口](https://game-service.ldmnq.com/game/download/dynamic-link?code=68u1km) 返回 `302` 至 [雷电合作安装器](https://ldstore.ldmnq.com/mngt/apk/arknights-ldinstaller-9.5.42.exe)，安装器响应 `206`，4,561,384 字节。

### 可追溯的测试入口

- **2018 回声测试 Android**。[测试开服公告](https://www.taptap.cn/moment/15206181714788515) 发布了 [Android 下载指引短链](https://t.cn/RgWAyMI)，跳转到 [旧官网指引](https://ak.hypergryph.com/info.html??linkid=record-17)，本次返回 `404`。公告另指向 TapTap 测试服专区，该测试页显示已失效。 [测试资格和下载说明](https://www.taptap.cn/moment/15202797737740521)
- **2019 收束测试 Android**。鹰角公告曾要求通过官网前往 TapTap 测试服专区下载安装。测试于 2019-04-08 结束，TapTap 现标为页面已失效。 [鹰角收束测试开服公告](https://ak.hypergryph.com/news/201903014.html) · [TapTap 收束测试公告](https://www.taptap.cn/moment/15230696054327549)
- **2026 PC 技术测试 Beta**。鹰角公告记载 Beta 启动器于 2026-02-10 05:59 停止更新维护。未找到仍可核验的官方公开 Beta 包体入口。 [鹰角 PC 下载指引](https://ak.hypergryph.com/news/0717)

### Windows 游戏本体分卷

鹰角启动器使用 [游戏版本元数据接口](https://launcher.hypergryph.com/api/proxy/batch_proxy)。发出 `POST` 并设置 `Content-Type: application/json`。下列请求取得官服游戏包数据，B 服将 `channel` 和 `sub_channel` 同时改为 `"2"`。在响应中读取 `proxy_rsps[0].get_latest_game_rsp.pkg.packs`，各项包括分卷 URL、大小和 MD5。请求参数通过公开工作流定位，以鹰角 API 的 `200` 响应与官方 CDN 实测作为分卷证据。 [查询参数线索](https://github.com/ERSTT/HG-Link/blob/main/.github/workflows/update_links.yml) · [B 服参数线索](https://github.com/ERSTT/HG-Link/blob/main/.github/workflows/update_links_bilibili.yml)

```json
{
  "proxy_reqs": [{
    "kind": "get_latest_game",
    "get_latest_game_req": {
      "appcode": "GzD1CpaWgmSq1wew",
      "channel": "1",
      "sub_channel": "1",
      "version": "",
      "launcher_appcode": ""
    }
  }]
}
```

2026-11-27 两个渠道均返回游戏版本 `2.7.91`、每渠道 21 个分卷。官服共 21,912,876,257 字节，B 服共 21,992,033,635 字节。逐条请求 `Range: bytes=0-63`，42 条均响应 `206`。APK、EXE、ZIP 验证也仅读取文件头和响应元数据。

<details>
<summary>Windows 2.7.91 官方 CDN 的 42 个分卷</summary>

| 分卷 | 官服 | B 服 |
| --- | --- | --- |
| 001 | [官服 001](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.001) | [B 服 001](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.001) |
| 002 | [官服 002](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.002) | [B 服 002](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.002) |
| 003 | [官服 003](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.003) | [B 服 003](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.003) |
| 004 | [官服 004](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.004) | [B 服 004](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.004) |
| 005 | [官服 005](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.005) | [B 服 005](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.005) |
| 006 | [官服 006](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.006) | [B 服 006](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.006) |
| 007 | [官服 007](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.007) | [B 服 007](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.007) |
| 008 | [官服 008](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.008) | [B 服 008](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.008) |
| 009 | [官服 009](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.009) | [B 服 009](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.009) |
| 010 | [官服 010](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.010) | [B 服 010](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.010) |
| 011 | [官服 011](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.011) | [B 服 011](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.011) |
| 012 | [官服 012](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.012) | [B 服 012](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.012) |
| 013 | [官服 013](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.013) | [B 服 013](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.013) |
| 014 | [官服 014](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.014) | [B 服 014](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.014) |
| 015 | [官服 015](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.015) | [B 服 015](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.015) |
| 016 | [官服 016](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.016) | [B 服 016](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.016) |
| 017 | [官服 017](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.017) | [B 服 017](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.017) |
| 018 | [官服 018](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.018) | [B 服 018](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.018) |
| 019 | [官服 019](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.019) | [B 服 019](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.019) |
| 020 | [官服 020](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.020) | [B 服 020](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.020) |
| 021 | [官服 021](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/1/1/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-HG.zip.021) | [B 服 021](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/79.0/update/2/2/Windows/79.0.0_R4C8v7EmosKsRK1Q/packs/production_079-79.0.0-f5c85b0da30-54-bilibili.zip.021) |

</details>

### 历史版本 CDN

这些链接取自公开的历史启动器元数据快照，并向鹰角 CDN 直接验证。Android 包路径使用快照中的发布目录与包文件名匹配。历史包体可访问性以本次 HTTP 结果为准。

| 官服 Android | 官方 CDN | 总字节数 |
| --- | --- | ---: |
| 2.7.81 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/package/1/1/Android/78.0.0_JUx7W5FdXjUAfFDx/arknights-hg-2781.apk) | 1,861,585,573 |
| 2.7.71 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/package/1/1/Android/77.0.0_o2Ri5AN2Z7XXjdtF/arknights-hg-2771.apk) | 1,882,311,496 |
| 2.7.61 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/76.0/package/1/1/Android/76.0.0_jbAnLFy2dtzNQvii/arknights-hg-2761.apk) | 2,109,579,544 |
| 2.7.51 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/75.0/package/1/1/Android/75.0.0_on1FEr6BLTxmDmQD/arknights-hg-2751.apk) | 2,105,745,348 |
| 2.7.41 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/74.0/package/1/1/Android/74.0.0_UR6RdckAf6SA49i2/arknights-hg-2741.apk) | 2,062,252,913 |
| 2.7.31 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/73.0/package/1/1/Android/73.0.0_nY2KT0DHiqw8AtEt/arknights-hg-2731.apk) | 2,028,011,646 |
| 2.7.21 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/72.0/package/1/1/Android/72.0.0_8MNL3X4uMH2LNVMy/arknights-hg-2721.apk) | 2,081,715,007 |
| 2.7.11 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/71.0/package/1/1/Android/71.0.0_qtCecJWKvrNRZrhq/arknights-hg-2711.apk) | 2,064,511,692 |
| 2.7.01 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/70.0/package/1/1/Android/70.0.0_zWbufk2gHo6hsf0q/arknights-hg-2701.apk) | 2,048,115,978 |
| 2.6.91 | [APK 文件](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/69.0/package/1/1/Android/69.0.0_OCI5nGSI9gIFzxQn/arknights-hg-2691.apk) | 1,939,420,321 |

历史 Windows 分卷快照里的 `pkg.packs[].url` 列出了每条原始官方 CDN 链接。下面给出已逐条验证的版本及范围，固定版本可能随 CDN 清理而失效。

| 渠道 | 游戏版 / 构建 | 分卷数 | 本次 HTTP 结果 | 历史链接 |
| --- | --- | ---: | --- | --- |
| 官服 | 2.7.81 / 78.0.0 | 20 | 20 条 `206` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/338e7dd98921527bc497397ebcc377d40ad3b82c/links/Arknights.json) |
| 官服 | 2.7.71 / 77.0.0 | 20 | 20 条 `206` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/70c81bea28adecbb05d169480e2ca677d07836ad/links/Arknights.json) |
| 官服 | 2.7.61 / 76.0.0 | 20 | 10 条 `206`，6 条 `403`，4 条连接中断 | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/76.0/update/1/1/Windows/76.0.0_jbAnLFy2dtzNQvii/packs/production_076-76.0.0-77edc7a6880-45-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/efa5b25046fa7f06d071f83b2c9c3136acd97e64/links/Arknights.json) |
| 官服 | 2.7.51 / 75.0.0 | 19 | 3 条 `206`，15 条 `403`，1 条连接中断 | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/75.0/update/1/1/Windows/75.0.0_on1FEr6BLTxmDmQD/packs/production_075-75.0.0-d68d1242a14-40-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/0caa1f1bf2da029de56d4be841cc6bb6e1c8a39c/links/Arknights.json) |
| 官服 | 74.0.0 | 19 | 3 条 `206`，16 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/74.0/update/1/1/Windows/74.0.0_UR6RdckAf6SA49i2/packs/074-74.0.0-11d8610cef2-38-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/50281bb2f870a697168cee25e50bc376f335980d/links/Arknights.json) |
| 官服 | 73.0.0 | 19 | 19 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/73.0/update/1/1/Windows/73.0.0_nY2KT0DHiqw8AtEt/packs/production_073-73.0.0-4e297f09ed3-36-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/963596e1a7889e1ab4dac23bd24f2e513345233a/links/Arknights.json) |
| 官服 | 72.0.0 | 18 | 18 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/72.0/update/1/1/Windows/72.0.0_8MNL3X4uMH2LNVMy/packs/production_072-72.0.0-b5ace9053d2-32-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/3fc5113694d8996e1dcbfe76f0f0b0e1199d45ab/links/Arknights.json) |
| 官服 | 71.0.0 | 18 | 18 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/71.0/update/1/1/Windows/71.0.0_qtCecJWKvrNRZrhq/packs/production_071-71.0.0-1040312f4f9-31-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/b9a7f306af06ed620232645152ddee29deee925d/links/Arknights.json) |
| 官服 | 70.0.1 | 18 | 18 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/70.0/update/1/1/Windows/70.0.1_bcu0oo002znk4Gef/packs/production_070-70.0.1-70.0.1-c97286f0aea-3-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/dee07ba34a818283ac3a89d9984fa86966cfa9c1/links/Arknights.json) |
| 官服 | 70.0.0 | 18 | 18 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/70.0/update/1/1/Windows/70.0.0_zWbufk2gHo6hsf0q/packs/production_070-70.0.0-c97286f0aea-25-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/b64a1e3f3903d574cca411ab78df20666ec4d790/links/Arknights.json) |
| 官服 | 69.0.2 | 17 | 17 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/69.0/update/1/1/Windows/69.0.2_quLiAy9l5N9PHi54/packs/Arknights_HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/38c1eea880c182fa265f8de4e3377ea2e4468b07/links/Arknights.json) |
| 官服 | 69.0.0 | 17 | 17 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/69.0/update/1/1/Windows/69.0.0_OCI5nGSI9gIFzxQn/packs/production_069-69.0.0-410c0b71830-11-HG.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/07ab31bbee85bb1f106e1d21248552c054b64bf9/links/Arknights.json) |
| B 服 | 2.7.81 / 78.0.0 | 20 | 20 条 `206` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/9d8738103ae25f1df24317dc25a5c1635b545266/links-bilibili/Arknights.json) |
| B 服 | 2.7.71 / 77.0.0 | 20 | 20 条 `206` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/6fe84bc4efdc52142655eb6eca1868ef021a4d8f/links-bilibili/Arknights.json) |
| B 服 | 2.7.61 / 76.0.0 | 20 | 20 条 `403` | [官方首卷](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/76.0/update/2/2/Windows/76.0.0_jbAnLFy2dtzNQvii/packs/production_076-76.0.0-77edc7a6880-45-bilibili.zip.001) · [分卷快照](https://github.com/ERSTT/HG-Link/blob/a1b75f63c3d87a143fd894e91a33fbe43a195aad/links-bilibili/Arknights.json) |

2026 年 1 月 PC Beta 时期的官服构建 `69.0.0` 和 `69.0.2` 留有游戏分卷快照，本次各 17 条均返回 `403`。鹰角公告另记载 Beta 启动器于 2026-02-10 05:59 停止更新维护。 [鹰角 PC 下载指引](https://ak.hypergryph.com/news/0717)

<details>
<summary>四套可完整访问的历史 Windows 分卷直链</summary>

| 官服 2.7.81 | B 服 2.7.81 | 官服 2.7.71 | B 服 2.7.71 |
| --- | --- | --- | --- |
| [001](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.001) | [001](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.001) | [001](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.001) | [001](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.001) |
| [002](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.002) | [002](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.002) | [002](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.002) | [002](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.002) |
| [003](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.003) | [003](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.003) | [003](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.003) | [003](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.003) |
| [004](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.004) | [004](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.004) | [004](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.004) | [004](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.004) |
| [005](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.005) | [005](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.005) | [005](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.005) | [005](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.005) |
| [006](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.006) | [006](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.006) | [006](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.006) | [006](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.006) |
| [007](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.007) | [007](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.007) | [007](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.007) | [007](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.007) |
| [008](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.008) | [008](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.008) | [008](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.008) | [008](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.008) |
| [009](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.009) | [009](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.009) | [009](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.009) | [009](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.009) |
| [010](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.010) | [010](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.010) | [010](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.010) | [010](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.010) |
| [011](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.011) | [011](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.011) | [011](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.011) | [011](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.011) |
| [012](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.012) | [012](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.012) | [012](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.012) | [012](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.012) |
| [013](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.013) | [013](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.013) | [013](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.013) | [013](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.013) |
| [014](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.014) | [014](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.014) | [014](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.014) | [014](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.014) |
| [015](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.015) | [015](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.015) | [015](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.015) | [015](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.015) |
| [016](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.016) | [016](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.016) | [016](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.016) | [016](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.016) |
| [017](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.017) | [017](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.017) | [017](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.017) | [017](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.017) |
| [018](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.018) | [018](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.018) | [018](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.018) | [018](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.018) |
| [019](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.019) | [019](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.019) | [019](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.019) | [019](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.019) |
| [020](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/1/1/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-HG.zip.020) | [020](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/78.0/update/2/2/Windows/78.0.0_JUx7W5FdXjUAfFDx/packs/production_078-78.0.0-f1512ceb832-52-bilibili.zip.020) | [020](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/1/1/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-HG.zip.020) | [020](https://ak.hycdn.cn/GzD1CpaWgmSq1wew/77.0/update/2/2/Windows/77.0.0_o2Ri5AN2Z7XXjdtF/packs/production_077-77.0.0-c2e7ae33b25-48-bilibili.zip.020) |

</details>

## 国际服、日服和韩服

三个地区的 Windows 安装器均为 Yostar 启动器 `1.8.1`。各地区官网的公开下载配置返回 `client` 和 `GoogleLink` 字段，三个 Windows 直链均返回 HTTP 200 和文件长度。

| 地区 | Windows | Android | 官方来源 |
| --- | --- | --- | --- |
| 国际服 EN | [安装器 EXE](https://launcher-pkg-ark-en.yo-star.com/install_pkg/game_launcher/Arknights_EN/Arknights_EN_Gamelauncher-1.8.1-setup.exe) · [发布短链](https://arknightsen.go.link/8YQxn) · [Google Play Games](https://play.google.com/pc-store/games/details?id=com.YoStarEN.Arknights) | [Google Play](https://play.google.com/store/apps/details?id=com.YoStarEN.Arknights) · `com.YoStarEN.Arknights` | [官网](https://www.arknights.global/) · [PC FAQ](https://www.arknights.global/news/4335?list=true) · [下载配置](https://www.arknights.global/api/resource/game-download-link?index=1&size=999) |
| 日服 JP | [安装器 EXE](https://launcher-pkg-ark-jp.yo-star.com/install_pkg/game_launcher/Arknights_JP/Arknights_JP_Gamelauncher-1.8.1-setup.exe) · [Google Play Windows 入口](https://play.google.com/pc-store/games/details?id=com.YoStarJP.Arknights) | [Google Play](https://play.google.com/store/apps/details?id=com.YoStarJP.Arknights) · `com.YoStarJP.Arknights` | [官网](https://www.arknights.jp/) · [官方 FAQ](https://www.arknights.jp/contact-1-hint) · [下载配置](https://www.arknights.jp/api/resource/game-download-link?index=1&size=999) |
| 韩服 KR | [安装器 EXE](https://launcher-pkg-ark-kr.yo-star.com/install_pkg/game_launcher/Arknights_KR/Arknights_KR_Gamelauncher-1.8.1-setup.exe) · [Google Play Games](https://play.google.com/pc-store/games/details?id=com.YoStarKR.Arknights) | [Google Play](https://play.google.com/store/apps/details?id=com.YoStarKR.Arknights) · [ONE store](https://m.onestore.co.kr/v2/ko-kr/app/0000749849) · `com.YoStarKR.Arknights`（Google Play） | [官网](https://arknights.kr/) · [PC 发布视频](https://www.youtube.com/watch?v=pwGuWDLp7Co) · [下载配置](https://arknights.kr/api/resource/game-download-link?index=1&size=999) |

- 日服 [2020 年开服公告](https://www.arknights.jp/news/108) 还保留[初版公开下载短链](https://bit.ly/2FOKJ0l)，使用 Android 标识访问会跳至对应 Google Play 包名。当前 Google Play Windows 入口在核对环境跳回应用商品页，商品页仍列出 Windows。
- 韩服下载配置仍列出 [Galaxy Store](https://galaxystore.samsung.com/detail/com.YoStarKR.Samsung.Arknights) 和 [ONE store 旧入口](https://m.onestore.net/zh-CN-sg/apps/appsDetail?prodId=0000749849&pause=N)，两条链接均在核对环境重定向后返回 HTTP 404。ONE store 的韩区现行页面可查到 Yostar Limited. 的同一商品 `0000749849`。
- 国际服、日服和韩服官网的 Android 下载按钮均导向应用商店。

## 台港澳服

| 平台 | 官方链接 | 说明 |
| --- | --- | --- |
| Windows 原生 | [GRYPHLINK 滚动入口](https://launcher.gryphline.com/launcher/get_latest_launcher?appcode=TiaytKBUIEdoEwRT&channel=6) · [1.6.0.1612 安装器 EXE](https://launcher.hg-cdn.com/TiaytKBUIEdoEwRT/launcher/6/6/official/1.6.0_s2nHVJbcPQrJnjb8/2BI9Aq6G/GRYPHLINK_v1.6.0.1612_6_6_official.exe) · [同版启动器 ZIP](https://launcher.hg-cdn.com/TiaytKBUIEdoEwRT/launcher/6/6/official/1.6.0_s2nHVJbcPQrJnjb8/2BI9Aq6G/GRYPHLINK_v1.6.0.1612_6_6_official.zip) | 滚动入口 GET 返回 HTTP 302，EXE 返回 HTTP 200，ZIP 返回 HTTP 206。安装后在 GRYPHLINK 内选择《明日方舟》。[台港澳官网](https://ak.gryphline.com/) · [启动器 ZIP 版本接口](https://launcher.gryphline.com/api/launcher/get_latest?appcode=TiaytKBUIEdoEwRT&channel=6&sub_channel=6) |
| Windows Google Play Games | [官网跳转](https://googleplaypc.onelink.me/le1O/GPPC) · [Google Play Games](https://play.google.com/googleplaygames/tw.txwy.and.arknights) | 官方公告记载该版在 2026-09-21 上架。Google Play 最终页面会随访问地区跳转。[官方公告](https://ak.gryphline.com/news/5943) |
| Android | [官网设备识别入口](https://gryphline-official.onelink.me/B3et/web) · [Google Play](https://play.google.com/store/apps/details?id=tw.txwy.and.arknights) | Android 标识访问官网跳转时返回该包名 `tw.txwy.and.arknights` 的 `market://` 链接。旧代理[龍成官网](https://ak.txwy.tw/) 的 Android 按钮也指向同一 Google Play 商品。 |

### Windows 游戏本体分卷

向 [GRYPHLINK 游戏版本接口](https://launcher.gryphline.com/api/proxy/batch_proxy) 发送与大陆相同结构的 JSON POST。将 `appcode` 设为 `uiCaUeGDB2htwXSv`，`channel` 和 `sub_channel` 设为 `"6"`，`launcher_appcode` 设为 `TiaytKBUIEdoEwRT`。官方响应的 `client_version` 为 `37.7.41`，分发版本为 `74.0.1`。

`pkg.packs` 中的 19 个分卷合计 19,383,007,453 字节，逐个请求前 4 字节均返回 HTTP 206。

<details>
<summary>台港澳服 Windows 分卷直链</summary>

| 分卷 |
| --- |
| [Arknights_TC.zip.001](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.001) |
| [Arknights_TC.zip.002](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.002) |
| [Arknights_TC.zip.003](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.003) |
| [Arknights_TC.zip.004](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.004) |
| [Arknights_TC.zip.005](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.005) |
| [Arknights_TC.zip.006](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.006) |
| [Arknights_TC.zip.007](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.007) |
| [Arknights_TC.zip.008](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.008) |
| [Arknights_TC.zip.009](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.009) |
| [Arknights_TC.zip.010](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.010) |
| [Arknights_TC.zip.011](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.011) |
| [Arknights_TC.zip.012](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.012) |
| [Arknights_TC.zip.013](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.013) |
| [Arknights_TC.zip.014](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.014) |
| [Arknights_TC.zip.015](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.015) |
| [Arknights_TC.zip.016](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.016) |
| [Arknights_TC.zip.017](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.017) |
| [Arknights_TC.zip.018](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.018) |
| [Arknights_TC.zip.019](https://ak-tw.hg-cdn.com/uiCaUeGDB2htwXSv/74.0/update/6/6/Windows/74.0.1_05JOH824MXgrhO6w/packs/Arknights_TC.zip.019) |

</details>
