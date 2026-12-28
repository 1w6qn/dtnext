import { get, latestRead } from "./api.js";
import { playerPath } from "./player-panel.js";
import { $, cell, numberFormat, onSubmit, setText, tableRow, toast } from "./ui.js";

const dateTime = new Intl.DateTimeFormat("zh-CN", {dateStyle: "short", timeStyle: "medium"});
const currencies = new Set([
  "gold", "androidDiamond", "iosDiamond", "diamondShard", "hggShard", "lggShard", "classicShard",
  "socialPoint", "practiceTicket", "recruitLicense", "instantFinishTicket", "gachaTicket",
  "tenGachaTicket", "classicGachaTicket", "classicTenGachaTicket", "ap",
]);

function itemKey([partition, key]) {
  if (partition === "inventory" || partition === "consumable" || (partition === "status" && currencies.has(key))) return key;
}

function itemId(key) {
  if (key === "gold") return "4001";
  if (key === "diamondShard") return "4003";
  return key;
}

function node(tag, text = "", className = "") {
  const el = document.createElement(tag);
  el.className = className;
  el.textContent = text;
  return el;
}

function pointer(path) {
  return "/" + path.map(key => key.replaceAll("~", "~0").replaceAll("/", "~1")).join("/");
}

function copyButton(label, read) {
  const button = node("button", "复制" + label, "row-link timeline-copy");
  button.type = "button";
  button.addEventListener("click", async event => {
    event.preventDefault();
    event.stopPropagation();
    const text = read();
    try {
      await navigator.clipboard.writeText(text);
      if (button.isConnected) toast("已复制" + label);
    } catch {
      if (button.isConnected) window.prompt("无法访问剪贴板，请手动复制" + label, text);
    }
  });
  return button;
}

function traceLink(field, value, label, className = "row-link mono") {
  const button = node("button", label, className);
  button.type = "button";
  button.dataset.trace = field;
  button.dataset.value = value;
  button.title = "追溯 " + value + " 的历史来源";
  button.setAttribute("aria-label", label + "，" + button.title);
  return button;
}

function appendPages(parent, entries, render, footer = parent) {
  const more = node("button", "", "row-link");
  more.type = "button";
  let offset = 0;
  function appendRows() {
    const focused = more === document.activeElement;
    const page = entries.slice(offset, offset + 50).map(render);
    more.remove();
    parent.append(...page);
    offset += page.length;
    if (offset < entries.length) {
      more.textContent = "继续显示（剩余 " + (entries.length - offset) + " 条）";
      footer.append(more);
    }
    if (focused) page[0].querySelector("button, summary").focus();
  }
  more.addEventListener("click", appendRows);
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
    row.append(traceLink("path", pointer(child), nested ? "字段历史" : label));
    if (!nested) row.append(": " + JSON.stringify(part));
    if (child.length === 2 && itemKey(child)) row.append(" ", traceLink("itemId", key, "物品来源"));
    row.append(copyButton("路径", () => pointer(child)), copyButton("值", () => JSON.stringify(part)));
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
  actions.append(copyButton("路径", () => pointer(path)), copyButton("值", () => JSON.stringify(value)));
  if (path[0] === "dnExt" || !hasFields(value)) {
    view.replaceChildren(actions, JSON.stringify(value, null, 2));
    return;
  }
  const toggle = node("button", "查看完整 JSON", "row-link");
  toggle.type = "button";
  const fields = node("div", "", "timeline-tree");
  const raw = node("div");
  raw.hidden = true;
  showFields(fields, path, value);
  toggle.addEventListener("click", () => {
    fields.hidden = !fields.hidden;
    raw.hidden = !fields.hidden;
    if (!raw.hidden && !raw.hasChildNodes()) raw.textContent = JSON.stringify(value, null, 2);
    toggle.textContent = fields.hidden ? "返回字段列表" : "查看完整 JSON";
  });
  actions.prepend(toggle);
  view.replaceChildren(actions, fields, raw);
}

function valueCell(path, value) {
  if (value === undefined) return cell("不存在", "muted");
  const raw = JSON.stringify(value);
  const td = cell("");
  if (raw.length <= 96 && !hasFields(value)) {
    td.append(node("span", raw, "mono"), copyButton("值", () => raw));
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
  field.append(traceLink("path", label, label), copyButton("路径", () => label));
  if (key) field.append(traceLink("itemId", key, "物品来源", "row-link timeline-item"));
  const delta = cell("—", "muted");
  if (before === undefined) delta.textContent = "新增";
  else if (after === undefined) delta.textContent = "移除";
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
  if (omitted.length) result.append(node("p", omitted.join("、") + " 分区的变更明细不完整。", "feedback amber"));
  if (!changes.length) {
    result.append(node("p", "没有可显示的字段变化。", "muted"));
    return;
  }
  const matches = ({path}) => {
    if (filter.itemId && itemId(itemKey(path)) === itemId(filter.itemId)) return true;
    if (filter.path) {
      const name = pointer(path);
      return name === filter.path || name.startsWith(filter.path + "/") || filter.path.startsWith(name + "/");
    }
    return false;
  };
  if (filter.path || filter.itemId) changes.sort((a, b) => Number(matches(b)) - Number(matches(a)));
  const table = node("table", "", "timeline-changes");
  table.setAttribute("aria-label", "状态变化");
  const header = table.createTHead().insertRow();
  for (const text of ["字段或物品", "之前", "之后", "增减"]) header.append(node("th", text));
  result.append(table);
  appendPages(table.createTBody(), changes, change => changeRow(change, matches(change)), result);
}

function showEvidence(result, data, item) {
  const {event, battle} = data;
  const rules = data.rules ?? battle?.rules ?? [];
  const rewards = data.rewards ?? battle?.rewards ?? [];
  const fields = node("dl", "", "timeline-facts");
  for (const [key, value] of Object.entries(battle?.facts ?? {})) {
    const text = typeof value === "boolean" ? (value ? "是" : "否") : value;
    const pair = node("div");
    pair.append(node("dt", key), node("dd", text));
    fields.append(pair);
  }
  if (fields.childElementCount) result.append(fields);
  if (rules.length) {
    const list = node("ul", "", "timeline-rules");
    for (const rule of rules) list.append(node("li", rule));
    result.append(node("h3", "命中规则"), list);
  } else if (!event.snapshot) {
    result.append(node("p", "本次操作未记录规则明细。", "muted"));
  }
  if (event.rewardsTruncated || battle?.truncated) {
    result.append(node("p", "奖励明细已截断，以下内容可能不完整。", "feedback amber"));
  }
  if (!rewards.length) {
    if (event.phase === "finish") result.append(node("p", "本次结算未记录奖励。", "muted"));
    return;
  }
  result.append(node("h3", "奖励来源 · " + rewards.length + " 条"));
  const groups = new Map();
  for (const {source, id, count, type} of rewards) {
    if (!groups.has(source)) {
      const group = node("div", "", "actions timeline-rewards");
      group.append(node("strong", source));
      result.append(group);
      groups.set(source, group);
    }
    const button = traceLink("itemId", id, id + " × " + numberFormat.format(count) + " · " + type, "mono");
    button.classList.toggle("active", itemId(id) === itemId(item));
    groups.get(source).append(button);
  }
}

function eventName(event) {
  if (event.phase) return (event.phase === "finish" ? "战斗结算" : "战斗开始") + (event.stageId ? " · " + event.stageId : "");
  return event.endpoint || event.command || event.operation;
}

function eventTime(event) {
  return event.ts ? dateTime.format(event.ts * 1000) : "时间未记录";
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
  const sources = new Map(Array.from(source.options).slice(1).map(option => [option.value, option.text]));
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
      result.append(node("p", "此快照是新存档的起点。可切换到「当时状态」查看分区或字段。", "feedback"));
    }
    if (!event.source) result.append(node("p", "早期记录未保存操作来源，部分明细可能缺失。", "muted"));
    if (event.origin) {
      const origin = node("p", "代码位置 · ", "muted timeline-origin");
      origin.append(node("code", event.origin));
      result.append(origin);
    }
    if (event.partitions.length) {
      const parts = node("details", "", "timeline-parts");
      const title = event.snapshot ? "快照分区" : "涉及分区";
      const writers = event.partitions.some(key => typeof data.writers?.[key] === "string");
      parts.append(node("summary", title + " · " + event.partitions.length + (writers ? " · 最后写入位置" : "")));
      for (const key of event.partitions) {
        const link = traceLink("path", pointer([key]), key);
        const writer = data.writers?.[key];
        if (typeof writer === "string") {
          const line = node("div", "", "timeline-writer");
          line.append(link, node("code", writer, "muted"));
          parts.append(line);
        } else parts.append(link);
      }
      result.append(parts);
    }
    showEvidence(result, data, filter.itemId);
    if (event.snapshot && !changes.length) return;
    result.append(node("h3", "状态变化 · " + changes.length + " 处"));
    showChanges(result, changes, event.omitted, filter);
  }

  function renderComparison(data) {
    message("#" + data.from + " 之后至 #" + data.to + "，按全部来源的 " + data.events + " 次操作计算，净变化 " + data.changes.length + " 处。");
    showChanges(result, data.changes, data.omitted, {...filter, path: scope.value});
  }

  function renderSnapshot(data) {
    const path = data.path ?? [data.partition];
    message("#" + data.at + " · " + pointer(path) + (data.exists ? "" : " 当时不存在"));
    result.append(traceLink("path", pointer(path), "追溯此路径"));
    if (!data.exists) {
      result.append(copyButton("路径", () => pointer(path)));
      return;
    }
    const view = node("div", "", "jsonview");
    view.tabIndex = 0;
    view.setAttribute("role", "region");
    view.setAttribute("aria-label", pointer(path) + " 历史内容");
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
      setText("timelineTo", "至 #" + seq);
      if (!from.value) from.value = items[index - 1]?.seq || oldest;
      if (!from.validity.valid || BigInt(from.value) > BigInt(seq)) return message("请输入不大于终点序号的起始序号。", true);
      params = {from: from.value, to: seq};
      if (scope.value) params.path = scope.value;
      render = renderComparison;
    } else if (mode === "partition") {
      if (!scope.value) {
        const key = event.partitions.find(key => !event.omitted.includes(key)) || event.partitions[0];
        scope.value = key ? pointer([key]) : $("timelinePaths").options[0]?.value || "";
      }
      if (!scope.value) return message("请选择分区或输入字段路径。");
      params = /^\/[^/~]+$/.test(scope.value)
        ? {at: seq, partition: scope.value.slice(1)}
        : {at: seq, path: scope.value};
      render = renderSnapshot;
    }
    message("正在读取…");
    const request = () => detail.run(() => read(params), render, error => message(error + " 可刷新时间轴后重选。", true));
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
    range.setAttribute("aria-valuetext", label + "，" + eventTime(event));
    setText("timelineCurrent", label);
    const meta = $("timelineMeta");
    meta.replaceChildren(node("span", sources.get(event.source) || "来源未记录", "badge blue"),
      node("span", eventTime(event)), traceLink("operation", String(event.op), event.operation + " (" + event.op + ")"),
      node("span", event.durability));
    for (const name of [event.endpoint, event.command]) {
      if (name && name !== eventName(event)) meta.append(traceLink("operation", name, name));
    }
    if (event.auxiliary) meta.append(node("span", "辅助写入 " + event.auxiliary + " 行"));
    loadDetail(defer);
  }

  function setMode(next) {
    mode = next;
    $("timelineInspect").hidden = mode === "event";
    $("timelineCompare").hidden = from.disabled = mode !== "compare";
    scope.required = mode === "partition";
    scope.placeholder = mode === "compare" ? "留空比较全部字段" : "例如 /status 或 /status/gold";
    setText("timelineRead", mode === "compare" ? "比较" : "查看");
    for (const button of $("timelineModes").children) button.setAttribute("aria-pressed", String(button.dataset.mode === mode));
    if (items.length) loadDetail();
  }

  function entry(event, i) {
    const button = node("button");
    button.type = "button";
    button.tabIndex = -1;
    button.setAttribute("aria-controls", "timelineDetail");
    const count = event.changeCount ? event.changeCount + " 处" : event.auxiliary ? "辅助写入" : "0 处";
    const partial = event.omitted.length || event.rewardsTruncated;
    button.append(node("span", "#" + event.seq + " · " + eventTime(event), "muted"),
      node("strong", eventName(event)), node("span", sources.get(event.source) || "来源未记录", "muted"),
      node("span", event.snapshot ? "快照起点" : partial ? count + " · 缺明细" : count, partial ? "badge warn" : "muted"));
    button.addEventListener("click", () => select(i));
    return button;
  }

  function renderList(data, preferred) {
    oldest = data.oldest;
    items = data.items.reverse();
    const bounds = oldest ? " · 保留范围 #" + oldest + " 至 #" + data.latest : "";
    const filtered = [sources.get(filter.source), filter.itemId && "物品或资源 " + filter.itemId,
      filter.operation && "操作 " + filter.operation, filter.path].filter(Boolean).join(" · ");
    const text = items.length ? items.length + " 条操作" : filtered ? "未找到匹配的操作" : "暂无已提交的操作";
    setText("timelineStatus", (filtered ? "已筛选「" + filtered + "」 · " : "") + text + bounds + " · 最多保留 " + data.capacity + " 条");
    $("timelineWarning").hidden = !data.incomplete;
    setText("timelineWarning", "部分记录缺少字段变化或奖励明细，追溯结果可能不完整。");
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
    setText("timelineStatus", "正在读取时间轴…");
    return list.run(() => read(filter), data => renderList(data, preferred), error => {
      $("timelineStatus").className = "feedback error module-hint";
      setText("timelineStatus", error + " 请刷新重试。");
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
