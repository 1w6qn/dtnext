"use strict";

const catalogView = { module: "activities", query: "", offset: 0, limit: 40, revision: 0 };
let systemRevision = 0;
let bridgeRevision = 0;
const catalogDate = new Intl.DateTimeFormat("zh-CN", {dateStyle: "short", timeStyle: "short"});
const catalogSchemas = {
  activities: ["名称", "活动 ID", "类型", "阶段", "开始", "结束", "领奖截止"],
  pools: ["名称", "寻访 ID", "规则", "阶段", "开始", "结束"],
  items: ["名称", "物品 ID", "类型"],
};

function catalogTime(ts) {
  const date = new Date(ts * 1000);
  return Number.isFinite(ts) && Number.isFinite(date.getTime()) ? catalogDate.format(date) : "—";
}

function catalogPhase(row, now) {
  if (row.startsAt > now) return "未开始";
  if (row.endsAt != null && row.endsAt <= now) return row.rewardsUntil > now ? "领奖期" : "已结束";
  return row.startsAt != null && row.endsAt != null ? "进行中" : "—";
}

async function loadCatalog() {
  const revision = ++catalogView.revision;
  const {module, query, offset, limit} = catalogView;
  const headings = catalogSchemas[module].map((label) => {
    const th = document.createElement("th");
    th.scope = "col";
    th.textContent = label;
    return th;
  });
  $("catalogColumns").replaceChildren(...headings);
  $("catalogRows").replaceChildren(rowMessage(headings.length, "正在读取…"));
  $("catalogPrev").disabled = $("catalogNext").disabled = true;
  setText("catalogMeta", "");
  try {
    const params = new URLSearchParams({q: query, offset, limit});
    const data = await request("/catalog/" + module + "?" + params);
    if (revision !== catalogView.revision) return;
    const rows = data.entries.map((item) => {
      const values = [item.name || "—", item.id, item.kind || "—"];
      if (module !== "items") values.push(catalogPhase(item, data.serverTime), catalogTime(item.startsAt), catalogTime(item.endsAt));
      if (module === "activities") values.push(catalogTime(item.rewardsUntil));
      const row = document.createElement("tr");
      row.append(...values.map((value, i) => cell(value, i === 1 ? "mono" : "")));
      return row;
    });
    $("catalogRows").replaceChildren(...(rows.length ? rows : [
      rowMessage(headings.length, data.contentHash ? "没有符合条件的记录" : "服务端未加载内容包"),
    ]));
    const range = rows.length ? (offset + 1) + "–" + (offset + rows.length) + " / " + data.total : "0 条";
    setText("catalogMeta", range + (data.contentHash ? " · 内容包 " + data.contentHash : ""));
    $("catalogPrev").disabled = offset === 0;
    $("catalogNext").disabled = offset + limit >= data.total;
  } catch (error) {
    if (revision !== catalogView.revision || error.name === "AbortError") return;
    if (error.auth) handle(error);
    else $("catalogRows").replaceChildren(rowMessage(headings.length, error.message));
  }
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

function bridgeSnapshot(json) {
  const data = json?.ok === true ? json.data : json;
  if (!data || typeof data !== "object" || json.ok === false) return null;
  const count = (n) => Number.isSafeInteger(n) && n >= 0;
  const caps = data.capabilities;
  if (typeof data.domainReady === "boolean" && count(data.apiCount) &&
      count(data.requests) && count(data.uptimeMs) && typeof caps?.platform === "string") {
    const platform = ["windows", "android", "linux", "macos"].includes(caps.platform) ? caps.platform : "未知";
    const arch = ["x86", "x86_64", "aarch64", "arm"].includes(caps.architecture) ? caps.architecture : "未知";
    const available = (flag) => typeof flag === "boolean" ? (flag ? "支持" : "不支持") : "未知";
    return {source: "桥运行状态 · info", fields: [
      ["平台 / 架构", platform + " / " + arch],
      ["运行域", data.domainReady ? "已就绪" : "未就绪"], ["API 数量", data.apiCount],
      ["Lua 插件", available(caps.luaPlugins)], ["触屏输入", available(caps.touchOverlay)],
      ["键盘快捷键", available(caps.keyboardShortcuts)], ["MAA 在线导入", available(caps.maaOnlineImport)],
      ["累计请求", data.requests], ["运行时间", formatUptime(data.uptimeMs / 1000)],
    ]};
  }
  if (Array.isArray(data.plugins) && data.count === data.plugins.length && count(data.eventCapacity) &&
      data.plugins.every((p) => typeof p?.name === "string" && ["builtin", "dynamic"].includes(p.kind))) {
    const builtin = data.plugins.filter((p) => p.kind === "builtin").length;
    return {source: "已加载插件 · plugins", fields: [
      ["已加载", data.count],
      ["内置 / 动态", builtin + " / " + (data.count - builtin)], ["事件容量", data.eventCapacity],
    ]};
  }
  const states = {clean: "原版客户端", registered: "已校验", unverified: "校验未通过"};
  const configured = data.configuredPlugins;
  if (data.found === true && typeof data.running === "boolean" &&
      typeof data.bridgeStatus === "string" && Object.hasOwn(states, data.bridgeStatus) &&
      (configured === null || (Array.isArray(configured) && configured.every((p) => typeof p?.id === "string")))) {
    const version = typeof data.version === "string" && /^\d{1,3}\.\d{1,3}\.\d{1,5}$/.test(data.version);
    return {source: "桌面检测 · client-inspect", fields: [
      ["桥安装", states[data.bridgeStatus]],
      ["客户端版本", version ? data.version : "未识别"], ["客户端进程", data.running ? "运行中" : "未运行"],
      ["插件配置项", configured?.length ?? "未读取"],
    ]};
  }
  return null;
}

function clearBridgeSnapshots() {
  bridgeRevision++;
  $("bridgeFiles").value = "";
  $("bridgeSnapshots").replaceChildren();
  $("bridgeClear").hidden = true;
  setText("bridgeStatus", "");
}

async function readBridgeSnapshots() {
  const files = Array.from($("bridgeFiles").files);
  if (!files.length) return;
  clearBridgeSnapshots();
  if (files.length > 3 || files.some((file) => file.size > 1024 * 1024)) {
    setText("bridgeStatus", "一次最多选择 3 份快照，每份不超过 1 MiB。");
    return;
  }
  const revision = bridgeRevision;
  $("bridgeClear").hidden = false;
  setText("bridgeStatus", "正在读取快照…");
  try {
    const snapshots = await Promise.all(files.map(async (file) => bridgeSnapshot(JSON.parse(await file.text()))));
    if (revision !== bridgeRevision) return;
    if (snapshots.includes(null)) {
      setText("bridgeStatus", "无法识别快照，请选择成功返回的 info、plugins 或 client-inspect JSON。");
      return;
    }
    if (new Set(snapshots.map(({source}) => source)).size !== snapshots.length) {
      setText("bridgeStatus", "请为每种来源只选择一份快照。");
      return;
    }
    $("bridgeSnapshots").replaceChildren(...snapshots.map(({source, fields}) => {
      const list = document.createElement("dl");
      list.className = "module-fields";
      putFields(list, [["快照来源", source], ...fields]);
      return list;
    }));
    setText("bridgeStatus", "已读取 " + files.length + " 份独立快照。刷新服务诊断不会更新快照。");
  } catch {
    if (revision === bridgeRevision) setText("bridgeStatus", "读取失败，请检查文件是否为有效的 UTF-8 JSON。");
  }
}

async function loadSystem() {
  const revision = ++systemRevision;
  $("systemRefresh").disabled = true;
  setText("systemStatus", "正在读取…");
  try {
    const [cfg, stats] = await Promise.all([request("/config"), request("/metrics")]);
    if (revision !== systemRevision) return;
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
    if (revision !== systemRevision || error.name === "AbortError") return;
    if (error.auth) handle(error);
    else setText("systemStatus", error.message);
  } finally {
    if (revision === systemRevision) $("systemRefresh").disabled = false;
  }
}

function resetModules() {
  catalogView.revision++;
  systemRevision++;
  clearBridgeSnapshots();
  catalogView.module = "activities";
  catalogView.offset = 0;
  catalogView.query = "";
  $("catalogSearch").reset();
  for (const button of document.querySelectorAll("[data-catalog]")) {
    button.setAttribute("aria-pressed", String(button.dataset.catalog === catalogView.module));
  }
  for (const id of ["catalogRows", "catalogMeta", "systemConfig", "systemMetrics", "systemStatus"]) $(id).replaceChildren();
  $("systemRefresh").disabled = false;
}

function bindModules() {
  for (const button of document.querySelectorAll("[data-catalog]")) {
    button.addEventListener("click", () => {
      if (catalogView.module === button.dataset.catalog) return;
      catalogView.module = button.dataset.catalog;
      catalogView.offset = 0;
      for (const peer of document.querySelectorAll("[data-catalog]")) {
        peer.setAttribute("aria-pressed", String(peer === button));
      }
      loadCatalog();
    });
  }
  $("catalogSearch").addEventListener("submit", (event) => {
    event.preventDefault();
    catalogView.query = $("catalogQuery").value.trim();
    catalogView.offset = 0;
    loadCatalog();
  });
  $("catalogPrev").addEventListener("click", () => {
    catalogView.offset = Math.max(0, catalogView.offset - catalogView.limit);
    loadCatalog();
  });
  $("catalogNext").addEventListener("click", () => {
    catalogView.offset += catalogView.limit;
    loadCatalog();
  });
  $("systemRefresh").addEventListener("click", loadSystem);
  $("bridgeChoose").addEventListener("click", () => $("bridgeFiles").click());
  $("bridgeFiles").addEventListener("change", readBridgeSnapshots);
  $("bridgeClear").addEventListener("click", clearBridgeSnapshots);
}
