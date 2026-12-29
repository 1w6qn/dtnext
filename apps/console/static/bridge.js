import { locale, t } from "./i18n.js";
import { latestRead } from "./api.js";
import { $, formatUptime, node, numberFormat, putFields, setText } from "./ui.js";

export function createBridgePanel() {
  const filesRead = latestRead();
  const bridgeCapabilities = [
    ["luaPlugins", t("Lua 插件")], ["touchOverlay", t("触屏浮层")],
    ["keyboardShortcuts", t("键盘快捷键")], ["maaOnlineImport", t("MAA 在线导入")],
  ];
  const bridgeDate = new Intl.DateTimeFormat(locale, {dateStyle: "medium", timeStyle: "medium"});

  function bridgeSampleFields(ms, readAt) {
    if (ms == null) return [[t("采样时间"), t("未记录，时效未知")]];
    if (!Number.isSafeInteger(ms) || ms <= 0 || !Number.isFinite(new Date(ms).getTime())) {
      return [[t("采样时间"), t("时间无效，时效未知")]];
    }
    return [
      [t("采样时间"), bridgeDate.format(ms)],
      [t("读取时距采样"), ms > readAt ? t("采样晚于读取，请核对时钟") : formatUptime((readAt - ms) / 1000)],
    ];
  }

  const count = (n) => Number.isSafeInteger(n) && n >= 0;
  const platformName = (os) => ["windows", "android", "linux", "macos"].includes(os) ? os : null;

  function infoSnapshot(data, sample, version) {
    const caps = data.capabilities;
    if (typeof data.domainReady === "boolean" && count(data.apiCount) &&
        count(data.requests) && count(data.uptimeMs) && typeof caps?.platform === "string") {
      const platform = platformName(caps.platform);
      const arch = ["x86", "x86_64", "aarch64", "arm"].includes(caps.architecture) ? caps.architecture : t("未知");
      const features = bridgeCapabilities.map(([key]) => typeof caps[key] === "boolean" ? caps[key] : null);
      return {kind: "info", source: t("桥运行状态 · info"), platform, features, version, fields: [
        [t("平台 / 架构"), (platform ?? t("未知")) + " / " + arch], [t("桥包版本"), version ?? t("未知")], ...sample,
        [t("运行域"), data.domainReady ? t("已就绪") : t("未就绪")], [t("API 数量"), numberFormat.format(data.apiCount)],
        ...bridgeCapabilities.map(([, label], i) => [label, features[i] === null ? t("未知") : features[i] ? t("支持") : t("不支持")]),
        [t("累计请求"), numberFormat.format(data.requests)], [t("运行时间"), formatUptime(data.uptimeMs / 1000)],
      ]};
    }
    return null;
  }

  function pluginsSnapshot(data, sample, version) {
    if (Array.isArray(data.plugins) && data.count === data.plugins.length && count(data.eventCapacity) &&
        data.plugins.every((p) => typeof p?.name === "string" && ["builtin", "dynamic"].includes(p.kind))) {
      const builtin = data.plugins.filter((p) => p.kind === "builtin").length;
      const platform = platformName(data.platform);
      return {kind: "plugins", source: t("已加载插件 · plugins"), platform, version, fields: [
        [t("平台"), platform ?? t("未知")], [t("桥包版本"), version ?? t("未知")], ...sample,
        [t("已加载"), numberFormat.format(data.count)],
        [t("内置 / 动态"), numberFormat.format(builtin) + " / " + numberFormat.format(data.count - builtin)], [t("事件容量"), numberFormat.format(data.eventCapacity)],
      ]};
    }
    return null;
  }

  function desktopSnapshot(data, sample) {
    const states = {clean: t("原版客户端"), registered: t("已校验"), unverified: t("校验未通过")};
    const configured = data.configuredPlugins;
    if (data.found === true && typeof data.running === "boolean" &&
        typeof data.bridgeStatus === "string" && Object.hasOwn(states, data.bridgeStatus) &&
        (configured === null || (Array.isArray(configured) && configured.every((p) => typeof p?.id === "string")))) {
      const clientVersion = typeof data.version === "string" && /^\d{1,3}\.\d{1,3}\.\d{1,5}$/.test(data.version);
      return {kind: "desktop", source: t("桌面检测 · client-inspect"), fields: [
        [t("桥安装"), states[data.bridgeStatus]], [t("客户端版本"), clientVersion ? data.version : t("未识别")],
        ...sample, [t("客户端进程"), data.running ? t("运行中") : t("未运行")],
        [t("插件配置项"), configured ? numberFormat.format(configured.length) : t("未读取")],
      ]};
    }
    return null;
  }

  function bridgeSnapshot(json, readAt) {
    if (!json || typeof json !== "object" || ("ok" in json && json.ok !== true)) return null;
    const data = json.ok ? json.data : json;
    if (!data || typeof data !== "object") return null;
    const sample = bridgeSampleFields(data.sampledAtMs, readAt);
    const version = typeof data.bridgeVersion === "string" &&
      /^\d{1,5}\.\d{1,5}\.\d{1,5}(?:-[0-9A-Za-z.-]{1,24})?(?:\+[0-9A-Za-z.-]{1,24})?$/.test(data.bridgeVersion)
      ? data.bridgeVersion : null;
    return infoSnapshot(data, sample, version) ??
      pluginsSnapshot(data, sample, version) ??
      desktopSnapshot(data, sample);
  }

  function bridgeComparison(snapshots, infos) {
    const hints = [];
    const reports = snapshots.filter((s) => s.kind !== "desktop");
    if (reports.length > 1) {
      const versions = reports.map((s) => s.version).filter(Boolean);
      if (new Set(versions).size > 1) hints.push(t("桥包版本不一致，请核对各份快照的版本。"));
      else if (versions.length === reports.length) hints.push(t("桥包版本号相同，仍无法确认来自同一构建或同一次运行。"));
      if (versions.length < reports.length) hints.push(t("有快照缺少有效桥包版本号，无法核对全部版本。"));
      const plugins = reports.find((s) => s.kind === "plugins");
      if (plugins && plugins.platform && infos.every((s) => s.platform && s.platform !== plugins.platform)) {
        hints.push(t("plugins 与 info 所报平台不同，请分开解读。"));
      }
    }
    if (reports.length && reports.length < snapshots.length) {
      hints.push(t("桌面检测中的 Windows 客户端版本不参与桥包版本对照。配置项数不能代替已加载插件数。"));
    }
    if (infos.length === 2) {
      const windows = infos.find((s) => s.platform === "windows");
      const android = infos.find((s) => s.platform === "android");
      const differences = [];
      let compared = 0;
      bridgeCapabilities.forEach(([, label], i) => {
        if (windows.features[i] === null || android.features[i] === null) return;
        compared++;
        if (windows.features[i] !== android.features[i]) {
          differences.push(t("{label}仅 {platform} 报告支持", {label, platform: windows.features[i] ? "Windows" : "Android"}));
        }
      });
      if (!compared) hints.push(t("两份 info 缺少可对照的能力声明。"));
      else hints.push(t("两份 info 有 {count} 项能力可对照，{summary}。", {
        count: compared, summary: differences.join(t("，")) || t("所报支持情况相同"),
      }));
    }
    return hints;
  }

  function reset() {
    filesRead.invalidate();
    $("bridgeFiles").value = "";
    $("bridgeSnapshots").replaceChildren();
    $("bridgeHints").hidden = true;
    $("bridgeHints").replaceChildren();
    $("bridgeClear").hidden = true;
    setText("bridgeStatus", "");
  }

  function render(snapshots, readAt) {
    if (snapshots.includes(null)) {
      setText("bridgeStatus", t("无法识别快照，请选择成功返回的 info、plugins 或 client-inspect JSON。"));
      return;
    }
    const infos = snapshots.filter((s) => s.kind === "info");
    if (infos.length > 1 && (infos.length !== 2 || !infos.some((s) => s.platform === "windows") ||
        !infos.some((s) => s.platform === "android"))) {
      setText("bridgeStatus", t("同时查看两份 info 时，请分别选择 Windows 和 Android 的快照。"));
      return;
    }
    if (["plugins", "desktop"].some((kind) => snapshots.filter((s) => s.kind === kind).length > 1)) {
      setText("bridgeStatus", t("plugins 和 client-inspect 各限一份快照。"));
      return;
    }
    const hints = bridgeComparison(snapshots, infos);
    $("bridgeHints").replaceChildren(...hints.map(hint => node("li", hint)));
    $("bridgeHints").hidden = !hints.length;
    const ordered = [...infos, ...snapshots.filter((s) => s.kind !== "info")];
    $("bridgeSnapshots").replaceChildren(...ordered.map(({source, fields}) => {
      const list = node("dl", "", "module-fields");
      putFields(list, [[t("快照来源"), source], ...fields]);
      return list;
    }));
    setText("bridgeStatus", t("{time} 读取 {count} 份独立快照，时间按浏览器本地时区显示。", {
      time: bridgeDate.format(readAt), count: snapshots.length,
    }));
  }

  function read() {
    const files = Array.from($("bridgeFiles").files);
    if (!files.length) return;
    reset();
    if (files.length > 4 || files.some((file) => file.size > 1024 * 1024)) {
      setText("bridgeStatus", t("一次最多选择 4 份快照，每份不超过 1 MiB。"));
      return;
    }
    $("bridgeClear").hidden = false;
    setText("bridgeStatus", t("正在读取快照…"));
    const readAt = Date.now();
    return filesRead.run(
      () => Promise.all(files.map(async file => bridgeSnapshot(JSON.parse(await file.text()), readAt))),
      snapshots => render(snapshots, readAt),
      () => setText("bridgeStatus", t("读取失败，请检查文件是否为有效的 UTF-8 JSON。")),
    );
  }

  $("bridgeChoose").addEventListener("click", () => $("bridgeFiles").click());
  $("bridgeFiles").addEventListener("change", read);
  $("bridgeClear").addEventListener("click", reset);
  return {reset};
}
