"use strict";

const capturePage = (() => {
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

  function setActive(active) {
    clearInterval(capture.timer);
    capture.timer = 0;
    if (!active) return;
    if (!capture.loaded || !capture.paused) refreshCapture(!capture.loaded);
    capture.timer = setInterval(() => {
      if (!document.hidden && !capture.paused) refreshCapture();
    }, 3000);
  }

  function reset() {
    setActive(false);
    closeCapture();
    $("captureFilters").reset();
    capture.listRequest++;
    setText("captureMeta", "环形缓冲区");
    $("captureRows").replaceChildren(rowMessage(8, "正在读取抓包记录…"));
    capture.query = captureQuery();
    capture.loaded = false;
    capture.loading = false;
    setCapturePaused(false);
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
      if (capture.timer) $("captureDetailTitle").focus();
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

  function bind() {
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
  }

  return { bind, reset, setActive };
})();
