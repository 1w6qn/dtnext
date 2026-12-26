"use strict";

const catalogDate = new Intl.DateTimeFormat("zh-CN", {dateStyle: "short", timeStyle: "short"});

function catalogTime(ts) {
  const date = new Date(ts * 1000);
  return Number.isFinite(ts) && Number.isFinite(date.getTime()) ? catalogDate.format(date) : "—";
}

function putFields(list, fields) {
  const nodes = fields.flatMap(([label, value]) => {
    const dt = document.createElement("dt");
    const dd = document.createElement("dd");
    dt.textContent = label;
    dd.textContent = value ?? "—";
    return [dt, dd];
  });
  list.replaceChildren(...nodes);
}

const catalogPage = (() => {
  const view = { module: "activities", query: "", offset: 0, limit: 40, revision: 0 };
  const schemas = {
    activities: ["名称", "活动 ID", "类型", "阶段", "开始", "结束", "领奖截止"],
    pools: ["名称", "寻访 ID", "规则", "阶段", "开始", "结束", "图片资源", "抽取规则"],
    items: ["名称", "物品 ID", "类型"],
  };

  function catalogPhase(row, now) {
    if (row.startsAt > now) return "未开始";
    if (row.endsAt != null && (row.endsAt < now || (row.endsAt === now && !row.poolData))) return row.rewardsUntil > now ? "领奖期" : "已结束";
    return row.startsAt != null && row.endsAt != null ? "进行中" : "—";
  }

  function poolRuleLabel(pool) {
    if (!pool) return "—";
    if (pool.resolution === "prts-derived") return "本地历史规则推导";
    return pool.nativeDetailStatus === "validated" ? "原包详情已验证" : "缺少完整规则";
  }

  function catalogRow(module, item, now) {
    const values = [item.name || "—", item.id, item.kind || "—"];
    if (module !== "items") values.push(catalogPhase(item, now), catalogTime(item.startsAt), catalogTime(item.endsAt));
    if (module === "activities") values.push(catalogTime(item.rewardsUntil));
    if (module === "pools") {
      const pool = item.poolData;
      const images = [...(pool?.carousels || []).map(row => row.spriteId), ...(pool?.bundles || [])];
      values.push(images.join(" · ") || "无已关联图片", poolRuleLabel(pool));
    }
    return tableRow(...values.map((value, i) => cell(value, i === 1 ? "mono" : "")));
  }

  function showLoading(module) {
    const headings = schemas[module].map((label) => {
      const th = document.createElement("th");
      th.scope = "col";
      th.textContent = label;
      return th;
    });
    $("catalogColumns").replaceChildren(...headings);
    renderRows("catalogRows", [], "正在读取…");
    $("catalogPrev").disabled = $("catalogNext").disabled = true;
    setText("catalogMeta", "");
  }

  function render(data, module, offset, limit) {
    const rows = data.entries.map((item) => catalogRow(module, item, data.serverTime));
    renderRows("catalogRows", rows, data.contentHash ? "没有符合条件的记录" : "服务端未加载内容包");
    const range = rows.length ? (offset + 1) + "–" + (offset + rows.length) + " / " + data.total : "0 条";
    setText("catalogMeta", range + (data.imageIndex?.resourceVersion ? " · 资源 " + data.imageIndex.resourceVersion : "") + (data.contentHash ? " · 内容包 " + data.contentHash : ""));
    $("catalogPrev").disabled = offset === 0;
    $("catalogNext").disabled = offset + limit >= data.total;
  }

  async function load() {
    const revision = ++view.revision;
    const {module, query, offset, limit} = view;
    showLoading(module);
    try {
      const params = new URLSearchParams({q: query, offset, limit});
      const data = await request("/catalog/" + module + "?" + params);
      if (revision !== view.revision) return;
      render(data, module, offset, limit);
    } catch (error) {
      if (revision !== view.revision || error.name === "AbortError") return;
      if (error.auth) handle(error);
      else renderRows("catalogRows", [], error.message);
    }
  }

  function reset() {
    view.revision++;
    view.module = "activities";
    view.offset = 0;
    view.query = "";
    $("catalogSearch").reset();
    for (const button of document.querySelectorAll("[data-catalog]")) {
      button.setAttribute("aria-pressed", String(button.dataset.catalog === view.module));
    }
    $("catalogRows").replaceChildren();
    $("catalogMeta").replaceChildren();
  }

  function bind() {
    for (const button of document.querySelectorAll("[data-catalog]")) {
      button.addEventListener("click", () => {
        if (view.module === button.dataset.catalog) return;
        view.module = button.dataset.catalog;
        view.offset = 0;
        for (const peer of document.querySelectorAll("[data-catalog]")) {
          peer.setAttribute("aria-pressed", String(peer === button));
        }
        load();
      });
    }
    $("catalogSearch").addEventListener("submit", (event) => {
      event.preventDefault();
      view.query = $("catalogQuery").value.trim();
      view.offset = 0;
      load();
    });
    $("catalogPrev").addEventListener("click", () => {
      view.offset = Math.max(0, view.offset - view.limit);
      load();
    });
    $("catalogNext").addEventListener("click", () => {
      view.offset += view.limit;
      load();
    });
  }

  return { bind, load, reset };
})();

const bridgePanel = (() => {
  let revisionId = 0;
  const bridgeCapabilities = [
    ["luaPlugins", "Lua 插件"], ["touchOverlay", "触屏浮层"],
    ["keyboardShortcuts", "键盘快捷键"], ["maaOnlineImport", "MAA 在线导入"],
  ];
  const bridgeDate = new Intl.DateTimeFormat("zh-CN", {dateStyle: "medium", timeStyle: "medium"});

  function bridgeSampleFields(ms, readAt) {
    if (ms == null) return [["采样时间", "未记录，时效未知"]];
    if (!Number.isSafeInteger(ms) || ms <= 0 || !Number.isFinite(new Date(ms).getTime())) {
      return [["采样时间", "时间无效，时效未知"]];
    }
    return [
      ["采样时间", bridgeDate.format(ms)],
      ["读取时距采样", ms > readAt ? "采样晚于读取，请核对时钟" : formatUptime((readAt - ms) / 1000)],
    ];
  }

  const count = (n) => Number.isSafeInteger(n) && n >= 0;
  const platformName = (os) => ["windows", "android", "linux", "macos"].includes(os) ? os : "未知";

  function infoSnapshot(data, sample, version) {
    const caps = data.capabilities;
    if (typeof data.domainReady === "boolean" && count(data.apiCount) &&
        count(data.requests) && count(data.uptimeMs) && typeof caps?.platform === "string") {
      const platform = platformName(caps.platform);
      const arch = ["x86", "x86_64", "aarch64", "arm"].includes(caps.architecture) ? caps.architecture : "未知";
      const features = bridgeCapabilities.map(([key]) => typeof caps[key] === "boolean" ? caps[key] : null);
      return {kind: "info", source: "桥运行状态 · info", platform, features, version, fields: [
        ["平台 / 架构", platform + " / " + arch], ["桥包版本", version ?? "未知"], ...sample,
        ["运行域", data.domainReady ? "已就绪" : "未就绪"], ["API 数量", data.apiCount],
        ...bridgeCapabilities.map(([, label], i) => [label, features[i] === null ? "未知" : features[i] ? "支持" : "不支持"]),
        ["累计请求", data.requests], ["运行时间", formatUptime(data.uptimeMs / 1000)],
      ]};
    }
    return null;
  }

  function pluginsSnapshot(data, sample, version) {
    if (Array.isArray(data.plugins) && data.count === data.plugins.length && count(data.eventCapacity) &&
        data.plugins.every((p) => typeof p?.name === "string" && ["builtin", "dynamic"].includes(p.kind))) {
      const builtin = data.plugins.filter((p) => p.kind === "builtin").length;
      const platform = platformName(data.platform);
      return {kind: "plugins", source: "已加载插件 · plugins", platform, version, fields: [
        ["平台", platform], ["桥包版本", version ?? "未知"], ...sample,
        ["已加载", data.count],
        ["内置 / 动态", builtin + " / " + (data.count - builtin)], ["事件容量", data.eventCapacity],
      ]};
    }
    return null;
  }

  function desktopSnapshot(data, sample) {
    const states = {clean: "原版客户端", registered: "已校验", unverified: "校验未通过"};
    const configured = data.configuredPlugins;
    if (data.found === true && typeof data.running === "boolean" &&
        typeof data.bridgeStatus === "string" && Object.hasOwn(states, data.bridgeStatus) &&
        (configured === null || (Array.isArray(configured) && configured.every((p) => typeof p?.id === "string")))) {
      const clientVersion = typeof data.version === "string" && /^\d{1,3}\.\d{1,3}\.\d{1,5}$/.test(data.version);
      return {kind: "desktop", source: "桌面检测 · client-inspect", fields: [
        ["桥安装", states[data.bridgeStatus]], ["客户端版本", clientVersion ? data.version : "未识别"],
        ...sample, ["客户端进程", data.running ? "运行中" : "未运行"],
        ["插件配置项", configured?.length ?? "未读取"],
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
      if (new Set(versions).size > 1) hints.push("桥包版本不一致，请核对各份快照的版本。");
      else if (versions.length === reports.length) hints.push("桥包版本号相同，仍无法确认来自同一构建或同一次运行。");
      if (versions.length < reports.length) hints.push("有快照缺少有效桥包版本号，无法核对全部版本。");
      const plugins = reports.find((s) => s.kind === "plugins");
      if (plugins && plugins.platform !== "未知" && infos.every((s) => s.platform !== "未知" && s.platform !== plugins.platform)) {
        hints.push("plugins 与 info 所报平台不同，请分开解读。");
      }
    }
    if (reports.length && reports.length < snapshots.length) {
      hints.push("桌面检测中的 Windows 客户端版本不参与桥包版本对照。配置项数不能代替已加载插件数。");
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
          differences.push(label + (windows.features[i] ? "仅 Windows 报告支持" : "仅 Android 报告支持"));
        }
      });
      if (!compared) hints.push("两份 info 缺少可对照的能力声明。");
      else hints.push("两份 info 有 " + compared + " 项能力可对照，" + (differences.join("，") || "所报支持情况相同") + "。");
    }
    return hints;
  }

  function reset() {
    revisionId++;
    $("bridgeFiles").value = "";
    $("bridgeSnapshots").replaceChildren();
    $("bridgeHints").hidden = true;
    $("bridgeHints").replaceChildren();
    $("bridgeClear").hidden = true;
    setText("bridgeStatus", "");
  }

  function render(snapshots, readAt) {
    if (snapshots.includes(null)) {
      setText("bridgeStatus", "无法识别快照，请选择成功返回的 info、plugins 或 client-inspect JSON。");
      return;
    }
    const infos = snapshots.filter((s) => s.kind === "info");
    if (infos.length > 1 && (infos.length !== 2 || !infos.some((s) => s.platform === "windows") ||
        !infos.some((s) => s.platform === "android"))) {
      setText("bridgeStatus", "同时查看两份 info 时，请分别选择 Windows 和 Android 的快照。");
      return;
    }
    if (["plugins", "desktop"].some((kind) => snapshots.filter((s) => s.kind === kind).length > 1)) {
      setText("bridgeStatus", "plugins 和 client-inspect 各限一份快照。");
      return;
    }
    const hints = bridgeComparison(snapshots, infos);
    $("bridgeHints").replaceChildren(...hints.map((hint) => {
      const item = document.createElement("li");
      item.textContent = hint;
      return item;
    }));
    $("bridgeHints").hidden = !hints.length;
    const ordered = [...infos, ...snapshots.filter((s) => s.kind !== "info")];
    $("bridgeSnapshots").replaceChildren(...ordered.map(({source, fields}) => {
      const list = document.createElement("dl");
      list.className = "module-fields";
      putFields(list, [["快照来源", source], ...fields]);
      return list;
    }));
    setText("bridgeStatus", bridgeDate.format(readAt) + " 读取 " + snapshots.length + " 份独立快照，时间按浏览器本地时区显示。");
  }

  async function read() {
    const files = Array.from($("bridgeFiles").files);
    if (!files.length) return;
    reset();
    if (files.length > 4 || files.some((file) => file.size > 1024 * 1024)) {
      setText("bridgeStatus", "一次最多选择 4 份快照，每份不超过 1 MiB。");
      return;
    }
    const revision = revisionId;
    $("bridgeClear").hidden = false;
    setText("bridgeStatus", "正在读取快照…");
    try {
      const readAt = Date.now();
      const snapshots = await Promise.all(files.map(async (file) => bridgeSnapshot(JSON.parse(await file.text()), readAt)));
      if (revision !== revisionId) return;
      render(snapshots, readAt);
    } catch {
      if (revision === revisionId) setText("bridgeStatus", "读取失败，请检查文件是否为有效的 UTF-8 JSON。");
    }
  }

  function bind() {
    $("bridgeChoose").addEventListener("click", () => $("bridgeFiles").click());
    $("bridgeFiles").addEventListener("change", read);
    $("bridgeClear").addEventListener("click", reset);
  }

  return { bind, reset };
})();

const systemPage = (() => {
  let revisionId = 0;

  async function load() {
    const revision = ++revisionId;
    $("systemRefresh").disabled = true;
    setText("systemStatus", "正在读取…");
    try {
      const [cfg, stats] = await Promise.all([request("/config"), request("/metrics")]);
      if (revision !== revisionId) return;
      putFields($("systemConfig"), [
        ["监听地址", cfg.listen], ["管理模式", cfg.readonly ? "只读" : "可写"],
        ["会话有效期", cfg.sessionTtlSec + " 秒"], ["公开健康检查", cfg.healthPublic ? "开启" : "关闭"],
      ]);
      putFields($("systemMetrics"), [
        ["运行时间", formatUptime(stats.uptimeSec)], ["分片数", stats.shardCount],
        ["分片记录玩家数", stats.players],
      ]);
      setText("systemStatus", "更新于 " + timeFormat.format(new Date()));
    } catch (error) {
      if (revision !== revisionId || error.name === "AbortError") return;
      if (error.auth) handle(error);
      else setText("systemStatus", error.message);
    } finally {
      if (revision === revisionId) $("systemRefresh").disabled = false;
    }
  }

  function reset() {
    revisionId++;
    for (const id of ["systemConfig", "systemMetrics", "systemStatus"]) $(id).replaceChildren();
    $("systemRefresh").disabled = false;
  }

  function bind() {
    $("systemRefresh").addEventListener("click", load);
  }

  return { bind, load, reset };
})();
