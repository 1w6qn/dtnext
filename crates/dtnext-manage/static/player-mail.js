import { post } from "./api.js";
import { createPlayerPanel, operationId, playerPath } from "./player-panel.js";
import { $, actionButton, confirmAction, formatDateTime, node, onSubmit, pager, setText, toast } from "./ui.js";

export function createMailPanel(player) {
  const inbox = createPlayerPanel(player, "mailStatus", "ADMIN_MAIL_CONFLICT", syncControls);
  const pages = pager("mail", load);
  let editing = null;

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
    $("mailStampField").hidden = true;
    $("mailStamp").replaceChildren();
    syncControls();
  }

  function startEdit(entry) {
    if (inbox.busy || inbox.pending(player.selection.uid) || !player.canWrite(player.selection)) return;
    editing = entry.id;
    $("mailSender").value = entry.senderId;
    $("mailStampField").hidden = !entry.collectionId;
    $("mailStamp").replaceChildren();
    if (entry.collectionId) {
      $("mailStamp").append(new Option(entry.collectionId, entry.collectionId), new Option("取消盖戳后可修改原文和附件", ""));
    }
    $("mailSubject").value = entry.subject;
    $("mailContent").value = entry.content;
    $("mailDays").value = Math.max(1, Math.min(90, Math.round((entry.expiresAt - entry.createdAt) / 86400)));
    $("mailItems").value = entry.items.map(item =>
      item.id + " " + item.count + (item.expiresAt == null ? "" : " " + item.expiresAt)).join("\n");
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
    if ($("mailRows").childElementCount <= 1) pages.back();
    load();
  }

  function clearEntries() {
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

  function attachmentLabel(item) {
    const title = item.name && item.name !== item.id ? item.name + " [" + item.id + "]" : item.id;
    return title + " × " + item.count + (item.expiresAt > 0 ? "（截止 " + formatDateTime(item.expiresAt) + "）" : "");
  }

  function renderEntry(entry) {
    const details = node("details");
    const summary = "#" + entry.id + " · " + entry.subject + " · " +
      (entry.expired ? "已过期" : entry.received ? "已领取" : entry.claim?.expired ? "附件已过期" : "未领取");
    const meta = (entry.from || "系统") + " · " + formatDateTime(entry.createdAt) +
      (entry.expiresAt > 0 ? " · 邮件截止 " + formatDateTime(entry.expiresAt) : "") +
      (entry.claim?.deadline && entry.claim.deadline !== entry.expiresAt ? " · 领取截止 " + formatDateTime(entry.claim.deadline) : "") +
      (entry.claim?.error ? " · " + entry.claim.error : "") +
      (entry.items.length ? " · 附件：" + entry.items.map(attachmentLabel).join("、") : "");
    details.append(node("summary", summary), node("p", entry.content || "（无正文）"), node("p", meta, "muted"));
    if (entry.editable || entry.revocable) {
      const actions = node("div", "", "actions");
      actions.hidden = !player.writable;
      if (entry.editable) actions.append(actionButton("编辑", () => startEdit(entry)));
      if (entry.revocable) actions.append(actionButton("撤回", () => inbox.run(selection => revoke(selection, entry), load)));
      details.append(actions);
    }
    return details;
  }

  function renderInbox(data) {
    const {offset} = pages;
    const nodes = data.entries.map(renderEntry);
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
      if (fields.length < 2 || fields.length > 3 || !/^\d+$/.test(fields[1])) {
        toast("附件每行填写物品 ID、数量和可选的独立过期时间", true);
        return null;
      }
      const item = {id: fields[0], count: Number(fields[1])};
      if (fields.length === 3) {
        const time = fields[2];
        item.expiresAt = /^-?\d+$/.test(time) ? Number(time) :
          /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)$/i.test(time) ? Math.floor(Date.parse(time) / 1000) : NaN;
        if (!Number.isSafeInteger(item.expiresAt)) {
          toast("附件过期时间请填写 Unix 秒或带时区的 RFC 3339 时间", true);
          return null;
        }
      }
      items.push(item);
    }
    return items;
  }

  function draftSummary(normalized) {
    const attachments = normalized.items.map(attachmentLabel).join("、");
    return "目标 UID：" + normalized.uid + "\n发件人：" + normalized.senderId +
      (normalized.collectionId ? "\n原生盖戳：" + normalized.collectionId : "") +
      "\n标题：" + normalized.subject + "\n有效期：" + normalized.expireDays + " 天" +
      "\n附件：" + (attachments || "无") + "\n正文：" + (normalized.content || "无");
  }

  async function previewMail(selection) {
    const {uid} = selection;
    if (inbox.pending(uid)) return;
    const items = readAttachments();
    if (!items) return;
    const editId = editing;
    const draft = {
      senderId: $("mailSender").value,
      collectionId: $("mailStamp").value,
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

  $("mailRefresh").addEventListener("click", load);
  onSubmit("mailForm", () => inbox.run(previewMail));
  $("mailEditCancel").addEventListener("click", resetForm);
  $("mailRetryBtn").addEventListener("click", () => inbox.run(retry));
  return {open, close, load, syncControls, invalidate: inbox.invalidate};
}
