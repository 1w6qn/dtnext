"use strict";

const playerBackups = (() => {
  const list = playerPage.panelReader("backupStatus");
  const backups = {busy: false, pending: new Map(), entries: []};

  function backupPath(uid) {
    return "/players/" + encodeURIComponent(uid) + "/backups";
  }

  function write(uid, data) {
    return playerPage.postJson(backupPath(uid), data);
  }

  function syncControls() {
    const writable = playerPage.writable && playerPage.selection.uid !== null;
    $("backupForm").hidden = !writable;
    $("backupCreate").disabled = backups.busy;
    for (const button of $("backupRows").querySelectorAll("button")) {
      button.hidden = !writable;
      button.disabled = backups.busy || button.dataset.mismatch === "true";
    }
  }

  function close() {
    list.invalidate();
    backups.entries = [];
    $("playerBackups").hidden = true;
    $("backupRows").replaceChildren();
    $("backupForm").reset();
    setText("backupStatus", "");
  }

  function open() {
    close();
    const {uid} = playerPage.selection;
    $("playerBackups").hidden = false;
    $("backupLabel").value = backups.pending.get(uid)?.label ?? "";
    syncControls();
    load();
  }

  function backupButton(action, label, id) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = label;
    button.dataset.action = action;
    button.dataset.id = id;
    return button;
  }

  function renderEntry(entry, currentPackageHash) {
    const actions = document.createElement("td");
    const group = document.createElement("div");
    group.className = "actions";
    const compatible = entry.packageHash === currentPackageHash;
    const preview = backupButton("preview", "预览恢复", entry.id);
    preview.dataset.mismatch = String(!compatible);
    group.append(preview, backupButton("delete", "删除", entry.id));
    actions.append(group);
    const pack = cell(compatible ? "匹配" : "需切回原包");
    const hash = document.createElement("code");
    hash.textContent = entry.packageHash ?? "无内容包";
    pack.append(hash);
    return tableRow(cell(entry.label || "手动备份"), cell(catalogTime(entry.createdAt)),
      cell(formatBytes(entry.size)), pack, actions);
  }

  function renderBackups(result) {
    backups.entries = result.entries;
    const rows = result.entries.map(entry => renderEntry(entry, result.currentPackageHash));
    renderRows("backupRows", rows, "暂无备份");
    setText("backupStatus", result.entries.length + " / " + result.limit + " 个备份位。恢复需要一个空位留作自动备份。");
    syncControls();
  }

  async function load() {
    const read = list.begin();
    if (!read) return;
    try {
      const result = await request(backupPath(read.uid));
      if (read.current()) renderBackups(result);
    } catch (error) {
      read.failed(error);
    }
  }

  async function runBackup(work) {
    const selection = playerPage.selection;
    const {uid} = selection;
    if (!uid || !playerPage.canWrite(selection) || backups.busy) return;
    backups.busy = true;
    syncControls();
    try {
      await work(selection);
    } catch (error) {
      handle(error);
      if (uid === playerPage.selection.uid) load();
    } finally {
      backups.busy = false;
      syncControls();
    }
  }

  async function createBackup({uid}) {
    const label = $("backupLabel").value.trim();
    let create = backups.pending.get(uid);
    if (create && create.label !== label) {
      toast("上次创建未确认，请先用原备注重试：" + (create.label || "（空）"), true);
      $("backupLabel").value = create.label;
      return;
    }
    create ??= {action: "create", id: playerPage.operationId(), label};
    backups.pending.set(uid, create);
    try {
      const result = await write(uid, create);
      backups.pending.delete(uid);
      toast(result.alreadyCreated ? "已确认备份存在" : "已创建备份");
      if (uid === playerPage.selection.uid) {
        $("backupForm").reset();
        load();
      }
    } catch (error) {
      if (["ADMIN_BACKUP_CONFLICT", "ADMIN_NOT_FOUND", "ADMIN_INVALID_PARAM"].includes(error.code)) backups.pending.delete(uid);
      throw error;
    }
  }

  async function deleteBackup(selection, entry) {
    const {uid} = selection;
    const approved = await confirmAction("删除备份", "UID：" + uid + "\n备份：" + (entry.label || "手动备份") +
      "\n创建时间：" + catalogTime(entry.createdAt) + "\n只删除这份备份，不改变当前存档。", "删除备份", true);
    if (!approved || !playerPage.canWrite(selection)) return;
    await write(uid, {action:"delete", id:entry.id});
    toast("备份已删除");
    if (uid === playerPage.selection.uid) load();
  }

  function restoreSummary(preview) {
    const partitions = [["新增", preview.added], ["移除", preview.removed], ["改写", preview.changed]]
      .filter(([,keys]) => keys.length).map(([label, keys]) => label + "：" + keys.join("、")).join("\n");
    return "UID：" + preview.uid + "\n备份：" + (preview.backup.label || "手动备份") +
      " · " + catalogTime(preview.backup.createdAt) + "\n" + partitions +
      "\n请先退出客户端。恢复会自动保留当前存档，不会回退邮件、社交或支付记录。";
  }

  async function restoreBackup(selection, entry) {
    const {uid} = selection;
    const preview = await write(uid, {action:"preview", id:entry.id});
    if (!playerPage.canWrite(selection)) return;
    if (preview.equal || !preview.canRestore) {
      toast(preview.equal ? "当前存档和这份备份一致" : "请先腾出一个备份位", !preview.equal);
      return;
    }
    const summary = restoreSummary(preview);
    if (!await confirmAction("恢复玩家存档", summary, "恢复存档", true) || !playerPage.canWrite(selection)) return;
    const result = await write(uid, {action:"restore", id:entry.id, guard:preview.guard});
    toast(result.applied ? "存档已恢复，已保留恢复前备份" : "无需恢复");
    await playerPage.refresh(uid);
  }

  function onAction(event) {
    const button = event.target.closest("button[data-action]");
    if (!button || button.disabled) return;
    const entry = backups.entries.find((item) => item.id === button.dataset.id);
    if (!entry) return;
    runBackup(selection => button.dataset.action === "delete"
      ? deleteBackup(selection, entry)
      : restoreBackup(selection, entry));
  }

  function bind() {
    $("backupRefresh").addEventListener("click", load);
    $("backupForm").addEventListener("submit", (event) => {
      event.preventDefault();
      runBackup(createBackup);
    });
    $("backupRows").addEventListener("click", onAction);
  }

  return {bind, open, close, load, syncControls};
})();
