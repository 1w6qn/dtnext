import { t } from "../i18n.js";
import { post } from "../api.js";
import { createPlayerPanel, operationId, playerPath } from "./panel.js";
import {
  $, actionButton, cell, confirmAction, formatBytes, formatDateTime, node, numberFormat, onSubmit, renderRows, setText, tableRow, toast,
} from "../ui.js";

function backupLabel(entry) {
  return entry.rescue ? t("恢复前自动备份") : entry.label || t("手动备份");
}

export function createBackupPanel(player) {
  const backups = createPlayerPanel(player, "backupStatus", "ADMIN_BACKUP_CONFLICT", syncControls);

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

  function renderEntry(entry, currentPackageHash) {
    const actions = cell("");
    const group = node("div", "", "actions");
    const compatible = entry.packageHash === currentPackageHash;
    const run = action => backups.run(selection => action(selection, entry), load);
    const preview = actionButton(t("预览恢复"), () => run(restoreBackup));
    preview.dataset.mismatch = String(!compatible);
    group.append(preview, actionButton(t("删除"), () => run(deleteBackup)));
    actions.append(group);
    const pack = cell(compatible ? t("匹配") : t("需切回原包"));
    pack.append(node("code", entry.packageHash ?? t("无内容包")));
    return tableRow(cell(backupLabel(entry)), cell(formatDateTime(entry.createdAt)),
      cell(formatBytes(entry.size)), pack, actions);
  }

  function renderBackups(result) {
    const rows = result.entries.map(entry => renderEntry(entry, result.currentPackageHash));
    renderRows("backupRows", rows, t("暂无备份"));
    setText("backupStatus", t("{used} / {limit} 个备份位。恢复需要一个空位留作自动备份。", {
      used: numberFormat.format(result.entries.length), limit: numberFormat.format(result.limit),
    }));
    syncControls();
  }

  function load() {
    return backups.load("/backups", renderBackups);
  }

  async function createBackup({uid}) {
    const label = $("backupLabel").value.trim();
    let create = backups.pending(uid);
    if (create && create.label !== label) {
      toast(t("上次创建未确认，请先用原备注重试：{label}", {label: create.label || t("（空）")}), true);
      $("backupLabel").value = create.label;
      return;
    }
    create ??= {action: "create", id: operationId(), label};
    const result = await backups.sendOnce(uid, "/backups", create);
    toast(result.alreadyCreated ? t("已确认备份存在") : t("已创建备份"));
    if (uid === player.selection.uid) {
      $("backupForm").reset();
      load();
    }
  }

  async function deleteBackup(selection, entry) {
    const {uid} = selection;
    const approved = await confirmAction(t("删除备份"), t("UID：{uid}\n备份：{label}\n创建时间：{time}\n只删除这份备份，不改变当前存档。", {
      uid, label: backupLabel(entry), time: formatDateTime(entry.createdAt),
    }), t("删除备份"), true);
    if (!approved || !player.canWrite(selection)) return;
    await write(uid, {action:"delete", id:entry.id});
    toast(t("备份已删除"));
    if (uid === player.selection.uid) load();
  }

  function restoreSummary(preview) {
    const partitions = [[t("新增"), preview.added], [t("移除"), preview.removed], [t("改写"), preview.changed]]
      .filter(([,keys]) => keys.length).map(([label, keys]) => label + t("：") + keys.join(t("、"))).join("\n");
    return t("UID：{uid}\n备份：{label} · {time}\n{partitions}\n请先退出客户端。恢复会自动保留当前存档，不会回退邮件、社交或支付记录。", {
      uid: preview.uid, label: backupLabel(preview.backup), time: formatDateTime(preview.backup.createdAt), partitions,
    });
  }

  async function restoreBackup(selection, entry) {
    const {uid} = selection;
    const preview = await write(uid, {action:"preview", id:entry.id});
    if (!player.canWrite(selection)) return;
    if (preview.equal || !preview.canRestore) {
      toast(preview.equal ? t("当前存档和这份备份一致") : t("请先腾出一个备份位"), !preview.equal);
      return;
    }
    const summary = restoreSummary(preview);
    if (!await confirmAction(t("恢复玩家存档"), summary, t("恢复存档"), true) || !player.canWrite(selection)) return;
    const result = await write(uid, {action:"restore", id:entry.id, guard:preview.guard});
    toast(result.applied ? t("存档已恢复，已保留恢复前备份") : t("无需恢复"));
    await player.refresh(uid);
  }

  $("backupRefresh").addEventListener("click", load);
  onSubmit("backupForm", () => backups.run(createBackup, load));
  return {open, close, load, syncControls, invalidate: backups.invalidate};
}
