// DoctorateNext 管理控制台（Phase 1）：原生 JS，无构建、无 CDN。
// 鉴权流程：token → POST session/ticket（一次性票据）→ POST session/login（Cookie + 内存 CSRF）。
"use strict";
(function () {
  var csrfKey = "dtnext-admin-csrf";
  var state = { csrf: sessionStorage.getItem(csrfKey) || "", uid: null, partitions: [], timer: 0 };
  var capture = { paused: false, timer: 0, seq: null };
  var toastTimer = 0;

  function $(id) { return document.getElementById(id); }
  function setText(id, text) { var el = $(id); if (el) el.textContent = text; }

  function setCsrf(token) {
    state.csrf = token;
    if (token) sessionStorage.setItem(csrfKey, token);
    else sessionStorage.removeItem(csrfKey);
  }

  function showLogin() {
    $("loginPanel").hidden = false;
    $("app").hidden = true;
    $("logoutBtn").hidden = true;
    $("loginError").hidden = true;
    $("tokenInput").value = "";
    $("tokenInput").focus();
  }

  function showApp() {
    $("loginPanel").hidden = true;
    $("app").hidden = false;
    $("logoutBtn").hidden = false;
  }

  function toast(message) {
    var el = $("toast");
    el.textContent = message;
    el.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(function () { el.hidden = true; }, 4000);
  }
  // 统一请求：同源凭据；非 GET 带 CSRF；401 标记为鉴权错误由调用方处理。
  async function request(path, options) {
    var init = Object.assign({}, options || {});
    init.credentials = "same-origin";
    init.headers = Object.assign({}, init.headers || {});
    var method = (init.method || "GET").toUpperCase();
    if (method !== "GET" && state.csrf) init.headers["X-CSRF-Token"] = state.csrf;
    var resp = await fetch("/admin/v1" + path, init);
    var payload = null;
    try { payload = await resp.json(); } catch (_) { payload = null; }
    if (resp.status === 401) {
      setCsrf("");
      var authError = new Error("未登录或凭据已失效");
      authError.auth = true;
      throw authError;
    }
    if (payload && payload.ok === true) return payload.data;
    var info = (payload && payload.error) || {};
    throw new Error(info.msg || ("请求失败（HTTP " + resp.status + "）"));
  }
  function handle(error) {
    if (error && error.auth) { stopTimer(); showLogin(); return; }
    toast((error && error.message) || String(error));
  }

  // ---- 登录 / 登出 ----
  async function login(token) {
    var ticket = await request("/session/ticket", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ token: token }),
    });
    var session = await request("/session/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ ticket: ticket.ticket }),
    });
    setCsrf(session.csrf);
  }

  async function logout() {
    try { await request("/session/logout", { method: "POST" }); } catch (_) { /* 会话可能已过期 */ }
    setCsrf("");
    state.uid = null;
    state.partitions = [];
    $("saveImportForm").reset();
    $("saveImportStatus").hidden = true;
    stopTimer();
    stopCaptureTimer();
    showLogin();
  }

  // ---- 概览 ----
  function formatUptime(seconds) {
    var s = Math.max(0, Math.floor(seconds || 0)), d = Math.floor(s / 86400);
    var h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
    if (d > 0) return d + " 天 " + h + " 时";
    if (h > 0) return h + " 时 " + m + " 分";
    return m + " 分 " + (s % 60) + " 秒";
  }

  function formatBytes(n) {
    var v = Number(n) || 0;
    if (v < 1024) return v + " B";
    if (v < 1024 * 1024) return (v / 1024).toFixed(1) + " KiB";
    return (v / (1024 * 1024)).toFixed(2) + " MiB";
  }

  function renderOverview(o) {
    setText("cardPlayers", String(o.players));
    setText("cardShards", String(o.shardCount));
    setText("cardSessions", String(o.sessions));
    setText("cardVersion", o.version);
    var store = $("cardStore");
    store.textContent = o.storeDegraded ? "降级" : "正常";
    store.className = o.storeDegraded ? "warn" : "ok";
    setText("uptime", formatUptime(o.uptimeSec));
    setText("readonlyText", o.readonly ? "只读" : "可写");
    $("saveImportForm").hidden = o.readonly;
    $("saveImportReadonly").hidden = !o.readonly;
    setText("shardCount", String(o.shardCount));
    setText("healthText", o.storeDegraded ? "存储降级" : "正常");
    $("healthDot").className = o.storeDegraded ? "dot err" : "dot ok";
  }

  function cell(text) {
    var td = document.createElement("td");
    td.textContent = text;
    return td;
  }

  function rowMessage(cols, text) {
    var tr = document.createElement("tr");
    var td = cell(text);
    td.colSpan = cols;
    td.className = "muted";
    tr.appendChild(td);
    return tr;
  }

  function renderShards(shards) {
    var tbody = $("shardRows");
    tbody.textContent = "";
    if (!shards || shards.length === 0) { tbody.appendChild(rowMessage(4, "没有分片")); return; }
    shards.forEach(function (s) {
      var tr = document.createElement("tr");
      tr.appendChild(cell(String(s.id)));
      tr.appendChild(cell(String(s.players)));
      var statusCell = cell("");
      var badge = document.createElement("span");
      badge.className = "badge " + (s.storeOk ? "ok" : "warn");
      badge.textContent = s.storeOk ? "正常" : "降级";
      statusCell.appendChild(badge);
      tr.appendChild(statusCell);
      tr.appendChild(cell(formatBytes(s.walBytes)));
      tbody.appendChild(tr);
    });
  }

  async function refresh() {
    var results = await Promise.all([request("/health"), request("/overview"), request("/shards")]);
    renderOverview(results[1]);
    renderShards(results[2].shards);
  }

  // ---- 玩家 ----
  function renderPlayers(data) {
    var tbody = $("playerRows");
    tbody.textContent = "";
    if (!data.items || data.items.length === 0) {
      tbody.appendChild(rowMessage(2, data.truncated ? "命中过多，请细化 uid 前缀" : "没有匹配的玩家"));
      return;
    }
    data.items.forEach(function (p) {
      var tr = document.createElement("tr");
      tr.dataset.uid = p.uid;
      tr.appendChild(cell(p.uid));
      tr.appendChild(cell(String(p.shard)));
      tbody.appendChild(tr);
    });
    if (data.truncated) toast("结果已截断：共 " + data.total + " 条命中，仅显示前 " + data.items.length + " 条");
  }

  async function search() {
    var q = $("qInput").value.trim();
    try {
      renderPlayers(await request("/players?q=" + encodeURIComponent(q) + "&limit=50"));
    } catch (error) { handle(error); }
  }

  function markActiveRow(uid) {
    var rows = $("playerRows").querySelectorAll("tr[data-uid]");
    for (var i = 0; i < rows.length; i += 1) {
      rows[i].classList.toggle("active", rows[i].dataset.uid === uid);
    }
  }

  function renderPartitions() {
    var list = $("partitionList");
    list.textContent = "";
    if (state.partitions.length === 0) {
      var li = document.createElement("li");
      li.className = "muted";
      li.textContent = "没有分区";
      list.appendChild(li);
      return;
    }
    state.partitions.forEach(function (key) {
      var li = document.createElement("li");
      var btn = document.createElement("button");
      btn.type = "button";
      btn.textContent = key;
      btn.dataset.key = key;
      li.appendChild(btn);
      list.appendChild(li);
    });
  }

  async function openPlayer(uid) {
    try {
      var meta = await request("/players/" + encodeURIComponent(uid));
      state.uid = meta.uid;
      $("saveImportUid").value = meta.uid;
      state.partitions = meta.partitions || [];
      $("detailPanel").hidden = false;
      setText("detailUid", meta.uid);
      setText("detailShard", String(meta.shard));
      setText("detailVersion", String(meta.version));
      setText("partitionMeta", "");
      $("partitionView").textContent = "选择分区以查看内容";
      renderPartitions();
      markActiveRow(uid);
    } catch (error) { handle(error); }
  }

  async function importSave() {
    var uid = $("saveImportUid").value.trim();
    var file = $("saveImportFile").files[0];
    var btn = $("saveImportBtn");
    var status = $("saveImportStatus");
    if (!uid || !file || btn.disabled) return;
    status.hidden = false;
    if (!state.csrf) {
      status.textContent = "请重新登录管理台后导入。";
      return;
    }
    btn.disabled = true;
    status.textContent = "正在读取预览…";
    try {
      var path = "/players/" + encodeURIComponent(uid) + "/import-save?mode=";
      var options = { method: "POST", headers: { "Content-Type": "application/json" }, body: file };
      var preview = await request(path + "preview", options);
      var mode = preview.existed ? "replace" : "create";
      var action = preview.existed ? "覆盖已有存档" : "创建存档";
      var source = [preview.nickname, preview.sourceUid && ("官服 UID " + preview.sourceUid),
        preview.level != null && ("Lv." + preview.level)].filter(Boolean).join(" · ");
      if (!window.confirm(action + "\n目标私服 UID " + preview.uid + "\n来源 " + (source || file.name))) {
        status.textContent = "已取消导入。";
        return;
      }
      status.textContent = "正在导入…";
      await request(path + mode, options);
      $("saveImportFile").value = "";
      status.textContent = "已导入到私服 UID " + uid + "。请重新登录游戏以加载存档。";
      if (state.uid === uid) await openPlayer(uid);
    } catch (error) {
      if (error.auth) handle(error);
      else status.textContent = error.message || "导入失败";
    } finally {
      btn.disabled = false;
    }
  }

  async function loadPartition(key, btn) {
    var buttons = $("partitionList").querySelectorAll("button");
    for (var i = 0; i < buttons.length; i += 1) buttons[i].classList.remove("active");
    btn.classList.add("active");
    try {
      var path = "/players/" + encodeURIComponent(state.uid) + "/partitions/" + encodeURIComponent(key);
      var data = await request(path);
      var view = (data.json === null || data.json === undefined)
        ? (data.textPreview || "（空内容）")
        : JSON.stringify(data.json, null, 2);
      $("partitionView").textContent = view;
      setText("partitionMeta", key + " · " + formatBytes(data.rawLen));
    } catch (error) { handle(error); }
  }
  // ---- 抓包（服务端 HTTP，内存环） ----
  function captureQuery() {
    var parts = ["limit=100"];
    var text = $("captureText").value.trim();
    if (text) parts.push("text=" + encodeURIComponent(text));
    var source = $("captureSource").value;
    if (source) parts.push("source=" + encodeURIComponent(source));
    var status = $("captureStatus").value;
    if (status) parts.push("status=" + encodeURIComponent(status));
    return parts.join("&");
  }

  function captureSourceLabel(source) {
    if (source === "server") return "本服";
    if (source === "official-pc") return "官方客户端";
    return source || "外部";
  }

  function captureCell(text, className) {
    var td = cell(text);
    if (className) td.className = className;
    return td;
  }

  function renderCapture(data) {
    var tbody = $("captureRows");
    tbody.textContent = "";
    var items = (data && data.items) || [];
    var stats = (data && data.stats) || {};
    setText("captureMeta", "本服 HTTP + 客户端上报 · 环内 " + (stats.stored || 0) + "/" +
      (stats.capacity || 0) + " · 已淘汰 " + (stats.dropped || 0));
    if (items.length === 0) {
      tbody.appendChild(rowMessage(8, capture.paused ? "已暂停轮询" : "暂无记录，先在客户端触发一次请求"));
      return;
    }
    items.forEach(function (item) {
      var tr = document.createElement("tr");
      tr.dataset.seq = String(item.seq);
      if (capture.seq === item.seq) tr.className = "active";
      tr.appendChild(cell(String(item.seq)));
      tr.appendChild(captureCell(captureSourceLabel(item.source), "mono"));
      tr.appendChild(cell(new Date(item.atMs).toLocaleTimeString()));
      tr.appendChild(captureCell(item.method, "mono"));
      tr.appendChild(cell(item.path));
      tr.appendChild(captureCell(String(item.status), item.status < 400 ? "ok" : (item.status < 500 ? "warn" : "err")));
      tr.appendChild(cell(item.durationMs + " ms"));
      tr.appendChild(cell(formatBytes(item.reqBytes) + " → " + formatBytes(item.respBytes)));
      tbody.appendChild(tr);
    });
  }

  function prettyBody(text) {
    if (!text) return "（无）";
    try { return JSON.stringify(JSON.parse(text), null, 2); } catch (_) { return text; }
  }

  async function refreshCapture(force) {
    if (capture.paused && !force) return;
    try {
      renderCapture(await request("/capture?" + captureQuery()));
    } catch (error) { handle(error); }
  }

  async function openCapture(seq) {
    capture.seq = seq;
    try {
      var data = await request("/capture/" + seq);
      var item = data.item;
      $("captureDetail").hidden = false;
      setText("captureSeq", "#" + item.seq);
      setText("captureOrigin", captureSourceLabel(item.source));
      setText("captureMethod", item.method);
      setText("capturePath", item.path + (item.query ? "?" + item.query : ""));
      setText("captureStatusText", String(item.status));
      setText("captureDuration", item.durationMs + " ms");
      setText("captureUid", item.uid || "-");
      setText("captureUa", item.userAgent || "-");
      var truncated = item.reqTruncated || item.respTruncated ? "（body 超限未记录）" : "";
      setText("captureNote", item.note || (truncated ? "body 超限未记录" : "-"));
      setText("captureReqMeta", formatBytes(item.reqBytes) + (item.reqTruncated ? " · 超限" : ""));
      setText("captureRespMeta", formatBytes(item.respBytes) + (item.respTruncated ? " · 超限" : ""));
      $("captureReqBody").textContent = prettyBody(item.reqBody);
      $("captureRespBody").textContent = prettyBody(item.respBody);
      var rows = $("captureRows").querySelectorAll("tr[data-seq]");
      for (var i = 0; i < rows.length; i += 1) {
        rows[i].classList.toggle("active", rows[i].dataset.seq === String(seq));
      }
    } catch (error) { handle(error); }
  }

  async function clearCapture() {
    try {
      var out = await request("/capture/clear", { method: "POST" });
      capture.seq = null;
      $("captureDetail").hidden = true;
      toast("已清空 " + out.cleared + " 条抓包记录");
      await refreshCapture(true);
    } catch (error) { handle(error); }
  }

  function exportCapture() {
    request("/capture/export").then(function (data) {
      var lines = (data.items || []).map(function (item) {
        return JSON.stringify({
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
          note: item.note
        });
      });
      var blob = new Blob([lines.join("\n") + "\n"], { type: "application/x-ndjson" });
      var url = URL.createObjectURL(blob);
      var link = document.createElement("a");
      link.href = url;
      link.download = "dtnext-capture.jsonl";
      document.body.appendChild(link);
      link.click();
      document.body.removeChild(link);
      setTimeout(function () { URL.revokeObjectURL(url); }, 1000);
      toast("已导出 " + lines.length + " 条抓包记录");
    }).catch(handle);
  }

  function startCaptureTimer() {
    stopCaptureTimer();
    capture.timer = setInterval(function () {
      if (document.hidden) return;
      refreshCapture();
    }, 3000);
  }

  function stopCaptureTimer() {
    if (capture.timer) { clearInterval(capture.timer); capture.timer = 0; }
  }
  // ---- 自动刷新 ----
  function stopTimer() {
    if (state.timer) { clearInterval(state.timer); state.timer = 0; }
  }

  function startTimer() {
    stopTimer();
    state.timer = setInterval(function () {
      if (document.hidden) return;
      refresh().catch(handle);
    }, 10000);
  }
  // ---- 事件绑定（CSP：无内联事件） ----
  $("loginForm").addEventListener("submit", async function (event) {
    event.preventDefault();
    var token = $("tokenInput").value.trim();
    if (!token) return;
    var btn = $("loginBtn");
    btn.disabled = true;
    try {
      await login(token);
      $("loginError").hidden = true;
      showApp();
      await refresh();
      startTimer();
      refreshCapture();
      startCaptureTimer();
    } catch (error) {
      var box = $("loginError");
      box.textContent = (error && error.message) || "登录失败";
      box.hidden = false;
    } finally {
      btn.disabled = false;
    }
  });

  $("logoutBtn").addEventListener("click", logout);
  $("refreshBtn").addEventListener("click", function () { refresh().catch(handle); });
  $("searchForm").addEventListener("submit", function (event) {
    event.preventDefault();
    search();
  });
  $("saveImportForm").addEventListener("submit", function (event) {
    event.preventDefault();
    importSave();
  });
  $("playerRows").addEventListener("click", function (event) {
    var row = event.target.closest("tr[data-uid]");
    if (row) openPlayer(row.dataset.uid);
  });
  $("partitionList").addEventListener("click", function (event) {
    var btn = event.target.closest("button[data-key]");
    if (btn && state.uid) loadPartition(btn.dataset.key, btn);
  });
  // ---- 抓包事件 ----
  $("captureRefreshBtn").addEventListener("click", function () { refreshCapture(true); });
  $("captureText").addEventListener("keydown", function (event) {
    if (event.key === "Enter") { event.preventDefault(); refreshCapture(true); }
  });
  $("captureStatus").addEventListener("change", function () { refreshCapture(true); });
  $("captureSource").addEventListener("change", function () { refreshCapture(true); });
  $("capturePauseBtn").addEventListener("click", function () {
    capture.paused = !capture.paused;
    $("capturePauseBtn").textContent = capture.paused ? "继续" : "暂停";
    if (!capture.paused) refreshCapture(true);
  });
  $("captureClearBtn").addEventListener("click", clearCapture);
  $("captureExportBtn").addEventListener("click", exportCapture);
  $("captureRows").addEventListener("click", function (event) {
    var row = event.target.closest("tr[data-seq]");
    if (row) openCapture(Number(row.dataset.seq));
  });
  // ---- 启动 ----
  (async function boot() {
    try {
      await refresh();
      showApp();
      startTimer();
      refreshCapture();
      startCaptureTimer();
    } catch (error) {
      if (error && error.auth) {
        showLogin();
      } else {
        showApp();
        toast((error && error.message) || "管理面不可用");
      }
    }
  })();
})();
