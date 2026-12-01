"use strict";

const csrfKey = "dtnext-admin-csrf";
const state = {
  page: null,
  csrf: sessionStorage.getItem(csrfKey) || "",
  requests: new AbortController(),
  overviewTimer: 0,
  overviewLoading: false,
  playerRequest: 0,
  partitionRequest: 0,
  uid: null,
  readonly: null,
  luaGrant: 0,
};
const capture = {
  paused: false,
  loaded: false,
  timer: 0,
  query: "limit=100",
  listRequest: 0,
  loading: false,
  detailRequest: 0,
  seq: null,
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
  const response = await fetch("/admin/v1" + path, {
    ...options, headers, credentials: "same-origin", signal,
  });
  const payload = await response.json().catch(() => null);
  signal.throwIfAborted();
  if (response.ok && payload?.ok) return payload.data;
  const error = new Error(payload?.error?.msg || "请求失败（HTTP " + response.status + "）");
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
  clearLuaGrant();
  state.requests.abort();
  clearInterval(state.overviewTimer);
  clearInterval(capture.timer);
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
  resetModules();
  state.page = null;
  closePlayer();
  closeCapture();
  $("searchForm").reset();
  $("captureFilters").reset();
  $("saveImportForm").reset();
  $("saveImportForm").hidden = true;
  $("saveImportReadonly").hidden = true;
  $("saveImportStatus").hidden = true;
  setImportOpen(false);
  setText("playerCount", "");
  $("playerRows").replaceChildren(rowMessage(2, "输入 UID 以查找玩家"));
  setText("captureMeta", "环形缓冲区");
  $("captureRows").replaceChildren(rowMessage(8, "正在读取抓包记录…"));
  capture.query = captureQuery();
  capture.loaded = false;
  capture.loading = false;
  setCapturePaused(false);
  for (const id of ["cardPlayers", "cardShards", "cardStore", "cardSessions", "cardVersion", "uptime", "readonlyText"]) {
    setText(id, "—");
  }
  $("cardStore").className = "";
  setHealth("连接中");
  setText("shardCount", "");
  setText("overviewUpdated", "每 10 秒自动刷新");
  $("shardRows").replaceChildren(rowMessage(4, "正在读取分片…"));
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
  clearInterval(capture.timer);
  if (page === "catalog") loadCatalog();
  if (page === "system") loadSystem();
  if (page === "capture") {
    if (!capture.loaded || !capture.paused) refreshCapture(!capture.loaded);
    capture.timer = setInterval(() => {
      if (!document.hidden && !capture.paused) refreshCapture();
    }, 3000);
  }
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

function renderOverview(overview) {
  setText("cardPlayers", numberFormat.format(overview.players));
  setText("cardShards", numberFormat.format(overview.shardCount));
  setText("cardSessions", numberFormat.format(overview.sessions));
  setText("cardVersion", overview.version);
  setText("cardStore", overview.storeDegraded ? "降级" : "正常");
  $("cardStore").className = overview.storeDegraded ? "warn" : "ok";
  setText("uptime", formatUptime(overview.uptimeSec));
  setText("readonlyText", overview.readonly ? "只读" : "可写");
  state.readonly = overview.readonly;
  syncMailCompose();
  syncBackupControls();
  $("saveImportForm").hidden = overview.readonly;
  $("saveImportReadonly").hidden = !overview.readonly;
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

function rowMessage(columns, message) {
  const tr = document.createElement("tr");
  const td = cell(message, "empty-cell");
  td.colSpan = columns;
  tr.append(td);
  return tr;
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
  const rows = shards.map((shard) => {
    const tr = document.createElement("tr");
    tr.append(cell(shard.id, "mono"), cell(numberFormat.format(shard.players), "number"),
      badgeCell(shard.storeOk ? "正常" : "降级", shard.storeOk ? "ok" : "warn"),
      cell(formatBytes(shard.walBytes), "mono number"));
    return tr;
  });
  $("shardRows").replaceChildren(...(rows.length ? rows : [rowMessage(4, "暂无分片")]));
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

async function searchPlayers(event) {
  event.preventDefault();
  const button = $("searchBtn");
  if (button.disabled) return;
  const query = new URLSearchParams({ q: $("qInput").value.trim(), limit: "50" });
  closePlayer();
  setText("playerCount", "");
  $("playerRows").replaceChildren(rowMessage(2, "正在搜索…"));
  button.disabled = true;
  try {
    const result = await request("/players?" + query);
    const rows = result.items.map((player) => {
      const tr = document.createElement("tr");
      tr.dataset.uid = player.uid;
      tr.append(actionCell(player.uid, "detailPanel"), cell(player.shard, "number"));
      return tr;
    });
    const empty = result.truncated ? "当前样本中没有匹配的玩家" : "没有匹配的玩家";
    $("playerRows").replaceChildren(...(rows.length ? rows : [rowMessage(2, empty)]));
    setText("playerCount", result.truncated
      ? "显示 " + rows.length + " 条 · 搜索范围受限"
      : "共 " + numberFormat.format(result.total) + " 条");
  } catch (error) {
    if (!error.auth && error.name !== "AbortError") {
      $("playerRows").replaceChildren(rowMessage(2, "搜索失败，请重试"));
    }
    handle(error);
  } finally {
    button.disabled = false;
  }
}

function closePlayer(focus = false) {
  const previous = selectRow("playerRows", "uid", null);
  state.playerRequest += 1;
  state.partitionRequest += 1;
  state.uid = null;
  $("detailPanel").hidden = true;
  closeOperatorMail();
  closeBackups();
  clearLuaGrant();
  if (focus) (previous || $("qInput")).focus();
}

async function openPlayer(uid, focus = true) {
  const selection = ++state.playerRequest;
  try {
    const player = await request("/players/" + encodeURIComponent(uid));
    if (selection !== state.playerRequest) return;
    state.uid = player.uid;
    state.partitionRequest += 1;
    $("saveImportUid").value = player.uid;
    $("detailPanel").hidden = false;
    clearLuaGrant();
    checkLuaGrant(player.uid);
    setText("detailUid", player.uid);
    setText("detailShard", player.shard);
    setText("detailVersion", player.version);
    setText("partitionMeta", "");
    setText("partitionView", "选择分区以查看内容");
    const partitions = player.partitions || [];
    renderPartitions(partitions);
    $("buildingFastForward").hidden = state.readonly !== false || !partitions.includes("building");
    setText("buildingFastForwardStatus", "");
    $("buildingFastForwardButton").disabled = false;
    openBackups(player.uid);
    openOperatorMail(player.uid);
    selectRow("playerRows", "uid", player.uid);
    if (focus && state.page === "players") $("playerDetailTitle").focus();
  } catch (error) {
    handle(error);
  }
}

const partitionGroups = [
  ["账号与社交", ["status", "social", "nameCard", "avatar", "setting", "birthday"]],
  ["干员与物资", ["troop", "inventory", "consumable", "gacha", "skin", "shop"]],
  ["基建", ["building", "diyPreset"]],
  ["关卡与进度", ["dungeon", "story", "mission", "medal", "activity", "rlv2", "sandbox", "campaign", "tower"]],
  ["邮件与通知", ["mail", "mailbox", "pushFlags"]],
];
const groupByPartition = new Map(partitionGroups.flatMap(([label, keys]) => keys.map((key) => [key, label])));

function renderPartitions(partitions) {
  const entries = [...partitionGroups.map(([name]) => name), "其他分区"].flatMap((name) => {
    const keys = partitions.filter((key) => (groupByPartition.get(key) || "其他分区") === name);
    if (!keys.length) return [];
    const heading = document.createElement("li");
    heading.className = "partition-group muted";
    heading.textContent = name;
    return [heading, ...keys.map(partitionButton)];
  });
  if (!entries.length) {
    const li = document.createElement("li");
    li.className = "muted";
    li.textContent = "暂无分区";
    entries.push(li);
  }
  $("partitionList").replaceChildren(...entries);
}

function partitionButton(key) {
  const li = document.createElement("li");
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = key;
  button.dataset.key = key;
  button.setAttribute("aria-pressed", "false");
  li.append(button);
  return li;
}

async function loadPartition(button) {
  const selection = ++state.partitionRequest;
  const key = button.dataset.key;
  for (const item of $("partitionList").querySelectorAll("button")) {
    item.setAttribute("aria-pressed", String(item === button));
  }
  setText("partitionMeta", key);
  setText("partitionView", "正在读取分区…");
  try {
    const path = "/players/" + encodeURIComponent(state.uid) + "/partitions/" + encodeURIComponent(key);
    const data = await request(path);
    if (selection !== state.partitionRequest) return;
    setText("partitionView", data.json == null ? (data.textPreview || "（空内容）") : JSON.stringify(data.json, null, 2));
    setText("partitionMeta", key + " · " + formatBytes(data.rawLen));
  } catch (error) {
    if (selection === state.partitionRequest && !error.auth && error.name !== "AbortError") {
      setText("partitionView", error.message);
    } else {
      handle(error);
    }
  }
}

async function fastForwardBuilding(event) {
  event.preventDefault();
  const uid = state.uid;
  const selection = state.playerRequest;
  const deltaTime = $("buildingDelta").valueAsNumber;
  const button = $("buildingFastForwardButton");
  const isCurrent = () => state.uid === uid && state.playerRequest === selection;
  if (!uid || button.disabled || state.readonly !== false || !Number.isInteger(deltaTime) ||
      deltaTime < 1 || deltaTime > 86400) return;
  button.disabled = true;
  const path = "/players/" + encodeURIComponent(uid) + "/building/fast-forward";
  const send = (body) => request(path, {
    method: "POST", headers: {"Content-Type": "application/json"}, body: JSON.stringify(body),
  });
  let submitted = false;
  try {
    setText("buildingFastForwardStatus", "正在读取快进序号…");
    const preview = await send({deltaTime});
    if (!isCurrent()) return;
    if (preview.uid !== uid || preview.applied !== false || !Number.isSafeInteger(preview.serial)) {
      throw new Error("未收到有效的快进预览");
    }
    const confirmed = await confirmAction("基建快进",
      "将 UID " + uid + " 的基建推进 " + numberFormat.format(deltaTime) + " 秒。此操作会保存进度，不修改其他玩法时钟。",
      "确认快进", false);
    if (!isCurrent()) return;
    if (!confirmed) {
      setText("buildingFastForwardStatus", "已取消");
      return;
    }
    submitted = true;
    const result = await send({deltaTime, expectedSerial: preview.serial});
    if (!isCurrent()) return;
    if (result.uid !== uid || result.applied !== true || result.serial !== preview.serial + 1) {
      throw new Error("未收到有效的快进回执");
    }
    setText("buildingFastForwardStatus", "已快进 " + numberFormat.format(deltaTime) + " 秒，重新进入基建可刷新。");
    const partition = $("partitionList").querySelector('button[data-key="building"]');
    if (partition?.getAttribute("aria-pressed") === "true") void loadPartition(partition);
  } catch (error) {
    if (!isCurrent()) return;
    if (error.auth) handle(error);
    else if (error.name !== "AbortError") {
      setText("buildingFastForwardStatus", submitted
        ? "未确认快进结果。请先查看基建进度，不要立即重复提交。"
        : error.message);
    }
  } finally {
    if (isCurrent()) button.disabled = false;
  }
}

function setImportOpen(open) {
  $("saveImportToggle").setAttribute("aria-expanded", String(open));
  $("saveImportPanel").hidden = !open;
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

function importStatus(message, error = false) {
  const status = $("saveImportStatus");
  status.classList.toggle("error", error);
  status.textContent = message;
  status.hidden = false;
}

async function importSave(event) {
  event.preventDefault();
  const uid = $("saveImportUid").value.trim();
  const file = $("saveImportFile").files[0];
  const button = $("saveImportBtn");
  if (!uid || !file || button.disabled) return;
  if (!state.csrf) {
    importStatus("请重新登录管理控制台后再导入。", true);
    return;
  }
  button.disabled = true;
  importStatus("正在读取预览…");
  try {
    const path = "/players/" + encodeURIComponent(uid) + "/import-save?mode=";
    const options = { method: "POST", headers: { "Content-Type": "application/json" }, body: file };
    const preview = await request(path + "preview", options);
    const action = preview.existed ? "覆盖存档" : "创建存档";
    const source = [preview.nickname, preview.sourceUid && ("官服 UID " + preview.sourceUid),
      preview.level != null && ("Lv." + preview.level)].filter(Boolean).join(" · ");
    const message = "目标私服 UID " + preview.uid + "\n来源 " + (source || file.name);
    if (state.page !== "players" || !await confirmAction("确认" + action, message, action, preview.existed)) {
      importStatus("已取消导入。");
      return;
    }
    importStatus("正在导入…");
    await request(path + (preview.existed ? "replace" : "create"), options);
    $("saveImportFile").value = "";
    importStatus("已导入到私服 UID " + uid + "。请重新登录游戏以加载存档。");
    if (state.uid === uid) await openPlayer(uid, false);
  } catch (error) {
    if (error.auth || error.name === "AbortError") handle(error);
    else importStatus(error.message || "导入失败", true);
  } finally {
    button.disabled = false;
  }
}

function captureQuery() {
  const query = new URLSearchParams({ limit: "100" });
  const text = $("captureText").value.trim();
  const source = $("captureSource").value;
  const status = $("captureStatus").value;
  if (text) query.set("text", text);
  if (source) query.set("source", source);
  if (status) query.set("status", status);
  return query.toString();
}

function captureSource(source) {
  if (source === "server") return "本服";
  if (source === "official-pc") return "官方客户端";
  return source || "外部";
}

function renderCapture({ items, stats }) {
  const tbody = $("captureRows");
  const focusedSeq = tbody.contains(document.activeElement) ? document.activeElement.closest("tr").dataset.seq : null;
  setText("captureMeta", "缓冲区 " + numberFormat.format(stats.stored) + " / " + numberFormat.format(stats.capacity) +
    " · 已淘汰 " + numberFormat.format(stats.dropped));
  const rows = items.map((item) => {
    const tr = document.createElement("tr");
    tr.dataset.seq = String(item.seq);
    const path = cell("", "mono path");
    const pathText = document.createElement("span");
    pathText.textContent = pathText.title = item.path;
    path.append(pathText);
    tr.append(actionCell("#" + item.seq, "captureDetail"),
      cell(captureSource(item.source), "wide-col"), cell(timeFormat.format(item.atMs), "wide-col mono"),
      cell(item.method, "mono"), path,
      badgeCell(item.status, item.status < 400 ? "ok" : item.status < 500 ? "warn" : "err"),
      cell(item.durationMs + " ms", "number wide-col"), cell(formatBytes(item.reqBytes) + " / " + formatBytes(item.respBytes), "mono number wide-col"));
    return tr;
  });
  const message = capture.query === "limit=100" ? "暂无抓包记录" : "没有符合筛选条件的请求";
  tbody.replaceChildren(...(rows.length ? rows : [rowMessage(8, message)]));
  selectRow("captureRows", "seq", capture.seq);
  if (focusedSeq) {
    const previous = rows.find((row) => row.dataset.seq === focusedSeq);
    (previous?.querySelector("button") || $("captureRefreshBtn")).focus({ preventScroll: true });
  }
}

async function refreshCapture(force = false) {
  if (capture.loading && !force) return;
  const selection = ++capture.listRequest;
  capture.loading = true;
  try {
    const data = await request("/capture?" + capture.query);
    if (selection !== capture.listRequest) return;
    renderCapture(data);
    capture.loaded = true;
  } catch (error) {
    if (selection !== capture.listRequest) return;
    if (!capture.loaded && !error.auth && error.name !== "AbortError") {
      $("captureRows").replaceChildren(rowMessage(8, "读取失败，请刷新重试"));
    }
    if (force || error.auth) handle(error);
  } finally {
    if (selection === capture.listRequest) capture.loading = false;
  }
}

function applyCaptureFilters() {
  capture.query = captureQuery();
  refreshCapture(true);
}

function setCapturePaused(paused) {
  capture.paused = paused;
  setText("capturePauseBtn", paused ? "继续" : "暂停");
}

function prettyBody(text) {
  if (!text) return "（无）";
  try { return JSON.stringify(JSON.parse(text), null, 2); }
  catch (_) { return text; }
}

function closeCapture(focus = false) {
  const previous = selectRow("captureRows", "seq", null);
  capture.detailRequest += 1;
  capture.seq = null;
  $("captureDetail").hidden = true;
  if (focus) (previous || $("captureRefreshBtn")).focus();
}

async function openCapture(seq) {
  const selection = ++capture.detailRequest;
  try {
    const { item } = await request("/capture/" + seq);
    if (selection !== capture.detailRequest) return;
    capture.seq = seq;
    $("captureDetail").hidden = false;
    setText("captureSeq", "#" + item.seq);
    setText("captureOrigin", captureSource(item.source));
    setText("captureTime", new Date(item.atMs).toLocaleString("zh-CN"));
    setText("captureMethod", item.method);
    setText("capturePath", item.path + (item.query ? "?" + item.query : ""));
    setText("captureStatusText", item.status);
    setText("captureDuration", item.durationMs + " ms");
    setText("captureUid", item.uid || "—");
    setText("captureUa", item.userAgent || "—");
    setText("captureNote", item.note || (item.reqTruncated || item.respTruncated ? "正文超限，未记录" : "—"));
    setText("captureReqMeta", formatBytes(item.reqBytes) + (item.reqTruncated ? " · 超限" : ""));
    setText("captureRespMeta", formatBytes(item.respBytes) + (item.respTruncated ? " · 超限" : ""));
    setText("captureReqBody", prettyBody(item.reqBody));
    setText("captureRespBody", prettyBody(item.respBody));
    selectRow("captureRows", "seq", seq);
    if (state.page === "capture") $("captureDetailTitle").focus();
  } catch (error) {
    handle(error);
  }
}

async function clearCapture() {
  const button = $("captureClearBtn");
  if (button.disabled || !await confirmAction("清空抓包记录", "将清空缓冲区中的全部抓包记录。", "清空记录", true)) return;
  button.disabled = true;
  try {
    const result = await request("/capture/clear", { method: "POST" });
    closeCapture();
    toast("已清空 " + numberFormat.format(result.cleared) + " 条抓包记录");
    await refreshCapture(true);
  } catch (error) {
    handle(error);
  } finally {
    button.disabled = false;
  }
}

async function exportCapture() {
  const button = $("captureExportBtn");
  button.disabled = true;
  try {
    const { items } = await request("/capture/export");
    const lines = items.map((item) => JSON.stringify({
      seq: item.seq,
      at: new Date(item.atMs).toISOString(),
      method: item.method,
      path: item.path,
      query: item.query,
      status: item.status,
      durationMs: item.durationMs,
      uid: item.uid,
      userAgent: item.userAgent,
      reqBody: item.reqBody,
      respBody: item.respBody,
      note: item.note,
    }));
    const blob = new Blob([lines.join("\n") + "\n"], { type: "application/x-ndjson" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = "dtnext-capture.jsonl";
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    toast("已导出 " + lines.length + " 条抓包记录");
  } catch (error) {
    handle(error);
  } finally {
    button.disabled = false;
  }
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
function clearLuaGrant() {
  state.luaGrant++;
  $("luaGrantPanel").hidden = $("luaGrantCode").hidden = true;
  $("luaGrantCode").value = "";
  $("luaGrantBtn").disabled = false;
  setText("luaGrantStatus", "");
}

async function checkLuaGrant(uid) {
  if (state.readonly !== false) return;
  const marker = state.luaGrant;
  try {
    const config = await request("/config");
    if (marker === state.luaGrant && uid === state.uid) $("luaGrantPanel").hidden = !config.luaConsoleWrite;
  } catch (error) {
    if (marker === state.luaGrant) handle(error);
  }
}

$("luaGrantBtn").addEventListener("click", async () => {
  const uid = state.uid, marker = state.luaGrant;
  if (!uid || $("luaGrantPanel").hidden || $("luaGrantBtn").disabled) return;
  $("luaGrantBtn").disabled = true;
  try {
    const result = await request("/players/" + encodeURIComponent(uid) + "/lua-console-grant", {method:"POST"});
    if (marker !== state.luaGrant) return;
    $("luaGrantCode").value = result.grantToken;
    $("luaGrantCode").hidden = false;
    $("luaGrantCode").focus();
    $("luaGrantCode").select();
    setText("luaGrantStatus", "仅限该 UID 调整一次龙门币，5 分钟内有效。请勿公开授权码。");
    setTimeout(() => {
      if (marker !== state.luaGrant || $("luaGrantCode").value !== result.grantToken) return;
      $("luaGrantCode").value = "";
      $("luaGrantCode").hidden = true;
      setText("luaGrantStatus", "授权码已过期。");
    }, result.expiresIn * 1000);
  } catch (error) {
    if (marker === state.luaGrant) handle(error);
  } finally {
    if (marker === state.luaGrant) $("luaGrantBtn").disabled = false;
  }
});
$("logoutBtn").addEventListener("click", logout);
$("refreshBtn").addEventListener("click", () => refreshOverview(true));
$("searchForm").addEventListener("submit", searchPlayers);
$("saveImportToggle").addEventListener("click", () => {
  setImportOpen($("saveImportPanel").hidden);
  if (!$("saveImportPanel").hidden && !$("saveImportForm").hidden) $("saveImportUid").focus();
});
$("saveImportForm").addEventListener("submit", importSave);
$("playerRows").addEventListener("click", (event) => {
  const row = event.target.closest("tr[data-uid]");
  if (row) openPlayer(row.dataset.uid);
});
$("closePlayerBtn").addEventListener("click", () => closePlayer(true));
$("buildingFastForward").addEventListener("submit", fastForwardBuilding);
$("partitionList").addEventListener("click", (event) => {
  const button = event.target.closest("button[data-key]");
  if (button && state.uid) loadPartition(button);
});
$("captureFilters").addEventListener("submit", (event) => {
  event.preventDefault();
  applyCaptureFilters();
});
$("captureSource").addEventListener("change", applyCaptureFilters);
$("captureStatus").addEventListener("change", applyCaptureFilters);
$("captureRefreshBtn").addEventListener("click", applyCaptureFilters);
$("capturePauseBtn").addEventListener("click", () => {
  setCapturePaused(!capture.paused);
  if (!capture.paused) refreshCapture(true);
});
$("captureClearBtn").addEventListener("click", clearCapture);
$("captureExportBtn").addEventListener("click", exportCapture);
$("captureRows").addEventListener("click", (event) => {
  const row = event.target.closest("tr[data-seq]");
  if (row) openCapture(row.dataset.seq);
});
$("closeCaptureBtn").addEventListener("click", () => closeCapture(true));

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
bindModules();
bindOperatorMail();
bindBackups();
boot();
