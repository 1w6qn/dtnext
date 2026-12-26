"use strict";

const playerMail = (() => {
  const inbox = playerPage.panelReader("mailStatus");
  const view = {offset: 0, next: 0, busy: false, editing: null, pending: new Map()};

  function mailPath(uid, action) {
    return "/players/" + encodeURIComponent(uid) + "/mails/" + action;
  }

  function syncControls() {
    const {uid} = playerPage.selection;
    const pending = uid && view.pending.has(uid);
    $("mailCompose").hidden = !playerPage.writable || !uid;
    $("mailForm").hidden = Boolean(pending);
    $("mailRetry").hidden = !pending;
    $("mailRetryBtn").disabled = view.busy;
    $("mailPreview").disabled = view.busy;
    $("mailEditCancel").hidden = view.editing === null;
    $("mailEditCancel").disabled = view.busy;
    setText("mailComposeTitle", view.editing === null ? "撰写定向邮件／补发道具" : "编辑邮件 #" + view.editing);
    setText("mailPreview", view.editing === null ? "预览邮件" : "预览修改");
  }

  function setBusy(busy) {
    view.busy = busy;
    syncControls();
  }

  function resetForm() {
    view.editing = null;
    $("mailForm").reset();
    syncControls();
  }

  function startEdit(entry) {
    if (view.busy || view.pending.has(playerPage.selection.uid) || !playerPage.canWrite(playerPage.selection)) return;
    view.editing = entry.id;
    $("mailSubject").value = entry.subject;
    $("mailContent").value = entry.content;
    $("mailDays").value = Math.max(1, Math.min(90, Math.round((entry.expiresAt - entry.createdAt) / 86400)));
    $("mailItems").value = entry.items.map(item => item.id + " " + item.count).join("\n");
    $("mailCompose").open = true;
    syncControls();
    $("mailSubject").focus();
    $("mailCompose").scrollIntoView({block: "nearest"});
  }

  async function revoke(entry) {
    const selection = playerPage.selection;
    if (view.busy || view.pending.has(selection.uid) || !playerPage.canWrite(selection)) return;
    setBusy(true);
    try {
      if (!await confirmAction("撤回邮件 #" + entry.id, entry.subject + "\n只有未领取的邮件可撤回，附件不会发放。", "确认撤回", true) ||
          !playerPage.canWrite(selection)) return;
      await playerPage.postJson(mailPath(selection.uid, "revoke"), {id: entry.id});
      toast("邮件已撤回 · #" + entry.id);
      if (selection === playerPage.selection) {
        if (view.editing === entry.id) resetForm();
        // 撤回一页最后一封时，不留在空页。
        if ($("mailRows").childElementCount <= 1) view.offset = Math.max(0, view.offset - view.next);
        load();
      }
    } catch (error) {
      handle(error);
      if (selection === playerPage.selection) load();
    } finally {
      setBusy(false);
    }
  }

  function close() {
    inbox.invalidate();
    $("operatorMail").hidden = true;
    $("mailCompose").open = false;
    resetForm();
    $("mailRows").replaceChildren();
    setText("mailStatus", "");
    $("mailPrev").disabled = $("mailNext").disabled = true;
  }

  function open() {
    close();
    view.offset = 0;
    $("operatorMail").hidden = false;
    syncControls();
    load();
  }

  function entryActions(entry) {
    const actions = document.createElement("div");
    actions.className = "actions";
    for (const [enabled, label, perform] of [
      [entry.editable, "编辑", startEdit],
      [entry.revocable, "撤回", revoke],
    ]) {
      if (!enabled) continue;
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = label;
      button.addEventListener("click", () => perform(entry));
      actions.append(button);
    }
    return actions;
  }

  function renderEntry(entry) {
    const details = document.createElement("details");
    const summary = document.createElement("summary");
    const body = document.createElement("p");
    const meta = document.createElement("p");
    summary.textContent = "#" + entry.id + " · " + entry.subject + " · " +
      (entry.expired ? "已过期" : entry.received ? "已领取" : "未领取");
    body.textContent = entry.content || "（无正文）";
    meta.className = "muted";
    meta.textContent = (entry.from || "系统") + " · " + catalogTime(entry.createdAt) +
      (entry.expiresAt > 0 ? " · 截止 " + catalogTime(entry.expiresAt) : "") +
      (entry.items.length ? " · 附件：" + entry.items.map(item => item.id + " × " + item.count).join("、") : "");
    details.append(summary, body, meta);
    if (playerPage.writable && (entry.editable || entry.revocable)) {
      details.append(entryActions(entry));
    }
    return details;
  }

  function renderInbox(data, offset) {
    const nodes = data.entries.map(renderEntry);
    $("mailRows").replaceChildren(...nodes);
    setText("mailStatus", nodes.length ? "共 " + data.total + " 封 · 第 " + (offset + 1) + "–" + (offset + nodes.length) + " 封" : "暂无已入箱邮件");
    view.next = data.limit;
    $("mailPrev").disabled = offset === 0;
    $("mailNext").disabled = offset + data.limit >= data.total;
  }

  async function load() {
    const read = inbox.begin();
    if (!read) return;
    const {offset} = view;
    $("mailRows").replaceChildren();
    $("mailPrev").disabled = $("mailNext").disabled = true;
    setText("mailStatus", "正在读取邮箱…");
    try {
      const data = await request(mailPath(read.uid, "inbox?offset=" + offset));
      if (!read.current()) return;
      renderInbox(data, offset);
    } catch (error) {
      read.failed(error);
    }
  }

  async function send(uid, pending) {
    try {
      const editing = pending.id !== undefined;
      const receipt = await playerPage.postJson(mailPath(uid, editing ? "update" : "send"), pending);
      view.pending.delete(uid);
      toast((receipt.alreadySent ? "已确认此前操作" : editing ? "邮件已更新" : "邮件已发送") + " · #" + receipt.id);
      if (uid === playerPage.selection.uid) {
        resetForm();
        view.offset = 0;
        load();
      }
    } catch (error) {
      if (error.code === "ADMIN_MAIL_CONFLICT" || error.code === "ADMIN_INVALID_PARAM" || error.code === "ADMIN_NOT_FOUND") {
        view.pending.delete(uid);
      }
      handle(error);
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

  async function previewMail(event) {
    event.preventDefault();
    const selection = playerPage.selection;
    const {uid} = selection;
    if (!uid || view.busy || !playerPage.canWrite(selection) || view.pending.has(uid)) return;
    const items = readAttachments();
    if (!items) return;
    const editing = view.editing;
    const draft = {
      subject: $("mailSubject").value,
      content: $("mailContent").value,
      expireDays: Number($("mailDays").value),
      items,
    };
    setBusy(true);
    try {
      const preview = await playerPage.postJson(mailPath(uid, "preview"), {draft});
      if (!playerPage.canWrite(selection)) return;
      const summary = draftSummary(preview.draft);
      const isEdit = editing !== null;
      const message = isEdit ? "替换 #" + editing + "，重新计算有效期。\n" + summary : summary;
      if (!await confirmAction(isEdit ? "确认编辑邮件" : "确认发送定向邮件", message,
        isEdit ? "保存修改" : "发送邮件", false) || !playerPage.canWrite(selection)) return;
      const pending = {draft, key: playerPage.operationId(), digest: preview.digest};
      if (isEdit) pending.id = editing;
      view.pending.set(uid, pending);
      await send(uid, pending);
    } catch (error) {
      handle(error);
    } finally {
      setBusy(false);
    }
  }

  async function retry() {
    const selection = playerPage.selection;
    const {uid} = selection;
    const pending = view.pending.get(uid);
    if (!pending || view.busy || !playerPage.canWrite(selection)) return;
    setBusy(true);
    try {
      await send(uid, pending);
    } finally {
      setBusy(false);
    }
  }

  function bind() {
    $("mailRefresh").addEventListener("click", load);
    $("mailPrev").addEventListener("click", () => {
      view.offset = Math.max(0, view.offset - view.next);
      load();
    });
    $("mailNext").addEventListener("click", () => {
      view.offset += view.next;
      load();
    });
    $("mailForm").addEventListener("submit", previewMail);
    $("mailEditCancel").addEventListener("click", resetForm);
    $("mailRetryBtn").addEventListener("click", retry);
  }

  return {bind, open, close, load, syncControls};
})();
