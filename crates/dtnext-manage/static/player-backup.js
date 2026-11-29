"use strict";

const backups = {uid: null, revision: 0, busy: false, pending: new Map(), entries: []};

function backupPath(uid) {
  return "/players/" + encodeURIComponent(uid) + "/backups";
}

function backupWrite(uid, data) {
  return request(backupPath(uid), {
    method: "POST", headers: {"Content-Type": "application/json"}, body: JSON.stringify(data),
  });
}

function syncBackupControls() {
  const writable = state.readonly === false && backups.uid !== null;
  $("backupForm").hidden = !writable;
  $("backupCreate").disabled = backups.busy;
  for (const button of $("backupRows").querySelectorAll("button")) {
    button.hidden = !writable;
    button.disabled = backups.busy;
  }
}

function closeBackups() {
  backups.uid = null;
  backups.revision++;
  backups.entries = [];
  $("playerBackups").hidden = true;
  $("backupRows").replaceChildren();
  $("backupForm").reset();
  setText("backupStatus", "");
}

function openBackups(uid) {
  closeBackups();
  backups.uid = uid;
  $("playerBackups").hidden = false;
  $("backupLabel").value = backups.pending.get(uid)?.label ?? "";
  syncBackupControls();
  loadBackups();
}

function backupButton(action, label, id) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.dataset.action = action;
  button.dataset.id = id;
  return button;
}

async function loadBackups() {
  if (!backups.uid) return;
  const revision = ++backups.revision;
  try {
    const result = await request(backupPath(backups.uid));
    if (revision !== backups.revision) return;
    backups.entries = result.entries;
    const rows = result.entries.map((entry) => {
      const row = document.createElement("tr");
      const actions = document.createElement("td");
      const group = document.createElement("div");
      group.className = "actions";
      group.append(backupButton("preview", "预览恢复", entry.id), backupButton("delete", "删除", entry.id));
      actions.append(group);
      row.append(cell(entry.label || "手动备份"), cell(catalogTime(entry.createdAt)), cell(formatBytes(entry.size)), actions);
      return row;
    });
    $("backupRows").replaceChildren(...(rows.length ? rows : [rowMessage(4, "暂无备份")]));
    setText("backupStatus", result.entries.length + " / " + result.limit + " 个备份位。恢复需要一个空位留作自动备份。");
    syncBackupControls();
  } catch (error) {
    if (revision !== backups.revision || error.name === "AbortError") return;
    if (error.auth) handle(error);
    else setText("backupStatus", error.message);
  }
}

function backupId() {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, "0")).join("");
}

function stillOnBackup(uid) {
  return state.page === "players" && uid === backups.uid && state.readonly === false;
}

async function runBackup(work) {
  const uid = backups.uid;
  if (!uid || !stillOnBackup(uid) || backups.busy) return;
  backups.busy = true;
  syncBackupControls();
  try {
    await work(uid);
  } catch (error) {
    handle(error);
    if (uid === backups.uid) loadBackups();
  } finally {
    backups.busy = false;
    syncBackupControls();
  }
}

function bindBackups() {
  $("backupRefresh").addEventListener("click", loadBackups);
  $("backupForm").addEventListener("submit", (event) => {
    event.preventDefault();
    runBackup(async (uid) => {
      const label = $("backupLabel").value.trim();
      let create = backups.pending.get(uid);
      if (create && create.label !== label) {
        toast("上次创建未确认，请先用原备注重试：" + (create.label || "（空）"), true);
        $("backupLabel").value = create.label;
        return;
      }
      create ??= {action:"create", id:backupId(), label};
      backups.pending.set(uid, create);
      try {
        const result = await backupWrite(uid, create);
        backups.pending.delete(uid);
        toast(result.alreadyCreated ? "已确认备份存在" : "已创建备份");
        if (uid === backups.uid) {
          $("backupForm").reset();
          loadBackups();
        }
      } catch (error) {
        if (["ADMIN_BACKUP_CONFLICT", "ADMIN_NOT_FOUND", "ADMIN_INVALID_PARAM"].includes(error.code)) backups.pending.delete(uid);
        throw error;
      }
    });
  });
  $("backupRows").addEventListener("click", (event) => {
    const button = event.target.closest("button[data-action]");
    if (!button || button.disabled) return;
    const entry = backups.entries.find((item) => item.id === button.dataset.id);
    if (!entry) return;
    runBackup(async (uid) => {
      if (button.dataset.action === "delete") {
        const approved = await confirmAction("删除备份", "UID：" + uid + "\n备份：" + (entry.label || "手动备份") +
          "\n创建时间：" + catalogTime(entry.createdAt) + "\n只删除这份备份，不改变当前存档。", "删除备份", true);
        if (!approved || !stillOnBackup(uid)) return;
        await backupWrite(uid, {action:"delete", id:entry.id});
        toast("备份已删除");
        if (uid === backups.uid) loadBackups();
        return;
      }
      const preview = await backupWrite(uid, {action:"preview", id:entry.id});
      if (!stillOnBackup(uid)) return;
      if (preview.equal || !preview.canRestore) {
        toast(preview.equal ? "当前存档和这份备份一致" : "请先腾出一个备份位", !preview.equal);
        return;
      }
      const partitions = [["新增", preview.added], ["移除", preview.removed], ["改写", preview.changed]]
        .filter(([,keys]) => keys.length).map(([label, keys]) => label + "：" + keys.join("、")).join("\n");
      const summary = "UID：" + preview.uid + "\n备份：" + (preview.backup.label || "手动备份") +
        " · " + catalogTime(preview.backup.createdAt) + "\n" + partitions +
        "\n请先退出客户端。恢复会自动保留当前存档，不会回退邮件、社交或支付记录。";
      if (!await confirmAction("恢复玩家存档", summary, "恢复存档", true) || !stillOnBackup(uid)) return;
      const result = await backupWrite(uid, {action:"restore", id:entry.id, guard:preview.guard});
      toast(result.applied ? "存档已恢复，已保留恢复前备份" : "无需恢复");
      if (uid === backups.uid) await openPlayer(uid, false);
    });
  });
}
