import { locale, t } from "../i18n.js";
import { get, latestRead } from "../api.js";
import { playerPath } from "./panel.js";
import { $, actionButton, cell, node, numberFormat, onSubmit, setText, tableRow, toast } from "../ui.js";

const dateTime = new Intl.DateTimeFormat(locale, {dateStyle: "short", timeStyle: "medium"});
let currencies = new Set();

function itemKey([partition, key]) {
  if (partition === "inventory" || partition === "consumable" || (partition === "status" && currencies.has(key))) return key;
}

function pointer(path) {
  return "/" + path.map(key => key.replaceAll("~", "~0").replaceAll("/", "~1")).join("/");
}

function copyButton(label, read) {
  return actionButton(t("复制{label}", {label}), async event => {
    const button = event.currentTarget;
    event.preventDefault();
    event.stopPropagation();
    const text = read();
    try {
      await navigator.clipboard.writeText(text);
      if (button.isConnected) toast(t("已复制{label}", {label}));
    } catch {
      if (button.isConnected) window.prompt(t("无法访问剪贴板，请手动复制{label}", {label}), text);
    }
  }, "row-link timeline-copy");
}

function traceLink(field, value, label, className = "row-link mono") {
  const button = node("button", label, className);
  button.dataset.trace = field;
  button.dataset.value = value;
  button.title = t("追溯 {value} 的历史来源", {value});
  button.setAttribute("aria-label", label + t("，") + button.title);
  return button;
}

function appendPages(parent, entries, render, footer = parent) {
  const more = actionButton("", appendRows, "row-link");
  let offset = 0;
  function appendRows() {
    const focused = more === document.activeElement;
    const page = entries.slice(offset, offset + 50).map(render);
    more.remove();
    parent.append(...page);
    offset += page.length;
    if (offset < entries.length) {
      more.textContent = t("继续显示（剩余 {count} 条）", {count: numberFormat.format(entries.length - offset)});
      footer.append(more);
    }
    if (focused) page[0].querySelector("button, summary").focus();
  }
  appendRows();
}

function hasFields(value) {
  return value !== null && typeof value === "object" && Object.keys(value).length > 0;
}

function showFields(parent, path, value) {
  appendPages(parent, Object.keys(value), key => {
    const part = value[key];
    const child = [...path, key];
    const label = Array.isArray(value) ? "[" + key + "]" : JSON.stringify(key);
    const nested = hasFields(part);
    const row = node(nested ? "summary" : "div");
    if (nested) row.append(label + (Array.isArray(part) ? " […] " : " {…} "));
    row.append(traceLink("path", pointer(child), nested ? t("字段历史") : label));
    if (!nested) row.append(": " + JSON.stringify(part));
    if (child.length === 2 && itemKey(child)) row.append(" ", traceLink("itemId", key, t("物品来源")));
    row.append(copyButton(t("路径"), () => pointer(child)), copyButton(t("值"), () => JSON.stringify(part)));
    if (!nested) return row;
    const group = node("details");
    group.append(row);
    group.addEventListener("toggle", () => showFields(group, child, part), {once: true});
    return group;
  });
}

export function renderPartition(view, path, value) {
  view.scrollTop = 0;
  const actions = node("div", "", "timeline-tools");
  actions.append(copyButton(t("路径"), () => pointer(path)), copyButton(t("值"), () => JSON.stringify(value)));
  if (path[0] === "dnExt" || !hasFields(value)) {
    view.replaceChildren(actions, JSON.stringify(value, null, 2));
    return;
  }
  const fields = node("div", "", "timeline-tree");
  const raw = node("div");
  raw.hidden = true;
  showFields(fields, path, value);
  const toggle = actionButton(t("查看完整 JSON"), () => {
    fields.hidden = !fields.hidden;
    raw.hidden = !fields.hidden;
    if (!raw.hidden && !raw.hasChildNodes()) raw.textContent = JSON.stringify(value, null, 2);
    toggle.textContent = fields.hidden ? t("返回字段列表") : t("查看完整 JSON");
  }, "row-link");
  actions.prepend(toggle);
  view.replaceChildren(actions, fields, raw);
}

function valueCell(path, value) {
  if (value === undefined) return cell(t("不存在"), "muted");
  const raw = JSON.stringify(value);
  const td = cell("");
  if (raw.length <= 96 && !hasFields(value)) {
    td.append(node("span", raw, "mono"), copyButton(t("值"), () => raw));
    return td;
  }
  const details = node("details");
  details.append(node("summary", raw.length > 48 ? raw.slice(0, 48) + "…" : raw, "mono"));
  details.addEventListener("toggle", () => {
    const view = node("div", "", "jsonview");
    renderPartition(view, path, value);
    details.append(view);
  }, {once: true});
  td.append(details);
  return td;
}

function changeRow({path, before, after}, active) {
  const key = itemKey(path);
  const label = pointer(path);
  const field = cell("", "mono");
  field.append(traceLink("path", label, label), copyButton(t("路径"), () => label));
  if (key) field.append(traceLink("itemId", key, t("物品来源"), "row-link timeline-item"));
  const delta = cell("—", "muted");
  if (before === undefined) delta.textContent = t("新增");
  else if (after === undefined) delta.textContent = t("移除");
  else if (Number.isSafeInteger(before) && Number.isSafeInteger(after)) {
    const diff = BigInt(after) - BigInt(before);
    delta.textContent = (diff > 0 ? "+" : "") + numberFormat.format(diff);
    delta.className = diff > 0 ? "timeline-gain" : "timeline-loss";
  }
  const row = tableRow(field, valueCell(path, before), valueCell(path, after), delta);
  row.dataset.trace = "path";
  row.dataset.value = label;
  row.classList.toggle("active", active);
  return row;
}

function showChanges(result, changes, omitted, filter) {
  if (omitted.length) result.append(node("p", t("{partitions} 分区的变更明细不完整。", {partitions: omitted.join(t("、"))}), "feedback amber"));
  if (!changes.length) {
    result.append(node("p", t("没有可显示的字段变化。"), "muted"));
    return;
  }
  const matches = ({path}) => {
    const key = itemKey(path);
    if (filter.itemId && (key === filter.itemId || key === filter.itemField)) return true;
    if (filter.path) {
      const name = pointer(path);
      return name === filter.path || name.startsWith(filter.path + "/") || filter.path.startsWith(name + "/");
    }
    return false;
  };
  if (filter.path || filter.itemId) changes.sort((a, b) => Number(matches(b)) - Number(matches(a)));
  const table = node("table", "", "timeline-changes");
  table.setAttribute("aria-label", t("状态变化"));
  const header = table.createTHead().insertRow();
  for (const text of [t("字段或物品"), t("之前"), t("之后"), t("增减")]) header.append(node("th", text));
  result.append(table);
  appendPages(table.createTBody(), changes, change => changeRow(change, matches(change)), result);
}

function showEvidence(result, {event, battle, rules, rewards}, filter) {
  const fields = node("dl", "", "timeline-facts");
  for (const [key, value] of Object.entries(battle?.facts ?? {})) {
    const text = typeof value === "boolean" ? (value ? t("是") : t("否")) : typeof value === "number" ? numberFormat.format(value) : value;
    const pair = node("div");
    pair.append(node("dt", t(key)), node("dd", text));
    fields.append(pair);
  }
  if (fields.childElementCount) result.append(fields);
  if (rules.length) {
    const list = node("ul", "", "timeline-rules");
    for (const rule of rules) list.append(node("li", rule));
    result.append(node("h3", t("命中规则")), list);
  } else if (!event.snapshot) {
    result.append(node("p", t("本次操作未记录规则明细。"), "muted"));
  }
  if (event.rewardsTruncated) {
    result.append(node("p", t("奖励明细已截断，以下内容可能不完整。"), "feedback amber"));
  }
  if (!rewards.length) {
    if (event.phase === "finish") result.append(node("p", t("本次结算未记录奖励。"), "muted"));
    return;
  }
  result.append(node("h3", t("奖励来源 · {count} 条", {count: numberFormat.format(rewards.length)})));
  const groups = new Map();
  for (const {source, id, count, type} of rewards) {
    if (!groups.has(source)) {
      const group = node("div", "", "actions timeline-rewards");
      group.append(node("strong", t(source)));
      result.append(group);
      groups.set(source, group);
    }
    const button = traceLink("itemId", id, id + " × " + numberFormat.format(count) + " · " + type, "mono");
    button.classList.toggle("active", id === filter.itemId || type === filter.itemType);
    groups.get(source).append(button);
  }
}

function eventName(event) {
  if (event.phase) return (event.phase === "finish" ? t("战斗结算") : t("战斗开始")) + (event.stageId ? " · " + event.stageId : "");
  return event.endpoint || event.command || event.operation;
}

function eventTime(event) {
  return event.ts ? dateTime.format(event.ts * 1000) : t("时间未记录");
}

export function createTimelinePanel(player) {
  const list = latestRead();
  const detail = latestRead();
  const range = $("timelineRange");
  const rows = $("timelineList");
  const result = $("timelineResult");
  const from = $("timelineFrom");
  const scope = $("timelinePath");
  const source = $("timelineSource");
  const sources = new Map();
  const filters = $("timelineFilter");
  let filter = {};
  let items = [];
  let oldest;
  let index = -1;
  let mode = "event";
  let timer;

  function read(params) {
    const search = new URLSearchParams(params).toString();
    return get(playerPath(player.selection.uid, "/timeline" + (search ? "?" + search : "")));
  }

  function message(text = "", error = false) {
    $("timelineMessage").className = error ? "feedback error" : "muted";
    setText("timelineMessage", text);
  }

  function renderEvent(data) {
    const {event, changes} = data;
    message();
    if (event.snapshot) {
      result.append(node("p", t("此快照是新存档的起点。可切换到「当时状态」查看分区或字段。"), "feedback"));
    }
    if (!event.source) result.append(node("p", t("早期记录未保存操作来源，部分明细可能缺失。"), "muted"));
    if (event.origin) {
      const origin = node("p", t("代码位置") + " · ", "muted timeline-origin");
      origin.append(node("code", event.origin));
      result.append(origin);
    }
    if (event.partitions.length) {
      const parts = node("details", "", "timeline-parts");
      const title = event.snapshot ? t("快照分区") : t("涉及分区");
      const writers = event.partitions.some(key => typeof data.writers[key] === "string");
      parts.append(node("summary", title + " · " + numberFormat.format(event.partitions.length) + (writers ? " · " + t("最后写入位置") : "")));
      for (const key of event.partitions) {
        const link = traceLink("path", pointer([key]), key);
        const writer = data.writers[key];
        if (typeof writer === "string") {
          const line = node("div", "", "timeline-writer");
          line.append(link, node("code", writer, "muted"));
          parts.append(line);
        } else parts.append(link);
      }
      result.append(parts);
    }
    showEvidence(result, data, filter);
    if (event.snapshot && !changes.length) return;
    result.append(node("h3", t("状态变化 · {count} 处", {count: numberFormat.format(changes.length)})));
    showChanges(result, changes, event.omitted, filter);
  }

  function renderComparison(data) {
    message(t("#{from} 之后至 #{to}，按全部来源的 {events} 次操作计算，净变化 {changes} 处。", {
      from: data.from, to: data.to, events: numberFormat.format(data.events), changes: numberFormat.format(data.changes.length),
    }));
    showChanges(result, data.changes, data.omitted, {...filter, path: scope.value});
  }

  function renderSnapshot(data) {
    const {path} = data;
    message("#" + data.at + " · " + (data.exists ? pointer(path) : t("{path} 当时不存在", {path: pointer(path)})));
    result.append(traceLink("path", pointer(path), t("追溯此路径")));
    if (!data.exists) {
      result.append(copyButton(t("路径"), () => pointer(path)));
      return;
    }
    const view = node("div", "", "jsonview");
    view.tabIndex = 0;
    view.setAttribute("role", "region");
    view.setAttribute("aria-label", t("{path} 历史内容", {path: pointer(path)}));
    renderPartition(view, path, data.value);
    result.append(view);
  }

  function cancelDetail() {
    clearTimeout(timer);
    detail.invalidate();
    result.replaceChildren();
    message();
  }

  function loadDetail(defer = false) {
    cancelDetail();
    const event = items[index];
    if (!event || !player.active) return;
    const {seq} = event;
    let params = {seq};
    let render = renderEvent;
    if (mode === "compare") {
      setText("timelineTo", t("至 #{seq}", {seq}));
      if (!from.value) from.value = items[index - 1]?.seq || oldest;
      if (!from.validity.valid || BigInt(from.value) > BigInt(seq)) return message(t("请输入不大于终点序号的起始序号。"), true);
      params = {from: from.value, to: seq};
      if (scope.value) params.path = scope.value;
      render = renderComparison;
    } else if (mode === "partition") {
      if (!scope.value) {
        const key = event.partitions.find(key => !event.omitted.includes(key)) || event.partitions[0];
        scope.value = key ? pointer([key]) : $("timelinePaths").options[0]?.value || "";
      }
      if (!scope.value) return message(t("请选择分区或输入字段路径。"));
      params = {at: seq, path: scope.value};
      render = renderSnapshot;
    }
    message(t("正在读取…"));
    const request = () => detail.run(() => read(params), render, error => message(t("{error} 可刷新时间轴后重选。", {error}), true));
    if (defer) timer = setTimeout(request, 140);
    else request();
  }

  function select(next, defer = false) {
    if (!items[next]) return;
    const previous = rows.children[items.length - 1 - index];
    if (previous) {
      previous.removeAttribute("aria-current");
      previous.tabIndex = -1;
    }
    index = next;
    const event = items[index];
    if (/^[0-9]+$/.test(from.value) && BigInt(from.value) > BigInt(event.seq)) from.value = "";
    const current = rows.children[items.length - 1 - index];
    current.tabIndex = 0;
    current.setAttribute("aria-current", "true");
    if (current.offsetTop < rows.scrollTop) rows.scrollTop = current.offsetTop;
    else if (current.offsetTop + current.offsetHeight > rows.scrollTop + rows.clientHeight) {
      rows.scrollTop = current.offsetTop + current.offsetHeight - rows.clientHeight;
    }
    $("timelinePrev").disabled = index === 0;
    $("timelineNext").disabled = index === items.length - 1;
    const label = "#" + event.seq + " · " + eventName(event);
    range.value = index;
    range.setAttribute("aria-valuetext", label + t("，") + eventTime(event));
    setText("timelineCurrent", label);
    const meta = $("timelineMeta");
    meta.replaceChildren(node("span", sources.get(event.source) || t("来源未记录"), "badge blue"),
      node("span", eventTime(event)), traceLink("operation", String(event.op), event.operation + " (" + event.op + ")"),
      node("span", event.durability));
    for (const name of [event.endpoint, event.command]) {
      if (name && name !== eventName(event)) meta.append(traceLink("operation", name, name));
    }
    if (event.auxiliary) meta.append(node("span", t("辅助写入 {count} 行", {count: numberFormat.format(event.auxiliary)})));
    loadDetail(defer);
  }

  function setMode(next) {
    mode = next;
    $("timelineInspect").hidden = mode === "event";
    $("timelineCompare").hidden = from.disabled = mode !== "compare";
    scope.required = mode === "partition";
    scope.placeholder = mode === "compare" ? t("留空比较全部字段") : t("例如 /status 或 /status/gold");
    setText("timelineRead", mode === "compare" ? t("比较") : t("查看"));
    for (const button of $("timelineModes").children) button.setAttribute("aria-pressed", String(button.dataset.mode === mode));
    if (items.length) loadDetail();
  }

  function entry(event, i) {
    const button = actionButton("", () => select(i));
    button.tabIndex = -1;
    button.setAttribute("aria-controls", "timelineDetail");
    const count = !event.changeCount && event.auxiliary
      ? t("辅助写入") : t("{count} 处", {count: numberFormat.format(event.changeCount || 0)});
    const partial = event.omitted.length || event.rewardsTruncated;
    button.append(node("span", "#" + event.seq + " · " + eventTime(event), "muted"),
      node("strong", eventName(event)), node("span", sources.get(event.source) || t("来源未记录"), "muted"),
      node("span", event.snapshot ? t("快照起点") : partial ? count + " · " + t("缺明细") : count, partial ? "badge warn" : "muted"));
    return button;
  }

  function renderList(data, preferred) {
    if (!sources.size) {
      currencies = new Set(data.walletFields);
      for (const [value, label] of data.sources) {
        const title = t(label);
        sources.set(value, title);
        source.add(new Option(title, value));
      }
    }
    filter.itemField = data.itemField;
    filter.itemType = data.itemType;
    oldest = data.oldest;
    items = data.items.reverse();
    const filtered = [sources.get(filter.source), filter.itemId && t("物品或资源 {id}", {id: filter.itemId}),
      filter.operation && t("操作 {name}", {name: filter.operation}), filter.path].filter(Boolean).join(" · ");
    const status = [
      filtered && t("已筛选「{filter}」", {filter: filtered}),
      items.length ? t("{count} 条操作", {count: numberFormat.format(items.length)}) : filtered ? t("未找到匹配的操作") : t("暂无已提交的操作"),
      oldest && t("保留范围 #{oldest} 至 #{latest}", {oldest, latest: data.latest}),
      t("最多保留 {count} 条", {count: numberFormat.format(data.capacity)}),
    ];
    setText("timelineStatus", status.filter(Boolean).join(" · "));
    $("timelineWarning").hidden = !data.incomplete;
    if (!filtered) {
      const operations = new Set(items.flatMap(event => [event.operation, event.command, event.endpoint]).filter(Boolean));
      $("timelineOperations").replaceChildren(...Array.from(operations, op => new Option(op, op)));
    }
    const keys = new Set([...items.flatMap(event => event.partitions), ...player.detail.partitions]);
    keys.delete("dnExt");
    $("timelinePaths").replaceChildren(...Array.from(keys).sort().map(key => new Option(key, pointer([key]))));
    if (!items.length) return;
    $("timelineStarts").replaceChildren(...items.map(event => new Option(eventName(event), event.seq)));
    rows.replaceChildren(...items.map(entry).reverse());
    range.max = items.length - 1;
    range.disabled = items.length === 1;
    $("timelineBody").hidden = false;
    const match = items.findIndex(event => event.seq === preferred);
    select(match < 0 ? items.length - 1 : match);
  }

  function invalidate() {
    list.invalidate();
    cancelDetail();
  }

  function clearList() {
    invalidate();
    items = [];
    index = -1;
    rows.replaceChildren();
    $("timelineStarts").replaceChildren();
    $("timelineBody").hidden = $("timelineWarning").hidden = true;
    setText("timelineCurrent", "");
    setText("timelineMeta", "");
  }

  function load(preferred, showEvent = false) {
    if (!player.active || !player.selection.uid) return;
    clearList();
    const next = {};
    for (const [name, raw] of new FormData(filters)) {
      const value = name === "path" ? raw : raw.trim();
      if (value) next[name] = value;
    }
    if (filter.path !== next.path) scope.value = next.path || "";
    if (showEvent) setMode("event");
    filter = next;
    $("timelineStatus").className = "muted module-hint";
    setText("timelineStatus", t("正在读取时间轴…"));
    return list.run(() => read(filter), data => renderList(data, preferred), error => {
      $("timelineStatus").className = "feedback error module-hint";
      setText("timelineStatus", t("{error} 请刷新重试。", {error}));
    });
  }

  function applyFilter() {
    load(items[index]?.seq);
  }

  function jump() {
    $("timelineTitle").focus({preventScroll: true});
    $("timelineTitle").scrollIntoView({block: "start"});
  }

  function traceValue(kind, value) {
    filters.elements.namedItem(kind).value = value;
    if (kind === "path") scope.value = value;
    load(items[index]?.seq, true);
    jump();
  }

  function trace(event) {
    const target = event.target.closest("[data-trace]");
    if (!target || (target.tagName === "TR" && event.target.closest("details"))) return;
    event.preventDefault();
    traceValue(target.dataset.trace, target.dataset.value);
  }

  function resetFilter() {
    filter = {};
    filters.reset();
    $("timelineOperations").replaceChildren();
    $("timelinePaths").replaceChildren();
    scope.value = from.value = "";
  }

  function close() {
    clearList();
    resetFilter();
    $("playerTimeline").hidden = true;
    setText("timelineUid", "");
    setText("timelineStatus", "");
  }

  function open() {
    resetFilter();
    setText("timelineUid", "· UID " + player.selection.uid);
    $("playerTimeline").hidden = false;
    load(undefined, true);
  }

  $("timelineJump").addEventListener("click", jump);
  $("timelineRefresh").addEventListener("click", () => load());
  $("timelineClear").addEventListener("click", () => {
    resetFilter();
    load(items[index]?.seq, true);
    source.focus();
  });
  source.addEventListener("change", applyFilter);
  onSubmit("timelineFilter", applyFilter);
  $("partitionHistory").addEventListener("click", event => traceValue("path", pointer([event.currentTarget.dataset.key])));
  $("partitionView").addEventListener("click", trace);
  $("timelineDetail").addEventListener("click", trace);
  range.addEventListener("input", () => select(range.valueAsNumber, true));
  $("timelinePrev").addEventListener("click", () => select(index - 1));
  $("timelineNext").addEventListener("click", () => select(index + 1));
  rows.addEventListener("keydown", event => {
    const next = {ArrowUp: index + 1, ArrowDown: index - 1, Home: items.length - 1, End: 0}[event.key];
    if (next === undefined) return;
    event.preventDefault();
    select(next, true);
    rows.querySelector("[aria-current]").focus({preventScroll: true});
  });
  for (const button of $("timelineModes").children) {
    button.addEventListener("click", () => setMode(button.dataset.mode));
  }
  from.addEventListener("input", cancelDetail);
  scope.addEventListener("input", cancelDetail);
  onSubmit("timelineInspect", () => loadDetail());
  return {open, close, load, invalidate};
}
