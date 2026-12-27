import { get, latestRead } from "./api.js";
import { createBridgePanel } from "./bridge.js";
import {
  $, cell, formatDateTime, formatUptime, onSubmit, pager, putFields,
  renderRows, setText, tableRow, timeFormat,
} from "./ui.js";

export function createCatalogPage() {
  const categories = document.querySelectorAll("[data-catalog]");
  const pages = pager("catalog", load);
  const catalog = latestRead();
  const limit = 40;
  let category = "activities";
  let query = "";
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
    if (module !== "items") values.push(catalogPhase(item, now), formatDateTime(item.startsAt), formatDateTime(item.endsAt));
    if (module === "activities") values.push(formatDateTime(item.rewardsUntil));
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
    pages.disable();
    setText("catalogMeta", "");
  }

  function render(data) {
    const {offset} = pages;
    const rows = data.entries.map((item) => catalogRow(category, item, data.serverTime));
    renderRows("catalogRows", rows, data.contentHash ? "没有符合条件的记录" : "服务端未加载内容包");
    const range = rows.length ? (offset + 1) + "–" + (offset + rows.length) + " / " + data.total : "0 条";
    setText("catalogMeta", range + (data.imageIndex?.resourceVersion ? " · 资源 " + data.imageIndex.resourceVersion : "") + (data.contentHash ? " · 内容包 " + data.contentHash : ""));
    pages.update(data.total, limit);
  }

  function load() {
    showLoading(category);
    const params = new URLSearchParams({q: query, offset: pages.offset, limit});
    return catalog.run(() => get("/catalog/" + category + "?" + params), render,
      message => renderRows("catalogRows", [], message));
  }

  function selectCategory(name) {
    category = name;
    pages.reset();
    for (const button of categories) {
      button.setAttribute("aria-pressed", String(button.dataset.catalog === category));
    }
  }

  function reset() {
    catalog.invalidate();
    selectCategory("activities");
    query = "";
    $("catalogSearch").reset();
    $("catalogRows").replaceChildren();
    $("catalogMeta").replaceChildren();
  }

  for (const button of categories) {
    button.addEventListener("click", () => {
      if (category === button.dataset.catalog) return;
      selectCategory(button.dataset.catalog);
      load();
    });
  }
  onSubmit("catalogSearch", () => {
    query = $("catalogQuery").value.trim();
    pages.reset();
    load();
  });

  return {reset, setActive(active) { active ? load() : catalog.invalidate(); }};
}

export function createSystemPage() {
  const bridge = createBridgePanel();
  const system = latestRead();

  function render([cfg, stats]) {
    putFields($("systemConfig"), [
      ["监听地址", cfg.listen], ["管理模式", cfg.readonly ? "只读" : "可写"],
      ["会话有效期", cfg.sessionTtlSec + " 秒"], ["公开健康检查", cfg.healthPublic ? "开启" : "关闭"],
    ]);
    putFields($("systemMetrics"), [
      ["运行时间", formatUptime(stats.uptimeSec)], ["分片数", stats.shardCount],
      ["分片记录玩家数", stats.players],
    ]);
    setText("systemStatus", "更新于 " + timeFormat.format(new Date()));
  }

  function load() {
    $("systemRefresh").disabled = true;
    setText("systemStatus", "正在读取…");
    return system.run(
      () => Promise.all([get("/config"), get("/metrics")]),
      render,
      message => setText("systemStatus", message),
      () => { $("systemRefresh").disabled = false; },
    );
  }

  function reset() {
    system.invalidate();
    bridge.reset();
    for (const id of ["systemConfig", "systemMetrics", "systemStatus"]) $(id).replaceChildren();
    $("systemRefresh").disabled = false;
  }

  $("systemRefresh").addEventListener("click", load);
  return {reset, setActive(active) { active ? load() : system.invalidate(); }};
}
