"use strict";

const catalogView = { module: "activities", query: "", offset: 0, limit: 40, revision: 0 };
let systemRevision = 0;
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

function putFields(id, fields) {
  const nodes = fields.flatMap(([label, value]) => {
    const dt = document.createElement("dt");
    const dd = document.createElement("dd");
    dt.textContent = label;
    dd.textContent = value ?? "—";
    return [dt, dd];
  });
  $(id).replaceChildren(...nodes);
}

async function loadSystem() {
  const revision = ++systemRevision;
  $("systemRefresh").disabled = true;
  setText("systemStatus", "正在读取…");
  try {
    const [cfg, stats] = await Promise.all([request("/config"), request("/metrics")]);
    if (revision !== systemRevision) return;
    putFields("systemConfig", [
      ["监听地址", cfg.listen], ["管理模式", cfg.readonly ? "只读" : "可写"],
      ["会话有效期", cfg.sessionTtlSec + " 秒"], ["公开健康检查", cfg.healthPublic ? "开启" : "关闭"],
    ]);
    putFields("systemMetrics", [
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
}
