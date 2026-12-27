import { post } from "./api.js";
import { createPlayerPanel, operationId, playerPath } from "./player-panel.js";
import {
  $, cell, confirmAction, formatBytes, formatDateTime, onSubmit, renderRows, setText, tableRow, toast,
} from "./ui.js";

export function createBackupPanel(player) {
  const backups = createPlayerPanel(player, "backupStatus", "ADMIN_BACKUP_CONFLICT", syncControls);
  let entries = [];

  function write(uid, data) {
    return post(playerPath(uid, "/backups"), data);
  }

  function syncControls() {
    const writable = player.writable && player.selection.uid !== null;
    $("backupForm").hidden = !writable;
    $("backupCreate").disabled = backups.busy;
    for (const button of $("backupRows").querySelectorAll("button")) {
      button.hidden = !writable;
      button.disabled = backups.busy || button.dataset.mismatch === "true";
    }
  }

  function close() {
    backups.invalidate();
    entries = [];
    $("playerBackups").hidden = true;
    $("backupRows").replaceChildren();
    $("backupForm").reset();
    setText("backupStatus", "");
  }

  function open() {
    close();
    const {uid} = player.selection;
    $("playerBackups").hidden = false;
    $("backupLabel").value = backups.pending(uid)?.label ?? "";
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
    return tableRow(cell(entry.label || "手动备份"), cell(formatDateTime(entry.createdAt)),
      cell(formatBytes(entry.size)), pack, actions);
  }

  function renderBackups(result) {
    entries = result.entries;
    const rows = result.entries.map(entry => renderEntry(entry, result.currentPackageHash));
    renderRows("backupRows", rows, "暂无备份");
    setText("backupStatus", result.entries.length + " / " + result.limit + " 个备份位。恢复需要一个空位留作自动备份。");
    syncControls();
  }

  function load() {
    return backups.load("/backups", renderBackups);
  }

  async function createBackup({uid}) {
    const label = $("backupLabel").value.trim();
    let create = backups.pending(uid);
    if (create && create.label !== label) {
      toast("上次创建未确认，请先用原备注重试：" + (create.label || "（空）"), true);
      $("backupLabel").value = create.label;
      return;
    }
    create ??= {action: "create", id: operationId(), label};
    const result = await backups.sendOnce(uid, "/backups", create);
    toast(result.alreadyCreated ? "已确认备份存在" : "已创建备份");
    if (uid === player.selection.uid) {
      $("backupForm").reset();
      load();
    }
  }

  async function deleteBackup(selection, entry) {
    const {uid} = selection;
    const approved = await confirmAction("删除备份", "UID：" + uid + "\n备份：" + (entry.label || "手动备份") +
      "\n创建时间：" + formatDateTime(entry.createdAt) + "\n只删除这份备份，不改变当前存档。", "删除备份", true);
    if (!approved || !player.canWrite(selection)) return;
    await write(uid, {action:"delete", id:entry.id});
    toast("备份已删除");
    if (uid === player.selection.uid) load();
  }

  function restoreSummary(preview) {
    const partitions = [["新增", preview.added], ["移除", preview.removed], ["改写", preview.changed]]
      .filter(([,keys]) => keys.length).map(([label, keys]) => label + "：" + keys.join("、")).join("\n");
    return "UID：" + preview.uid + "\n备份：" + (preview.backup.label || "手动备份") +
      " · " + formatDateTime(preview.backup.createdAt) + "\n" + partitions +
      "\n请先退出客户端。恢复会自动保留当前存档，不会回退邮件、社交或支付记录。";
  }

  async function restoreBackup(selection, entry) {
    const {uid} = selection;
    const preview = await write(uid, {action:"preview", id:entry.id});
    if (!player.canWrite(selection)) return;
    if (preview.equal || !preview.canRestore) {
      toast(preview.equal ? "当前存档和这份备份一致" : "请先腾出一个备份位", !preview.equal);
      return;
    }
    const summary = restoreSummary(preview);
    if (!await confirmAction("恢复玩家存档", summary, "恢复存档", true) || !player.canWrite(selection)) return;
    const result = await write(uid, {action:"restore", id:entry.id, guard:preview.guard});
    toast(result.applied ? "存档已恢复，已保留恢复前备份" : "无需恢复");
    await player.refresh(uid);
  }

  function onAction(event) {
    const button = event.target.closest("button[data-action]");
    if (!button || button.disabled) return;
    const entry = entries.find((item) => item.id === button.dataset.id);
    if (!entry) return;
    backups.run(selection => button.dataset.action === "delete"
      ? deleteBackup(selection, entry)
      : restoreBackup(selection, entry), load);
  }

  $("backupRefresh").addEventListener("click", load);
  onSubmit("backupForm", () => backups.run(createBackup, load));
  $("backupRows").addEventListener("click", onAction);
  return {open, close, load, syncControls, invalidate: backups.invalidate};
}
