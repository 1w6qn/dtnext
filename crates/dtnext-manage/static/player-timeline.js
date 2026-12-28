import { get, latestRead } from "./api.js";
import { playerPath } from "./player-panel.js";
import { $, cell, numberFormat, onSubmit, setText, tableRow } from "./ui.js";

const dateTime = new Intl.DateTimeFormat("zh-CN", {dateStyle: "short", timeStyle: "medium"});
const currencies = new Set([
  "gold", "androidDiamond", "iosDiamond", "diamondShard", "hggShard", "lggShard", "classicShard",
  "socialPoint", "practiceTicket", "recruitLicense", "instantFinishTicket", "gachaTicket",
  "tenGachaTicket", "classicGachaTicket", "classicTenGachaTicket", "ap",
]);

function itemKey([partition, key]) {
  if (partition === "inventory" || partition === "consumable" || (partition === "status" && currencies.has(key))) return key;
}

function node(tag, text = "", className = "") {
  const el = document.createElement(tag);
  el.className = className;
  el.textContent = text;
  return el;
}

function itemLink(id, label, className = "row-link mono") {
  const button = node("button", label, className);
  button.type = "button";
  button.dataset.item = id;
  button.title = "追溯 " + id + " 的历史来源";
  button.setAttribute("aria-label", label + "，" + button.title);
  return button;
}

export function renderPartition(pre, partition, value) {
  if (!["inventory", "consumable", "status"].includes(partition) || !value || typeof value !== "object" || Array.isArray(value)) {
    pre.textContent = JSON.stringify(value, null, 2);
    return;
  }
  const json = document.createDocumentFragment();
  json.append("{");
  const keys = Object.keys(value);
  for (const [i, key] of keys.entries()) {
    const name = JSON.stringify(key);
    const label = itemKey([partition, key]) ? itemLink(key, name) : name;
    const content = JSON.stringify(value[key], null, 2).replaceAll("\n", "\n  ");
    json.append(i ? ",\n  " : "\n  ", label, ": " + content);
  }
  json.append(keys.length ? "\n}" : "}");
  pre.replaceChildren(json);
}

function valueCell(value) {
  if (value === undefined) return cell("不存在", "muted");
  const raw = JSON.stringify(value);
  if (raw.length <= 96) return cell(raw, "mono");
  const td = cell("");
  const details = node("details");
  details.append(node("summary", raw.slice(0, 48) + "…", "mono"));
  details.addEventListener("toggle", () => {
    details.append(node("pre", JSON.stringify(value, null, 2), "jsonview"));
  }, {once: true});
  td.append(details);
  return td;
}

function changeRow({path, before, after}, item) {
  const key = itemKey(path);
  const label = path.map(part => part || '""').join(" / ");
  const field = cell("", "mono");
  field.append(key ? itemLink(key, label) : label);
  const delta = cell("—", "muted");
  if (before === undefined) delta.textContent = "新增";
  else if (after === undefined) delta.textContent = "移除";
  else if (Number.isSafeInteger(before) && Number.isSafeInteger(after)) {
    const diff = BigInt(after) - BigInt(before);
    delta.textContent = (diff > 0 ? "+" : "") + numberFormat.format(diff);
    delta.className = diff > 0 ? "timeline-gain" : "timeline-loss";
  }
  const row = tableRow(field, valueCell(before), valueCell(after), delta);
  if (key) {
    row.dataset.item = key;
    row.classList.toggle("active", key === item);
  }
  return row;
}

function showChanges(result, changes, omitted, item) {
  if (omitted.length) result.append(node("p", "分区过大，已省略 " + omitted.join("、") + " 的变更。", "feedback amber"));
  if (!changes.length) {
    result.append(node("p", "没有可显示的字段变化。", "muted"));
    return;
  }
  if (item) changes.sort((a, b) => Number(itemKey(b.path) === item) - Number(itemKey(a.path) === item));
  const table = node("table", "", "timeline-changes");
  table.setAttribute("aria-label", "状态变化");
  const header = table.createTHead().insertRow();
  for (const text of ["字段或物品", "之前", "之后", "增减"]) header.append(node("th", text));
  const body = table.createTBody();
  const more = node("button");
  more.type = "button";
  let offset = 0;
  function appendRows() {
    const page = changes.slice(offset, offset + 50);
    body.append(...page.map(change => changeRow(change, item)));
    offset += page.length;
    more.hidden = offset === changes.length;
    more.textContent = "继续显示（剩余 " + (changes.length - offset) + " 条）";
  }
  more.addEventListener("click", appendRows);
  appendRows();
  result.append(table, more);
}

function showBattle(result, battle, item) {
  const fields = node("dl", "", "timeline-facts");
  for (const [key, value] of Object.entries(battle.facts)) {
    const text = typeof value === "boolean" ? (value ? "是" : "否") : value;
    const pair = node("div");
    pair.append(node("dt", key), node("dd", text));
    fields.append(pair);
  }
  result.append(fields, node("h3", "命中规则"));
  const rules = node("ul", "", "timeline-rules");
  for (const rule of battle.rules) rules.append(node("li", rule));
  result.append(battle.rules.length ? rules : node("p", "未记录命中规则", "muted"));
  if (!battle.rewards.length && battle.phase !== "finish") return;
  result.append(node("h3", "奖励分类"));
  if (!battle.rewards.length) result.append(node("p", "本次结算未记录奖励", "muted"));
  const groups = new Map();
  for (const {source, id, count, type} of battle.rewards) {
    if (!groups.has(source)) {
      const group = node("div", "", "actions timeline-rewards");
      group.append(node("strong", source));
      result.append(group);
      groups.set(source, group);
    }
    const button = itemLink(id, id + " × " + numberFormat.format(count) + " · " + type, "mono");
    button.classList.toggle("active", id === item);
    groups.get(source).append(button);
  }
}

function eventName(event) {
  if (event.phase) return (event.phase === "finish" ? "战斗结算" : "战斗开始") + (event.stageId ? " · " + event.stageId : "");
  return event.endpoint || event.operation;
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
  const partition = $("timelineKey");
  const field = $("timelineField");
  const query = $("timelineQuery");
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

  function renderEvent({event, changes, battle}) {
    message();
    if (battle) showBattle(result, battle, filter.itemId);
    result.append(node("h3", "状态变化 · " + changes.length + " 处"));
    showChanges(result, changes, event.omitted, filter.itemId);
  }

  function renderComparison(data) {
    message("#" + data.from + " 之后至 #" + data.to + "，包含此区间的全部 " + data.events + " 次操作，净变化 " + data.changes.length + " 处。");
    showChanges(result, data.changes, data.omitted, filter.itemId);
  }

  function renderSnapshot(data) {
    message("#" + data.at + " · " + data.partition + (data.exists ? "" : " 当时不存在"));
    if (!data.exists) return;
    const pre = node("pre", "", "jsonview");
    pre.tabIndex = 0;
    pre.setAttribute("aria-label", data.partition + " 历史内容");
    renderPartition(pre, data.partition, data.value);
    result.append(pre);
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
    $("timelineCompare").hidden = mode !== "compare";
    $("timelinePartition").hidden = mode !== "partition" || !partition.value;
    let params = {seq};
    let render = renderEvent;
    if (mode === "compare") {
      setText("timelineTo", "至 #" + seq);
      if (!from.value) from.value = items[index - 1]?.seq || oldest;
      if (!from.validity.valid || BigInt(from.value) > BigInt(seq)) return message("请输入不大于终点序号的起始序号。", true);
      params = {from: from.value, to: seq};
      render = renderComparison;
    } else if (mode === "partition") {
      if (!partition.value) return message("没有可查看的分区。");
      params = {at: seq, partition: partition.value};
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
    if (mode !== "partition" && event.partitions.length) {
      partition.value = event.partitions.find(key => !event.omitted.includes(key)) || event.partitions[0];
    }
    if (from.validity.valid && BigInt(from.value) > BigInt(event.seq)) from.value = "";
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
    setText("timelineMeta", [eventTime(event), event.phase && event.endpoint, event.operation + " (" + event.op + ")",
      event.durability, event.snapshot && "存档快照", event.partitions.join("、")].filter(Boolean).join(" · "));
    loadDetail(defer);
  }

  function setMode(next) {
    mode = next;
    for (const button of $("timelineModes").children) button.setAttribute("aria-pressed", String(button.dataset.mode === mode));
    if (items.length) loadDetail();
  }

  function entry(event, i) {
    const button = node("button");
    button.type = "button";
    button.tabIndex = -1;
    button.setAttribute("aria-controls", "timelineDetail");
    button.append(node("span", "#" + event.seq + " · " + eventTime(event), "muted"),
      node("strong", eventName(event)), node("span", event.changeCount + " 处", "muted"));
    button.addEventListener("click", () => select(i));
    return button;
  }

  function renderList(data, preferred) {
    oldest = data.oldest;
    items = data.items.reverse();
    const bounds = oldest ? " · 保留范围 #" + oldest + " 至 #" + data.latest : "";
    const filtered = filter.itemId ? "物品或资源 " + filter.itemId : filter.operation ? "操作 " + filter.operation : "";
    const text = items.length ? items.length + " 条操作" : filtered ? "未找到匹配的操作" : "暂无已提交的操作";
    setText("timelineStatus", (filtered ? "已筛选「" + filtered + "」 · " : "") + text + bounds + " · 最多保留 " + data.capacity + " 条");
    $("timelineWarning").hidden = !data.incomplete;
    setText("timelineWarning", "部分记录省略了物品或奖励明细，追溯结果可能不完整。");
    if (!items.length) return;
    if (!filtered) {
      const operations = new Set(items.map(event => event.operation));
      $("timelineOperations").replaceChildren(...Array.from(operations, op => new Option(op, op)));
    }
    const keys = new Set([...items.flatMap(event => event.partitions), ...player.detail.partitions]);
    keys.delete("dnExt");
    partition.replaceChildren(...Array.from(keys).sort().map(key => new Option(key, key)));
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
    from.value = "";
    rows.replaceChildren();
    partition.replaceChildren();
    $("timelineStarts").replaceChildren();
    $("timelineBody").hidden = $("timelineWarning").hidden = true;
    setText("timelineCurrent", "");
    setText("timelineMeta", "");
    setMode("event");
  }

  function load(preferred) {
    if (!player.active || !player.selection.uid) return;
    clearList();
    $("timelineStatus").className = "muted module-hint";
    setText("timelineStatus", "正在读取时间轴…");
    return list.run(() => read(filter), data => renderList(data, preferred), error => {
      $("timelineStatus").className = "feedback error module-hint";
      setText("timelineStatus", error + " 请刷新重试。");
    });
  }

  function syncFilter() {
    if (field.value === "operation") {
      query.placeholder = "选择或输入操作名";
      query.setAttribute("list", "timelineOperations");
    } else {
      query.placeholder = "例如 30012、gold、ap";
      query.removeAttribute("list");
    }
  }

  function applyFilter(value) {
    query.value = value;
    filter = value ? {[field.value]: value} : {};
    $("timelineClear").hidden = !value;
    load(items[index]?.seq);
  }

  function jump() {
    $("timelineTitle").focus({preventScroll: true});
    $("timelineTitle").scrollIntoView({block: "start"});
  }

  function trace(event) {
    const target = event.target.closest("[data-item]");
    if (!target || event.target.closest("details")) return;
    field.value = "itemId";
    syncFilter();
    applyFilter(target.dataset.item);
    jump();
  }

  function resetFilter() {
    filter = {};
    $("timelineFilter").reset();
    syncFilter();
    $("timelineOperations").replaceChildren();
    $("timelineClear").hidden = true;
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
    load();
  }

  $("timelineJump").addEventListener("click", jump);
  $("timelineRefresh").addEventListener("click", () => load());
  $("timelineClear").addEventListener("click", () => { applyFilter(""); query.focus(); });
  field.addEventListener("change", () => { syncFilter(); query.value = ""; query.focus(); });
  onSubmit("timelineFilter", () => applyFilter(query.value.trim()));
  $("partitionView").addEventListener("click", trace);
  result.addEventListener("click", trace);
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
  onSubmit("timelineCompare", () => loadDetail());
  partition.addEventListener("change", () => loadDetail());
  return {open, close, load, invalidate};
}
