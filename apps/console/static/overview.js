import { t } from "./i18n.js";
import { get, latestRead } from "./api.js";
import {
  $, setText, numberFormat, timeFormat, formatUptime, formatBytes, toast,
  renderRows, tableRow, cell, badgeCell,
} from "./ui.js";

function setHealth(text, status = "") {
  setText("healthText", text);
  $("healthDot").className = "dot " + status;
}

function renderResources(resources) {
  setText("resourceContent", resources?.contentHash ?? t("未加载"));
  setText("resourceRelease", resources?.packageRelease?.releaseId ?? (resources ? t("独立内容包") : "—"));
  const policy = resources?.gameplay?.battlePolicy;
  setText("resourceBattlePolicy", !policy ? "—" : policy.valid
    ? t("当前原包") : t("当前原包缺少完整结算规则"));
  const resource = resources?.gameplay?.newcomerResources;
  setText("resourceNewcomerRules", resource
    ? t("{stage} · {days} 天", {stage: resource.unlockStage, days: numberFormat.format(resource.days)})
    : t("未知或未配置"));
  const continuous = resources?.gameplay?.continuousBattle;
  setText("resourceContinuousRules", continuous?.bounds
    ? t("{min}～{max} 场", continuous.bounds)
    : continuous?.source === "invalid" ? t("配置无效") : continuous ? t("关闭") : "—");
  const credit = resources?.gameplay?.creditCarryover;
  setText("resourceCreditLimit", !credit ? "—" : credit.enforced
    ? t("{limit}（已知跨日时结转，同日可超）", {limit: numberFormat.format(credit.tableLimit)})
    : t("{limit}（表值，未执行扣减）", {limit: numberFormat.format(credit.tableLimit)}));
}

function renderApRegeneration(rule) {
  const seconds = rule?.secondsPerPoint;
  const defaultRate = rule?.source === "content" && Number.isSafeInteger(seconds) && seconds > 0
    ? t("{seconds} 秒/点（内容包）", {seconds: numberFormat.format(seconds)})
    : rule?.source === "missing" ? t("不可用（未加载内容包）") : t("不可用（本期缺少理智恢复周期）");
  setText("resourceApRegeneration", defaultRate);
}

function renderShards(shards) {
  const rows = shards.map((shard) => tableRow(
    cell(shard.id, "mono"), cell(numberFormat.format(shard.players), "number"),
    badgeCell(shard.storeOk ? t("正常") : t("降级"), shard.storeOk ? "ok" : "warn"),
    cell(formatBytes(shard.walBytes), "mono number"),
  ));
  renderRows("shardRows", rows, t("暂无分片"));
}

export function createOverview(setReadonly) {
  let timer;
  const overviewRead = latestRead();

  function renderOverview(overview) {
    setText("cardPlayers", numberFormat.format(overview.players));
    setText("cardShards", numberFormat.format(overview.shardCount));
    setText("cardSessions", numberFormat.format(overview.sessions));
    setText("cardVersion", overview.version);
    setText("cardStore", overview.storeDegraded ? t("降级") : t("正常"));
    $("cardStore").className = overview.storeDegraded ? "warn" : "ok";
    setText("uptime", formatUptime(overview.uptimeSec));
    setText("readonlyText", overview.readonly ? t("只读") : t("可写"));
    renderResources(overview.resources);
    renderApRegeneration(overview.apRegeneration);
    setReadonly(overview.readonly);
    setText("shardCount", t("共 {count} 个分片", {count: numberFormat.format(overview.shardCount)}));
    setHealth(overview.storeDegraded ? t("存储降级") : t("存储正常"), overview.storeDegraded ? "err" : "ok");
    setText("overviewUpdated", t("更新于 {time} · 每 10 秒刷新", {time: timeFormat.format(Date.now())}));
    renderShards(overview.shards);
  }

  function refresh(manual = false) {
    if (overviewRead.pending) return;
    const button = $("refreshBtn");
    if (manual) button.disabled = true;
    return overviewRead.run(() => get("/overview"), renderOverview, (message) => {
      setHealth(t("连接异常"), "err");
      if (manual) toast(message, true);
    }, () => { button.disabled = false; });
  }

  function start(snapshot) {
    if (snapshot) renderOverview(snapshot);
    else refresh();
    timer = setInterval(() => {
      if (!document.hidden) refresh();
    }, 10000);
  }

  function reset() {
    clearInterval(timer);
    overviewRead.invalidate();
    $("refreshBtn").disabled = false;
    for (const field of $("overview").querySelectorAll(".metric strong, .runtime-meta dd, #uptime")) {
      field.textContent = "—";
    }
    $("cardStore").className = "";
    setHealth(t("连接中"));
    setText("shardCount", "");
    setText("overviewUpdated", t("每 10 秒自动刷新"));
    renderRows("shardRows", [], t("正在读取分片…"));
  }

  $("refreshBtn").addEventListener("click", () => refresh(true));
  return {start, reset};
}
