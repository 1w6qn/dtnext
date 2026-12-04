"use strict";

const mailView = {revision: 0, offset: 0, next: 0, busy: false, pending: new Map()};

function mailPath(uid, action) {
  return "/players/" + encodeURIComponent(uid) + "/mails/" + action;
}

function syncMailCompose() {
  const {uid} = playerPage.selection;
  const pending = uid && mailView.pending.has(uid);
  $("mailCompose").hidden = !playerPage.writable || !uid;
  $("mailForm").hidden = Boolean(pending);
  $("mailRetry").hidden = !pending;
  $("mailRetryBtn").disabled = mailView.busy;
  $("mailPreview").disabled = mailView.busy;
}

function closeOperatorMail() {
  mailView.revision++;
  $("operatorMail").hidden = true;
  $("mailCompose").open = false;
  $("mailForm").reset();
  $("mailRows").replaceChildren();
  setText("mailStatus", "");
  $("mailPrev").disabled = $("mailNext").disabled = true;
}

function openOperatorMail() {
  closeOperatorMail();
  mailView.offset = 0;
  $("operatorMail").hidden = false;
  syncMailCompose();
  loadOperatorMail();
}

async function loadOperatorMail() {
  const visit = playerPage.visit;
  const {uid} = playerPage.selection;
  const {offset} = mailView;
  if (!visit || !uid) return;
  const revision = ++mailView.revision;
  const current = () => visit === playerPage.visit && revision === mailView.revision;
  $("mailRows").replaceChildren();
  $("mailPrev").disabled = $("mailNext").disabled = true;
  setText("mailStatus", "正在读取邮箱…");
  try {
    const data = await request(mailPath(uid, "inbox?offset=" + offset));
    if (!current()) return;
    const nodes = data.entries.map((entry) => {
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
      return details;
    });
    $("mailRows").replaceChildren(...nodes);
    setText("mailStatus", nodes.length ? "共 " + data.total + " 封 · 第 " + (offset + 1) + "–" + (offset + nodes.length) + " 封" : "暂无已入箱邮件");
    mailView.next = data.limit;
    $("mailPrev").disabled = offset === 0;
    $("mailNext").disabled = offset + data.limit >= data.total;
  } catch (error) {
    if (!current() || error.name === "AbortError") return;
    if (error.auth) handle(error);
    else setText("mailStatus", error.message);
  }
}

function mailOptions(body) {
  return {method: "POST", headers: {"Content-Type":"application/json"}, body: JSON.stringify(body)};
}

async function sendOperatorMail(uid, pending) {
  try {
    const receipt = await request(mailPath(uid, "send"), mailOptions(pending));
    mailView.pending.delete(uid);
    toast((receipt.alreadySent ? "已确认此前发送" : "邮件已发送") + " · #" + receipt.id);
    if (uid === playerPage.selection.uid) {
      $("mailForm").reset();
      mailView.offset = 0;
      loadOperatorMail();
    }
  } catch (error) {
    if (error.code === "ADMIN_MAIL_CONFLICT" || error.code === "ADMIN_INVALID_PARAM" || error.code === "ADMIN_NOT_FOUND") {
      mailView.pending.delete(uid);
    }
    handle(error);
  }
}

async function previewOperatorMail(event) {
  event.preventDefault();
  const selection = playerPage.selection;
  const {uid} = selection;
  if (!uid || mailView.busy || !playerPage.canWrite(selection) || mailView.pending.has(uid)) return;
  const items = [];
  for (const line of $("mailItems").value.split("\n").map(line => line.trim()).filter(Boolean)) {
    const fields = line.split(/\s+/);
    if (fields.length !== 2 || !/^\d+$/.test(fields[1])) {
      toast("附件请按每行「物品ID 数量」填写", true);
      return;
    }
    items.push({id: fields[0], count: Number(fields[1])});
  }
  const draft = {subject:$("mailSubject").value, content:$("mailContent").value, expireDays:Number($("mailDays").value), items};
  mailView.busy = true;
  syncMailCompose();
  try {
    const preview = await request(mailPath(uid, "preview"), mailOptions({draft}));
    if (!playerPage.canWrite(selection)) return;
    const normalized = preview.draft;
    const attachments = normalized.items.map(item => (item.name || item.id) + " [" + item.id + "] × " + item.count).join("、");
    const summary = "目标 UID：" + normalized.uid + "\n标题：" + normalized.subject + "\n有效期：" + normalized.expireDays + " 天" +
      "\n附件：" + (attachments || "无") + "\n正文：" + (normalized.content || "无");
    if (!await confirmAction("确认发送定向邮件", summary, "发送邮件", false) || !playerPage.canWrite(selection)) return;
    const key = Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, "0")).join("");
    const pending = {draft, key, digest:preview.digest};
    mailView.pending.set(uid, pending);
    await sendOperatorMail(uid, pending);
  } catch (error) {
    handle(error);
  } finally {
    mailView.busy = false;
    syncMailCompose();
  }
}

function bindOperatorMail() {
  $("mailRefresh").addEventListener("click", loadOperatorMail);
  $("mailPrev").addEventListener("click", () => {
    mailView.offset = Math.max(0, mailView.offset - mailView.next);
    loadOperatorMail();
  });
  $("mailNext").addEventListener("click", () => {
    mailView.offset += mailView.next;
    loadOperatorMail();
  });
  $("mailForm").addEventListener("submit", previewOperatorMail);
  $("mailRetryBtn").addEventListener("click", async () => {
    const selection = playerPage.selection;
    const {uid} = selection;
    const pending = mailView.pending.get(uid);
    if (!pending || mailView.busy || !playerPage.canWrite(selection)) return;
    mailView.busy = true;
    syncMailCompose();
    try { await sendOperatorMail(uid, pending); }
    finally { mailView.busy = false; syncMailCompose(); }
  });
}
