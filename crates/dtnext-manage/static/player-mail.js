import { post } from "./api.js";
import { createPlayerPanel, operationId, playerPath } from "./player-panel.js";
import { $, confirmAction, formatDateTime, onSubmit, pager, setText, toast } from "./ui.js";

export function createMailPanel(player) {
  const inbox = createPlayerPanel(player, "mailStatus", "ADMIN_MAIL_CONFLICT", syncControls);
  const pages = pager("mail", load);
  let editing = null;
  let entries = [];

  function syncControls() {
    const {uid} = player.selection;
    const pending = Boolean(inbox.pending(uid));
    for (const actions of $("mailRows").querySelectorAll(".actions")) actions.hidden = !player.writable;
    $("mailCompose").hidden = !player.writable || !uid;
    $("mailForm").hidden = pending;
    $("mailRetry").hidden = !pending;
    $("mailRetryBtn").disabled = inbox.busy;
    $("mailPreview").disabled = inbox.busy;
    $("mailEditCancel").hidden = editing === null;
    $("mailEditCancel").disabled = inbox.busy;
    setText("mailComposeTitle", editing === null ? "撰写定向邮件／补发道具" : "编辑邮件 #" + editing);
    setText("mailPreview", editing === null ? "预览邮件" : "预览修改");
  }

  function resetForm() {
    editing = null;
    $("mailForm").reset();
    syncControls();
  }

  function startEdit(entry) {
    if (inbox.busy || inbox.pending(player.selection.uid) || !player.canWrite(player.selection)) return;
    editing = entry.id;
    $("mailSubject").value = entry.subject;
    $("mailContent").value = entry.content;
    $("mailDays").value = Math.max(1, Math.min(90, Math.round((entry.expiresAt - entry.createdAt) / 86400)));
    $("mailItems").value = entry.items.map(item => item.id + " " + item.count).join("\n");
    $("mailCompose").open = true;
    syncControls();
    $("mailSubject").focus();
    $("mailCompose").scrollIntoView({block: "nearest"});
  }

  async function revoke(selection, entry) {
    if (inbox.pending(selection.uid)) return;
    const approved = await confirmAction("撤回邮件 #" + entry.id,
      entry.subject + "\n只有未领取的邮件可撤回，附件不会发放。", "确认撤回", true);
    if (!approved || !player.canWrite(selection)) return;
    await post(playerPath(selection.uid, "/mails/revoke"), {id: entry.id});
    toast("邮件已撤回 · #" + entry.id);
    if (selection !== player.selection) return;
    if (editing === entry.id) resetForm();
    if (entries.length <= 1) pages.back();
    load();
  }

  function clearEntries() {
    entries = [];
    $("mailRows").replaceChildren();
    pages.disable();
  }

  function close() {
    inbox.invalidate();
    $("operatorMail").hidden = true;
    $("mailCompose").open = false;
    clearEntries();
    resetForm();
    setText("mailStatus", "");
  }

  function open() {
    close();
    pages.reset();
    $("operatorMail").hidden = false;
    load();
  }

  function entryActions(entry, index) {
    const actions = document.createElement("div");
    actions.className = "actions";
    actions.hidden = !player.writable;
    for (const [enabled, label, action] of [
      [entry.editable, "编辑", "edit"],
      [entry.revocable, "撤回", "revoke"],
    ]) {
      if (!enabled) continue;
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = label;
      button.dataset.action = action;
      button.dataset.index = index;
      actions.append(button);
    }
    return actions;
  }

  function onAction(event) {
    const button = event.target.closest("button[data-action]");
    if (!button) return;
    const entry = entries[button.dataset.index];
    if (button.dataset.action === "edit") startEdit(entry);
    else inbox.run(selection => revoke(selection, entry), load);
  }

  function renderEntry(entry, index) {
    const details = document.createElement("details");
    const summary = document.createElement("summary");
    const body = document.createElement("p");
    const meta = document.createElement("p");
    summary.textContent = "#" + entry.id + " · " + entry.subject + " · " +
      (entry.expired ? "已过期" : entry.received ? "已领取" : "未领取");
    body.textContent = entry.content || "（无正文）";
    meta.className = "muted";
    meta.textContent = (entry.from || "系统") + " · " + formatDateTime(entry.createdAt) +
      (entry.expiresAt > 0 ? " · 截止 " + formatDateTime(entry.expiresAt) : "") +
      (entry.items.length ? " · 附件：" + entry.items.map(item => item.id + " × " + item.count).join("、") : "");
    details.append(summary, body, meta);
    if (entry.editable || entry.revocable) {
      details.append(entryActions(entry, index));
    }
    return details;
  }

  function renderInbox(data) {
    const {offset} = pages;
    entries = data.entries;
    const nodes = entries.map(renderEntry);
    $("mailRows").replaceChildren(...nodes);
    setText("mailStatus", nodes.length ? "共 " + data.total + " 封 · 第 " + (offset + 1) + "–" + (offset + nodes.length) + " 封" : "暂无已入箱邮件");
    pages.update(data.total, data.limit);
  }

  function load() {
    clearEntries();
    setText("mailStatus", "正在读取邮箱…");
    return inbox.load("/mails/inbox?offset=" + pages.offset, renderInbox);
  }

  async function send(uid, pending) {
    const isEdit = pending.id !== undefined;
    const receipt = await inbox.sendOnce(uid, isEdit ? "/mails/update" : "/mails/send", pending);
    toast((receipt.alreadySent ? "已确认此前操作" : isEdit ? "邮件已更新" : "邮件已发送") + " · #" + receipt.id);
    if (uid === player.selection.uid) {
      resetForm();
      pages.reset();
      load();
    }
  }

  function readAttachments() {
    const items = [];
    for (const line of $("mailItems").value.split("\n").map(line => line.trim()).filter(Boolean)) {
      const fields = line.split(/\s+/);
      if (fields.length !== 2 || !/^\d+$/.test(fields[1])) {
        toast("附件请按每行「物品ID 数量」填写", true);
        return null;
      }
      items.push({id: fields[0], count: Number(fields[1])});
    }
    return items;
  }

  function draftSummary(normalized) {
    const attachments = normalized.items.map(item => (item.name || item.id) + " [" + item.id + "] × " + item.count).join("、");
    return "目标 UID：" + normalized.uid + "\n标题：" + normalized.subject + "\n有效期：" + normalized.expireDays + " 天" +
      "\n附件：" + (attachments || "无") + "\n正文：" + (normalized.content || "无");
  }

  async function previewMail(selection) {
    const {uid} = selection;
    if (inbox.pending(uid)) return;
    const items = readAttachments();
    if (!items) return;
    const editId = editing;
    const draft = {
      subject: $("mailSubject").value,
      content: $("mailContent").value,
      expireDays: Number($("mailDays").value),
      items,
    };
    const preview = await post(playerPath(uid, "/mails/preview"), {draft});
    if (!player.canWrite(selection)) return;
    const summary = draftSummary(preview.draft);
    const isEdit = editId !== null;
    const message = isEdit ? "替换 #" + editId + "，重新计算有效期。\n" + summary : summary;
    if (!await confirmAction(isEdit ? "确认编辑邮件" : "确认发送定向邮件", message,
      isEdit ? "保存修改" : "发送邮件", false) || !player.canWrite(selection)) return;
    const pending = {draft, key: operationId(), digest: preview.digest};
    if (isEdit) pending.id = editId;
    await send(uid, pending);
  }

  function retry({uid}) {
    const pending = inbox.pending(uid);
    if (pending) return send(uid, pending);
  }

  $("mailRows").addEventListener("click", onAction);
  $("mailRefresh").addEventListener("click", load);
  onSubmit("mailForm", () => inbox.run(previewMail));
  $("mailEditCancel").addEventListener("click", resetForm);
  $("mailRetryBtn").addEventListener("click", () => inbox.run(retry));
  return {open, close, load, syncControls, invalidate: inbox.invalidate};
}
