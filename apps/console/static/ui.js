import { locale, t } from "./i18n.js";

export const numberFormat = new Intl.NumberFormat(locale);
export const timeFormat = new Intl.DateTimeFormat(locale, { timeStyle: "medium" });
let toastTimer;

export function $(id) { return document.getElementById(id); }
export function setText(id, value) { $(id).textContent = value; }

export function toast(message, error = false) {
  $("toast").classList.toggle("error", error);
  setText("toast", message);
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => setText("toast", ""), 4500);
}

export function formatUptime(seconds) {
  const s = Math.max(0, Math.floor(seconds || 0));
  const d = Math.floor(s / 86400);
  const h = Math.floor(s % 86400 / 3600);
  const m = Math.floor(s % 3600 / 60);
  if (d > 0) return t("{d} 天 {h} 小时", {d: numberFormat.format(d), h});
  if (h > 0) return t("{h} 小时 {m} 分", {h, m});
  return t("{m} 分 {s} 秒", {m, s: s % 60});
}

export function formatBytes(n) {
  const size = Number(n) || 0;
  if (size < 1024) return numberFormat.format(size) + " B";
  if (size < 1024 ** 2) return kibFormat.format(size / 1024) + " KiB";
  return mibFormat.format(size / 1024 ** 2) + " MiB";
}

const kibFormat = new Intl.NumberFormat(locale, {minimumFractionDigits: 1, maximumFractionDigits: 1});
const mibFormat = new Intl.NumberFormat(locale, {minimumFractionDigits: 2, maximumFractionDigits: 2});
const dateFormat = new Intl.DateTimeFormat(locale, {dateStyle: "short", timeStyle: "short"});

export function formatDateTime(ts) {
  const date = new Date(ts * 1000);
  return Number.isFinite(ts) && Number.isFinite(date.getTime()) ? dateFormat.format(date) : "—";
}

export function node(tag, text = "", className = "") {
  const el = document.createElement(tag);
  if (tag === "button") el.type = "button";
  if (className) el.className = className;
  el.textContent = text;
  return el;
}

export function actionButton(label, action, className = "") {
  const button = node("button", label, className);
  button.addEventListener("click", action);
  return button;
}

export function cell(value, className) {
  return node("td", value, className);
}

export function tableRow(...cells) {
  const tr = node("tr");
  tr.append(...cells);
  return tr;
}

export function renderRows(id, rows, emptyMessage) {
  const body = $(id);
  if (rows.length) {
    body.replaceChildren(...rows);
    return;
  }
  const td = cell(emptyMessage, "empty-cell");
  td.colSpan = body.parentElement.tHead.rows[0].cells.length;
  body.replaceChildren(tableRow(td));
}

export function badgeCell(text, color) {
  const td = cell("");
  td.append(node("span", text, "badge " + color));
  return td;
}

export function actionCell(value, controls, className = "") {
  const td = cell("", className);
  const button = node("button", value, "row-link mono");
  button.setAttribute("aria-controls", controls);
  button.setAttribute("aria-expanded", "false");
  td.append(button);
  return td;
}

export function selectRow(id, key, selected) {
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

export function confirmAction(title, message, label, danger) {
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

export function dismissConfirm() {
  if ($("confirmDialog").open) $("confirmDialog").close("cancel");
}

export function onSubmit(id, submit) {
  $(id).addEventListener("submit", (event) => {
    event.preventDefault();
    submit();
  });
}

export function onRow(id, key, open) {
  $(id).addEventListener("click", (event) => {
    const row = event.target.closest("tr[data-" + key + "]");
    if (row) open(row.dataset[key]);
  });
}

export function pager(prefix, load) {
  const prev = $(prefix + "Prev");
  const next = $(prefix + "Next");
  let offset = 0;
  let limit = 0;

  function back() { offset = Math.max(0, offset - limit); }
  prev.addEventListener("click", () => {
    back();
    load();
  });
  next.addEventListener("click", () => {
    offset += limit;
    load();
  });

  return {
    get offset() { return offset; },
    reset() { offset = 0; },
    back,
    disable() { prev.disabled = next.disabled = true; },
    update(total, pageSize) {
      limit = pageSize;
      prev.disabled = offset === 0;
      next.disabled = offset + limit >= total;
    },
  };
}

export function putFields(list, fields) {
  list.replaceChildren(...fields.flatMap(([label, value]) => [node("dt", label), node("dd", value ?? "—")]));
}
