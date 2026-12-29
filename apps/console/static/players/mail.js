import { t } from "../i18n.js";
import { post } from "../api.js";
import { createPlayerPanel, operationId, playerPath } from "./panel.js";
import { $, actionButton, confirmAction, formatDateTime, node, numberFormat, onSubmit, pager, setText, toast } from "../ui.js";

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
    setText("mailComposeTitle", editing === null ? t("撰写定向邮件／补发道具") : t("编辑邮件 #{id}", {id: editing}));
    setText("mailPreview", editing === null ? t("预览邮件") : t("预览修改"));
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
      $("mailStamp").append(new Option(entry.collectionId, entry.collectionId), new Option(t("取消盖戳后可修改原文和附件"), ""));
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
    const approved = await confirmAction(t("撤回邮件 #{id}", {id: entry.id}),
      t("{subject}\n只有未领取的邮件可撤回，附件不会发放。", {subject: entry.subject}), t("确认撤回"), true);
    if (!approved || !player.canWrite(selection)) return;
    await post(playerPath(selection.uid, "/mails/revoke"), {id: entry.id});
    toast(t("邮件已撤回 · #{id}", {id: entry.id}));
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
    const itemLabel = title + " × " + numberFormat.format(item.count);
    return item.expiresAt > 0 ? t("{item}（截止 {time}）", {item: itemLabel, time: formatDateTime(item.expiresAt)}) : itemLabel;
  }

  function renderEntry(entry) {
    const details = node("details");
    const summary = "#" + entry.id + " · " + entry.subject + " · " +
      (entry.expired ? t("已过期") : entry.received ? t("已领取") : entry.claim?.expired ? t("附件已过期") : t("未领取"));
    const meta = [entry.from || t("系统"), formatDateTime(entry.createdAt)];
    if (entry.expiresAt > 0) meta.push(t("邮件截止 {time}", {time: formatDateTime(entry.expiresAt)}));
    if (entry.claim?.deadline && entry.claim.deadline !== entry.expiresAt) {
      meta.push(t("领取截止 {time}", {time: formatDateTime(entry.claim.deadline)}));
    }
    if (entry.claim?.error) meta.push(t(entry.claim.error));
    if (entry.items.length) meta.push(t("附件：{items}", {items: entry.items.map(attachmentLabel).join(t("、"))}));
    details.append(node("summary", summary), node("p", entry.content || t("（无正文）")), node("p", meta.join(" · "), "muted"));
    if (entry.editable || entry.revocable) {
      const actions = node("div", "", "actions");
      actions.hidden = !player.writable;
      if (entry.editable) actions.append(actionButton(t("编辑"), () => startEdit(entry)));
      if (entry.revocable) actions.append(actionButton(t("撤回"), () => inbox.run(selection => revoke(selection, entry), load)));
      details.append(actions);
    }
    return details;
  }

  function renderInbox(data) {
    const {offset} = pages;
    const nodes = data.entries.map(renderEntry);
    $("mailRows").replaceChildren(...nodes);
    setText("mailStatus", nodes.length ? t("共 {total} 封 · 第 {first}–{last} 封", {
      total: numberFormat.format(data.total), first: numberFormat.format(offset + 1), last: numberFormat.format(offset + nodes.length),
    }) : t("暂无已入箱邮件"));
    pages.update(data.total, data.limit);
  }

  function load() {
    clearEntries();
    setText("mailStatus", t("正在读取邮箱…"));
    return inbox.load("/mails/inbox?offset=" + pages.offset, renderInbox);
  }

  async function send(uid, pending) {
    const isEdit = pending.id !== undefined;
    const receipt = await inbox.sendOnce(uid, isEdit ? "/mails/update" : "/mails/send", pending);
    toast((receipt.alreadySent ? t("已确认此前操作") : isEdit ? t("邮件已更新") : t("邮件已发送")) + " · #" + receipt.id);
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
        toast(t("附件每行填写物品 ID、数量和可选的独立过期时间"), true);
        return null;
      }
      const item = {id: fields[0], count: Number(fields[1])};
      if (fields.length === 3) {
        const time = fields[2];
        item.expiresAt = /^-?\d+$/.test(time) ? Number(time) :
          /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)$/i.test(time) ? Math.floor(Date.parse(time) / 1000) : NaN;
        if (!Number.isSafeInteger(item.expiresAt)) {
          toast(t("附件过期时间请填写 Unix 秒或带时区的 RFC 3339 时间"), true);
          return null;
        }
      }
      items.push(item);
    }
    return items;
  }

  function draftSummary(normalized) {
    const attachments = normalized.items.map(attachmentLabel).join(t("、"));
    return [
      t("目标 UID：{uid}", {uid: normalized.uid}),
      t("发件人：{sender}", {sender: normalized.senderId}),
      normalized.collectionId && t("原生盖戳：{id}", {id: normalized.collectionId}),
      t("标题：{subject}", {subject: normalized.subject}),
      t("有效期：{days} 天", {days: normalized.expireDays}),
      t("附件：{items}", {items: attachments || t("无")}),
      t("正文：{content}", {content: normalized.content || t("无")}),
    ].filter(Boolean).join("\n");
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
    const message = isEdit ? t("替换 #{id}，重新计算有效期。\n{summary}", {id: editId, summary}) : summary;
    if (!await confirmAction(isEdit ? t("确认编辑邮件") : t("确认发送定向邮件"), message,
      isEdit ? t("保存修改") : t("发送邮件"), false) || !player.canWrite(selection)) return;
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
