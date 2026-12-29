import { t } from "./i18n.js";
import { get, latestRead } from "./api.js";
import { createBridgePanel } from "./bridge.js";
import {
  $, cell, formatDateTime, formatUptime, node, numberFormat, onSubmit, pager, putFields,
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
    activities: [t("名称"), t("活动 ID"), t("类型"), t("阶段"), t("开始"), t("结束"), t("领奖截止")],
    pools: [t("名称"), t("寻访 ID"), t("规则"), t("阶段"), t("开始"), t("结束"), t("图片资源"), t("抽取规则")],
    items: [t("名称"), t("物品 ID"), t("类型")],
  };

  function catalogPhase(row, now) {
    if (row.startsAt > now) return t("未开始");
    if (row.endsAt != null && (row.endsAt < now || (row.endsAt === now && !row.poolData))) return row.rewardsUntil > now ? t("领奖期") : t("已结束");
    return row.startsAt != null && row.endsAt != null ? t("进行中") : "—";
  }

  function poolRuleLabel(pool) {
    if (!pool) return "—";
    if (pool.resolution === "prts-derived") return t("本地历史规则推导");
    return pool.nativeDetailStatus === "validated" ? t("原包详情已验证") : t("缺少完整规则");
  }

  function catalogRow(module, item, now) {
    const values = [item.name || "—", item.id, item.kind || "—"];
    if (module !== "items") values.push(catalogPhase(item, now), formatDateTime(item.startsAt), formatDateTime(item.endsAt));
    if (module === "activities") values.push(formatDateTime(item.rewardsUntil));
    if (module === "pools") {
      const pool = item.poolData;
      const images = [...(pool?.carousels || []).map(row => row.spriteId), ...(pool?.bundles || [])];
      values.push(images.join(" · ") || t("无已关联图片"), poolRuleLabel(pool));
    }
    return tableRow(...values.map((value, i) => cell(value, i === 1 ? "mono" : "")));
  }

  function showLoading(module) {
    const headings = schemas[module].map((label) => {
      const th = node("th", label);
      th.scope = "col";
      return th;
    });
    $("catalogColumns").replaceChildren(...headings);
    renderRows("catalogRows", [], t("正在读取…"));
    pages.disable();
    setText("catalogMeta", "");
  }

  function render(data) {
    const {offset} = pages;
    const rows = data.entries.map((item) => catalogRow(category, item, data.serverTime));
    renderRows("catalogRows", rows, data.contentHash ? t("没有符合条件的记录") : t("服务端未加载内容包"));
    const range = rows.length ? numberFormat.format(offset + 1) + "–" + numberFormat.format(offset + rows.length) + " / " + numberFormat.format(data.total) : t("0 条");
    const meta = [range];
    if (data.imageIndex?.resourceVersion) meta.push(t("资源 {version}", {version: data.imageIndex.resourceVersion}));
    if (data.contentHash) meta.push(t("内容包 {hash}", {hash: data.contentHash}));
    setText("catalogMeta", meta.join(" · "));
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
      [t("监听地址"), cfg.listen], [t("管理模式"), cfg.readonly ? t("只读") : t("可写")],
      [t("会话有效期"), t("{seconds} 秒", {seconds: numberFormat.format(cfg.sessionTtlSec)})], [t("公开健康检查"), cfg.healthPublic ? t("开启") : t("关闭")],
    ]);
    putFields($("systemMetrics"), [
      [t("运行时间"), formatUptime(stats.uptimeSec)], [t("分片数"), numberFormat.format(stats.shardCount)],
      [t("分片记录玩家数"), numberFormat.format(stats.players)],
    ]);
    setText("systemStatus", t("更新于 {time}", {time: timeFormat.format(new Date())}));
  }

  function load() {
    $("systemRefresh").disabled = true;
    setText("systemStatus", t("正在读取…"));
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
