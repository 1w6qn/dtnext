"use strict";

const csrfKey = "dtnext-admin-csrf";
const state = {
  page: null,
  csrf: sessionStorage.getItem(csrfKey) || "",
  requests: new AbortController(),
  overviewTimer: 0,
  overviewLoading: false,
};
const pages = Array.from(document.querySelectorAll("[data-page]"));
const numberFormat = new Intl.NumberFormat("zh-CN");
const timeFormat = new Intl.DateTimeFormat("zh-CN", { timeStyle: "medium" });
let toastTimer;

function $(id) { return document.getElementById(id); }
function setText(id, value) { $(id).textContent = value; }

function setCsrf(token) {
  state.csrf = token;
  if (token) sessionStorage.setItem(csrfKey, token);
  else sessionStorage.removeItem(csrfKey);
}

async function request(path, options = {}) {
  const headers = new Headers(options.headers);
  if (options.method === "POST" && state.csrf) headers.set("X-CSRF-Token", state.csrf);
  const signal = state.requests.signal;
  const writes = options.method === "POST" && !path.startsWith("/session/");
  const unknown = "未收到最终写入回执，结果未知；请刷新核对，不要重复提交。";
  let response;
  try {
    response = await fetch("/admin/v1" + path, {
      ...options, headers, credentials: "same-origin", signal,
    });
  } catch (error) {
    if (writes && !signal.aborted) throw new Error(unknown);
    throw error;
  }
  const payload = await response.json().catch(() => null);
  signal.throwIfAborted();
  if (response.ok && payload?.ok) return payload.data;
  const error = new Error(payload?.error?.msg || (writes ? unknown : "请求失败（HTTP " + response.status + "）"));
  error.code = payload?.error?.code;
  error.auth = response.status === 401 || payload?.error?.code === "ADMIN_FORBIDDEN_CSRF";
  throw error;
}

function toast(message, error = false) {
  $("toast").classList.toggle("error", error);
  setText("toast", message);
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => setText("toast", ""), 4500);
}

function handle(error) {
  if (error.name === "AbortError") return;
  if (error.auth) {
    setCsrf("");
    showLogin("请重新登录管理控制台。");
  } else {
    toast(error.message || "请求失败", true);
  }
}

function showLogin(message = "") {
  playerPage.reset();
  state.requests.abort();
  clearInterval(state.overviewTimer);
  capturePage.setActive(false);
  if ($("confirmDialog").open) $("confirmDialog").close("cancel");
  $("app").hidden = true;
  $("loginPanel").hidden = false;
  document.title = "登录控制台 · DoctorateNext";
  $("tokenInput").value = "";
  setText("loginError", message);
  $("loginError").hidden = !message;
  setText("toast", "");
  $("tokenInput").focus();
}

function showApp() {
  $("loginPanel").hidden = true;
  $("app").hidden = false;
  showPage();
  state.overviewTimer = setInterval(() => {
    if (!document.hidden) refreshOverview();
  }, 10000);
}

async function login(event) {
  event.preventDefault();
  const token = $("tokenInput").value.trim();
  const button = $("loginBtn");
  if (!token || button.disabled) return;
  button.disabled = true;
  $("loginError").hidden = true;
  state.requests = new AbortController();
  try {
    await authenticate(token);
    $("tokenInput").value = "";
    resetWorkspace();
    showApp();
    refreshOverview();
  } catch (error) {
    showLogin(error.auth ? "管理 token 无效或登录票据已过期。" : error.message);
  } finally {
    button.disabled = false;
  }
}

async function authenticate(token) {
  const headers = { "Content-Type": "application/json" };
  const { ticket } = await request("/session/ticket", {
    method: "POST", headers, body: JSON.stringify({ token }),
  });
  const session = await request("/session/login", {
    method: "POST", headers, body: JSON.stringify({ ticket }),
  });
  setCsrf(session.csrf);
}

async function logout() {
  const button = $("logoutBtn");
  button.disabled = true;
  try {
    await request("/session/logout", { method: "POST" });
    setCsrf("");
    showLogin();
  } catch (error) {
    handle(error);
  } finally {
    button.disabled = false;
  }
}

function resetWorkspace() {
  bridgePanel.reset();
  catalogPage.reset();
  systemPage.reset();
  state.page = null;
  playerPage.reset();
  capturePage.reset();
  for (const id of ["cardPlayers", "cardShards", "cardStore", "cardSessions", "cardVersion", "uptime", "readonlyText"]) {
    setText(id, "—");
  }
  $("cardStore").className = "";
  setHealth("连接中");
  setText("shardCount", "");
  setText("overviewUpdated", "每 10 秒自动刷新");
  renderRows("shardRows", [], "正在读取分片…");
}

function showPage(focus = false) {
  if ($("app").hidden) return;
  const active = pages.find((link) => link.hash === location.hash) || pages[0];
  const page = active.dataset.page;
  if (state.page === page) return;
  if ($("confirmDialog").open) $("confirmDialog").close("cancel");
  state.page = page;
  for (const link of pages) {
    $(link.dataset.page).hidden = link !== active;
    if (link === active) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  setText("currentPage", active.textContent);
  document.title = active.textContent + " · DoctorateNext";
  playerPage.setActive(page === "players");
  capturePage.setActive(page === "capture");
  if (page === "catalog") catalogPage.load();
  if (page === "system") systemPage.load();
  if (focus) {
    $(page + "Title").focus({ preventScroll: true });
    window.scrollTo(0, 0);
  }
}

function applyTheme(dark) {
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  $("themeBtn").setAttribute("aria-pressed", String(dark));
  $("themeBtn").title = dark ? "切换浅色模式" : "切换深色模式";
}

function formatUptime(seconds) {
  const s = Math.max(0, Math.floor(seconds || 0));
  const d = Math.floor(s / 86400);
  const h = Math.floor(s % 86400 / 3600);
  const m = Math.floor(s % 3600 / 60);
  if (d > 0) return d + " 天 " + h + " 小时";
  if (h > 0) return h + " 小时 " + m + " 分";
  return m + " 分 " + (s % 60) + " 秒";
}

function formatBytes(n) {
  const size = Number(n) || 0;
  if (size < 1024) return size + " B";
  if (size < 1024 ** 2) return (size / 1024).toFixed(1) + " KiB";
  return (size / 1024 ** 2).toFixed(2) + " MiB";
}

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
  playerPage.setReadonly(overview.readonly);
  setText("shardCount", "共 " + numberFormat.format(overview.shardCount) + " 个分片");
  setHealth(overview.storeDegraded ? "存储降级" : "存储正常", overview.storeDegraded ? "err" : "ok");
  setText("overviewUpdated", "更新于 " + timeFormat.format(Date.now()) + " · 每 10 秒刷新");
  renderShards(overview.shards);
}

async function refreshOverview(manual = false) {
  const button = $("refreshBtn");
  if (state.overviewLoading) return;
  state.overviewLoading = true;
  if (manual) button.disabled = true;
  try {
    renderOverview(await request("/overview"));
  } catch (error) {
    if (error.name !== "AbortError" && !error.auth) setHealth("连接异常", "err");
    if (manual || error.auth) handle(error);
  } finally {
    state.overviewLoading = false;
    button.disabled = false;
  }
}

function cell(value, className = "") {
  const td = document.createElement("td");
  td.textContent = value;
  td.className = className;
  return td;
}

function tableRow(...cells) {
  const tr = document.createElement("tr");
  tr.append(...cells);
  return tr;
}

function renderRows(id, rows, emptyMessage) {
  const body = $(id);
  if (rows.length) {
    body.replaceChildren(...rows);
    return;
  }
  const td = cell(emptyMessage, "empty-cell");
  td.colSpan = body.parentElement.tHead.rows[0].cells.length;
  body.replaceChildren(tableRow(td));
}

function badgeCell(text, color) {
  const td = cell("");
  const badge = document.createElement("span");
  badge.className = "badge " + color;
  badge.textContent = text;
  td.append(badge);
  return td;
}

function actionCell(value, controls, className = "") {
  const td = cell("", className);
  const button = document.createElement("button");
  button.type = "button";
  button.className = "row-link mono";
  button.textContent = value;
  button.setAttribute("aria-controls", controls);
  button.setAttribute("aria-expanded", "false");
  td.append(button);
  return td;
}

function renderShards(shards) {
  const rows = shards.map((shard) => tableRow(
    cell(shard.id, "mono"), cell(numberFormat.format(shard.players), "number"),
    badgeCell(shard.storeOk ? "正常" : "降级", shard.storeOk ? "ok" : "warn"),
    cell(formatBytes(shard.walBytes), "mono number"),
  ));
  renderRows("shardRows", rows, "暂无分片");
}

function selectRow(id, key, selected) {
  let previous;
  for (const row of $(id).querySelectorAll("tr[data-" + key + "]")) {
    const button = row.querySelector("button");
    if (row.classList.contains("active")) previous = button;
    const current = row.dataset[key] === selected;
    row.classList.toggle("active", current);
    button.setAttribute("aria-expanded", String(current));
  }
  return previous;
}

function confirmAction(title, message, label, danger) {
  const dialog = $("confirmDialog");
  if (dialog.open) return Promise.resolve(false);
  setText("confirmTitle", title);
  setText("confirmMessage", message);
  setText("confirmBtn", label);
  $("confirmBtn").className = danger ? "danger" : "primary";
  dialog.returnValue = "cancel";
  dialog.showModal();
  return new Promise((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "confirm"), { once: true });
  });
}

$("themeBtn").addEventListener("click", () => {
  const dark = document.documentElement.dataset.theme !== "dark";
  localStorage.setItem("dtnext-admin-theme", dark ? "dark" : "light");
  applyTheme(dark);
});
applyTheme(localStorage.getItem("dtnext-admin-theme") === "dark");
document.querySelector(".skip-link").addEventListener("click", (event) => {
  event.preventDefault();
  $("mainContent").focus();
});
window.addEventListener("hashchange", () => showPage(true));
$("loginForm").addEventListener("submit", login);
$("logoutBtn").addEventListener("click", logout);
$("refreshBtn").addEventListener("click", () => refreshOverview(true));
async function boot() {
  try {
    const overview = await request("/overview");
    renderOverview(overview);
    showApp();
  } catch (error) {
    if (error.auth) setCsrf("");
    showLogin(error.auth ? "" : error.message);
  }
}
catalogPage.bind();
systemPage.bind();
bridgePanel.bind();
playerPage.bind(() => Boolean(state.csrf));
capturePage.bind();
boot();
