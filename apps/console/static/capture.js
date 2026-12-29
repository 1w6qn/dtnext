import { locale, t } from "./i18n.js";
import { get, latestRead, post, runButton } from "./api.js";
import {
  $, actionCell, badgeCell, cell, confirmAction, formatBytes, node, numberFormat, onRow,
  onSubmit, renderRows, selectRow, setText, tableRow, timeFormat, toast,
} from "./ui.js";

export function createCapturePage() {
  const list = latestRead();
  const detail = latestRead();
  const capture = {
    paused: false,
    loaded: false,
    timer: 0,
    query: "limit=100",
    seq: null,
  };

  function setActive(active) {
    clearInterval(capture.timer);
    capture.timer = 0;
    if (!active) {
      if (list.pending) capture.loaded = false;
      list.invalidate();
      detail.invalidate();
      return;
    }
    if (!capture.loaded || !capture.paused) refreshCapture(!capture.loaded);
    capture.timer = setInterval(() => {
      if (!document.hidden && !capture.paused) refreshCapture();
    }, 3000);
  }

  function reset() {
    setActive(false);
    closeCapture();
    $("captureFilters").reset();
    setText("captureMeta", t("环形缓冲区"));
    renderRows("captureRows", [], t("正在读取抓包记录…"));
    capture.query = captureQuery();
    capture.loaded = false;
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
    if (source === "server") return t("本服");
    if (source === "official-pc") return t("官方客户端");
    return source || t("外部");
  }

  function renderCapture({ items, stats }) {
    const tbody = $("captureRows");
    const focusedSeq = tbody.contains(document.activeElement) ? document.activeElement.closest("tr").dataset.seq : null;
    setText("captureMeta", t("缓冲区 {stored} / {capacity} · 已淘汰 {dropped}", {
      stored: numberFormat.format(stats.stored), capacity: numberFormat.format(stats.capacity), dropped: numberFormat.format(stats.dropped),
    }));
    const rows = items.map((item) => {
      const path = cell("", "mono path");
      const pathText = node("span", item.path);
      pathText.title = item.path;
      path.append(pathText);
      const tr = tableRow(actionCell("#" + item.seq, "captureDetail"),
        cell(captureSource(item.source), "wide-col"), cell(timeFormat.format(item.atMs), "wide-col mono"),
        cell(item.method, "mono"), path,
        badgeCell(item.status, item.status < 400 ? "ok" : item.status < 500 ? "warn" : "err"),
        cell(numberFormat.format(item.durationMs) + " ms", "number wide-col"), cell(formatBytes(item.reqBytes) + " / " + formatBytes(item.respBytes), "mono number wide-col"));
      tr.dataset.seq = String(item.seq);
      return tr;
    });
    const message = capture.query === "limit=100" ? t("暂无抓包记录") : t("没有符合筛选条件的请求");
    renderRows("captureRows", rows, message);
    selectRow("captureRows", "seq", capture.seq);
    if (focusedSeq) {
      const previous = rows.find((row) => row.dataset.seq === focusedSeq);
      (previous?.querySelector("button") || $("captureRefreshBtn")).focus({ preventScroll: true });
    }
  }

  function refreshCapture(force = false) {
    if (list.pending && !force) return;
    return list.run(() => get("/capture?" + capture.query), (data) => {
      renderCapture(data);
      capture.loaded = true;
    }, (message) => {
      if (!capture.loaded) renderRows("captureRows", [], t("读取失败，请刷新重试"));
      if (force) toast(message, true);
    });
  }

  function applyCaptureFilters() {
    capture.query = captureQuery();
    refreshCapture(true);
  }

  function setCapturePaused(paused) {
    capture.paused = paused;
    setText("capturePauseBtn", paused ? t("继续") : t("暂停"));
  }

  function prettyBody(text) {
    if (!text) return t("（无）");
    try { return JSON.stringify(JSON.parse(text), null, 2); }
    catch (_) { return text; }
  }

  function closeCapture(focus = false) {
    const previous = selectRow("captureRows", "seq", null);
    detail.invalidate();
    capture.seq = null;
    $("captureDetail").hidden = true;
    if (focus) (previous || $("captureRefreshBtn")).focus();
  }

  function openCapture(seq) {
    return detail.run(() => get("/capture/" + seq), ({item}) => {
      capture.seq = seq;
      $("captureDetail").hidden = false;
      setText("captureSeq", "#" + item.seq);
      setText("captureOrigin", captureSource(item.source));
      setText("captureTime", new Date(item.atMs).toLocaleString(locale));
      setText("captureMethod", item.method);
      setText("capturePath", item.path + (item.query ? "?" + item.query : ""));
      setText("captureStatusText", item.status);
      setText("captureDuration", numberFormat.format(item.durationMs) + " ms");
      setText("captureUid", item.uid || "—");
      setText("captureUa", item.userAgent || "—");
      setText("captureNote", item.note || (item.reqTruncated || item.respTruncated ? t("正文超限，未记录") : "—"));
      setText("captureReqMeta", formatBytes(item.reqBytes) + (item.reqTruncated ? " · " + t("超限") : ""));
      setText("captureRespMeta", formatBytes(item.respBytes) + (item.respTruncated ? " · " + t("超限") : ""));
      setText("captureReqBody", prettyBody(item.reqBody));
      setText("captureRespBody", prettyBody(item.respBody));
      selectRow("captureRows", "seq", seq);
      $("captureDetailTitle").focus();
    });
  }

  async function clearCapture() {
    if (!await confirmAction(t("清空抓包记录"), t("将清空缓冲区中的全部抓包记录。"), t("清空记录"), true)) return;
    await runButton("captureClearBtn", async () => {
      const result = await post("/capture/clear");
      closeCapture();
      toast(t("已清空 {count} 条抓包记录", {count: numberFormat.format(result.cleared)}));
      if (capture.timer) await refreshCapture(true);
      else capture.loaded = false;
    });
  }

  async function exportCapture() {
    const { items } = await get("/capture/export");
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
    const link = node("a");
    link.href = url;
    link.download = "dtnext-capture.jsonl";
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    toast(t("已导出 {count} 条抓包记录", {count: numberFormat.format(lines.length)}));
  }

  onSubmit("captureFilters", applyCaptureFilters);
  $("captureSource").addEventListener("change", applyCaptureFilters);
  $("captureStatus").addEventListener("change", applyCaptureFilters);
  $("captureRefreshBtn").addEventListener("click", applyCaptureFilters);
  $("capturePauseBtn").addEventListener("click", () => {
    setCapturePaused(!capture.paused);
    if (!capture.paused) refreshCapture(true);
  });
  $("captureClearBtn").addEventListener("click", clearCapture);
  $("captureExportBtn").addEventListener("click", () => runButton("captureExportBtn", exportCapture));
  onRow("captureRows", "seq", openCapture);
  $("closeCaptureBtn").addEventListener("click", () => closeCapture(true));
  return {reset, setActive};
}
