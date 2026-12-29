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
  setText("resourceContent", resources?.contentHash ?? "未加载");
  setText("resourceRelease", resources?.packageRelease?.releaseId ?? (resources ? "独立内容包" : "—"));
  const policy = resources?.gameplay?.battlePolicy;
  setText("resourceBattlePolicy", !policy ? "—" : policy.valid
    ? "当前原包" : "当前原包缺少完整结算规则");
  const resource = resources?.gameplay?.newcomerResources;
  setText("resourceNewcomerRules", resource ? resource.unlockStage + " · " + resource.days + " 天" : "未知或未配置");
  const continuous = resources?.gameplay?.continuousBattle;
  setText("resourceContinuousRules", continuous?.bounds
    ? continuous.bounds.min + "～" + continuous.bounds.max + " 场"
    : continuous?.source === "invalid" ? "配置无效" : continuous ? "关闭" : "—");
  const credit = resources?.gameplay?.creditCarryover;
  setText("resourceCreditLimit", credit ? credit.tableLimit + (credit.enforced
    ? "（已知跨日时结转，同日可超）" : "（表值，未执行扣减）") : "—");
}

function renderApRegeneration(rule) {
  const seconds = rule?.secondsPerPoint;
  const defaultRate = rule?.source === "content" && Number.isSafeInteger(seconds) && seconds > 0
    ? seconds + " 秒/点（内容包）"
    : rule?.source === "missing" ? "不可用（未加载内容包）" : "不可用（本期缺少理智恢复周期）";
  setText("resourceApRegeneration", defaultRate);
}

function renderShards(shards) {
  const rows = shards.map((shard) => tableRow(
    cell(shard.id, "mono"), cell(numberFormat.format(shard.players), "number"),
    badgeCell(shard.storeOk ? "正常" : "降级", shard.storeOk ? "ok" : "warn"),
    cell(formatBytes(shard.walBytes), "mono number"),
  ));
  renderRows("shardRows", rows, "暂无分片");
}

export function createOverview(setReadonly) {
  let timer;
  const overviewRead = latestRead();

  function renderOverview(overview) {
    setText("cardPlayers", numberFormat.format(overview.players));
    setText("cardShards", numberFormat.format(overview.shardCount));
    setText("cardSessions", numberFormat.format(overview.sessions));
    setText("cardVersion", overview.version);
    setText("cardStore", overview.storeDegraded ? "降级" : "正常");
    $("cardStore").className = overview.storeDegraded ? "warn" : "ok";
    setText("uptime", formatUptime(overview.uptimeSec));
    setText("readonlyText", overview.readonly ? "只读" : "可写");
    renderResources(overview.resources);
    renderApRegeneration(overview.apRegeneration);
    setReadonly(overview.readonly);
    setText("shardCount", "共 " + numberFormat.format(overview.shardCount) + " 个分片");
    setHealth(overview.storeDegraded ? "存储降级" : "存储正常", overview.storeDegraded ? "err" : "ok");
    setText("overviewUpdated", "更新于 " + timeFormat.format(Date.now()) + " · 每 10 秒刷新");
    renderShards(overview.shards);
  }

  function refresh(manual = false) {
    if (overviewRead.pending) return;
    const button = $("refreshBtn");
    if (manual) button.disabled = true;
    return overviewRead.run(() => get("/overview"), renderOverview, (message) => {
      setHealth("连接异常", "err");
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
    setHealth("连接中");
    setText("shardCount", "");
    setText("overviewUpdated", "每 10 秒自动刷新");
    renderRows("shardRows", [], "正在读取分片…");
  }

  $("refreshBtn").addEventListener("click", () => refresh(true));
  return {start, reset};
}
