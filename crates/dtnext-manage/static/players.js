import { get, handle, latestRead, post, runButton, session } from "./api.js";
import { createBackupPanel } from "./player-backup.js";
import { createMailPanel } from "./player-mail.js";
import { playerPath } from "./player-panel.js";
import { createTimelinePanel, renderPartition } from "./player-timeline.js";
import {
  $, actionCell, cell, confirmAction, formatBytes, numberFormat, onRow, onSubmit,
  renderRows, selectRow, setText, tableRow, toast,
} from "./ui.js";

export function createPlayerPage() {
  const view = {
    active: false,
    readonly: null,
    selection: {uid: null},
    detail: null,
    pendingPartition: null,
    refreshOnEnter: false,
    get writable() { return this.readonly === false; },
    canWrite, refresh,
  };
  const search = latestRead();
  const detail = latestRead();
  const partition = latestRead();
  const grantConfig = latestRead();
  const timeline = createTimelinePanel(view);
  const panels = [timeline, createBackupPanel(view), createMailPanel(view)];
  let grantTimer;

  function canWrite(selection) {
    return view.active && view.writable && selection === view.selection;
  }

  function invalidateSelection() {
    // 即使 UID 不变，离开页面或权限变化也会让之前的写入确认失效。
    view.selection = {uid: view.selection.uid};
    clearLuaGrant();
  }

  function setActive(active) {
    if (active === view.active) return;
    view.active = active;
    invalidateSelection();
    if (!active) {
      detail.invalidate();
      partition.invalidate();
      for (const panel of panels) panel.invalidate();
      if (search.pending) {
        search.invalidate();
        $("searchBtn").disabled = false;
        renderRows("playerRows", [], "可重新搜索此 UID");
      }
      return;
    }
    if (!view.selection.uid) return;
    if (view.refreshOnEnter) {
      openPlayer(view.selection.uid, false);
      return;
    }
    checkLuaGrant();
    for (const panel of panels) panel.load();
    if (view.pendingPartition) loadPartition(view.pendingPartition);
  }

  function syncBuilding() {
    $("buildingFastForward").hidden = !view.writable || !view.detail?.partitions?.includes("building");
  }

  function setReadonly(readonly) {
    if (view.readonly === readonly) return;
    view.readonly = readonly;
    invalidateSelection();
    $("saveImportForm").hidden = !view.writable;
    $("saveImportReadonly").hidden = readonly !== true;
    syncBuilding();
    for (const panel of panels) panel.syncControls?.();
    checkLuaGrant();
  }

  function reset() {
    setActive(false);
    setReadonly(null);
    closePlayer();
    $("searchForm").reset();
    $("saveImportForm").reset();
    $("saveImportStatus").hidden = true;
    setImportOpen(false);
    setText("playerCount", "");
    renderRows("playerRows", [], "输入 UID 以查找玩家");
  }

  function searchPlayers() {
    if (!view.active || search.pending) return;
    const query = new URLSearchParams({q: $("qInput").value.trim(), limit: "50"});
    closePlayer();
    setText("playerCount", "");
    renderRows("playerRows", [], "正在搜索…");
    $("searchBtn").disabled = true;
    return search.run(() => get("/players?" + query), (result) => {
      const rows = result.items.map((player) => {
        const tr = tableRow(actionCell(player.uid, "detailPanel"), cell(player.shard, "number"));
        tr.dataset.uid = player.uid;
        return tr;
      });
      renderRows("playerRows", rows, "没有匹配的玩家");
      const shown = result.truncated ? "显示 " + rows.length + " 条，" : "";
      setText("playerCount", shown + "共 " + numberFormat.format(result.total) + " 条");
    }, (message) => {
      renderRows("playerRows", [], "搜索失败，请重试");
      toast(message, true);
    }, () => { $("searchBtn").disabled = false; });
  }

  function closePlayer(focus = false) {
    const previous = selectRow("playerRows", "uid", null);
    detail.invalidate();
    partition.invalidate();
    view.pendingPartition = null;
    view.refreshOnEnter = false;
    view.selection = {uid: null};
    view.detail = null;
    $("detailPanel").hidden = true;
    setText("partitionView", "");
    for (const panel of panels) panel.close();
    clearLuaGrant();
    if (focus) (previous || $("qInput")).focus();
  }

  function showPlayer(player, focus) {
    partition.invalidate();
    view.pendingPartition = null;
    view.refreshOnEnter = false;
    view.selection = {uid: player.uid};
    view.detail = player;
    $("saveImportUid").value = player.uid;
    $("detailPanel").hidden = false;
    clearLuaGrant();
    checkLuaGrant();
    setText("detailUid", player.uid);
    setText("detailShard", player.shard);
    setText("detailVersion", player.version);
    setText("partitionMeta", "");
    $("partitionHistory").hidden = true;
    setText("partitionView", "选择分区以查看内容");
    renderPartitions(player.partitions || []);
    syncBuilding();
    setText("buildingFastForwardStatus", "");
    $("buildingFastForwardButton").disabled = false;
    for (const panel of panels) panel.open();
    selectRow("playerRows", "uid", player.uid);
    if (focus) $("playerDetailTitle").focus();
  }

  function openPlayer(uid, focus = true) {
    if (!view.active) return;
    if (view.selection.uid && uid !== view.selection.uid) closePlayer();
    return detail.run(() => get(playerPath(uid)), player => showPlayer(player, focus));
  }

  function refresh(uid) {
    if (uid !== view.selection.uid) return;
    view.refreshOnEnter = true;
    if (view.active) return openPlayer(uid, false);
  }

  const partitionGroups = [
    ["账号与社交", ["status", "social", "nameCard", "avatar", "setting", "birthday"]],
    ["干员与物资", ["troop", "inventory", "consumable", "gacha", "skin", "shop"]],
    ["基建", ["building", "diyPreset"]],
    ["关卡与进度", ["dungeon", "story", "mission", "medal", "activity", "rlv2", "sandbox", "campaign", "tower"]],
    ["邮件与通知", ["mail", "mailbox", "pushFlags"]],
  ];
  const groupByPartition = new Map(partitionGroups.flatMap(([label, keys]) => keys.map((key) => [key, label])));

  function renderPartitions(partitions) {
    const entries = [...partitionGroups.map(([name]) => name), "其他分区"].flatMap((name) => {
      const keys = partitions.filter((key) => (groupByPartition.get(key) || "其他分区") === name);
      if (!keys.length) return [];
      const heading = document.createElement("li");
      heading.className = "partition-group muted";
      heading.textContent = name;
      return [heading, ...keys.map(partitionButton)];
    });
    if (!entries.length) {
      const li = document.createElement("li");
      li.className = "muted";
      li.textContent = "暂无分区";
      entries.push(li);
    }
    $("partitionList").replaceChildren(...entries);
  }

  function partitionButton(key) {
    const li = document.createElement("li");
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = key;
    button.dataset.key = key;
    button.setAttribute("aria-pressed", "false");
    li.append(button);
    return li;
  }

  function loadPartition(button) {
    const {uid} = view.selection;
    if (!uid) return;
    view.pendingPartition = button;
    if (!view.active) return;
    const key = button.dataset.key;
    for (const item of $("partitionList").querySelectorAll("button")) {
      item.setAttribute("aria-pressed", String(item === button));
    }
    setText("partitionMeta", key);
    $("partitionHistory").hidden = key === "dnExt";
    $("partitionHistory").dataset.key = key;
    setText("partitionView", "正在读取分区…");
    const path = playerPath(uid, "/partitions/" + encodeURIComponent(key));
    return partition.run(() => get(path), (data) => {
      if (data.textPreview !== undefined) setText("partitionView", data.textPreview || "（空内容）");
      else renderPartition($("partitionView"), [key], data.json);
      setText("partitionMeta", key + " · " + formatBytes(data.rawLen));
    }, message => setText("partitionView", message), () => { view.pendingPartition = null; });
  }

  async function fastForwardBuilding() {
    const selection = view.selection;
    const {uid} = selection;
    const deltaTime = $("buildingDelta").valueAsNumber;
    const button = $("buildingFastForwardButton");
    const currentPlayer = view.detail;
    const isCurrent = () => view.detail === currentPlayer;
    if (!uid || button.disabled || !canWrite(selection) || !Number.isInteger(deltaTime) ||
        deltaTime < 1 || deltaTime > 86400) return;
    button.disabled = true;
    const path = playerPath(uid, "/building/fast-forward");
    const send = body => post(path, body);
    function stillWritable() {
      if (canWrite(selection)) return true;
      if (isCurrent()) setText("buildingFastForwardStatus", "已取消");
      return false;
    }
    let submitted = false;
    try {
      setText("buildingFastForwardStatus", "正在读取快进序号…");
      const preview = await send({deltaTime});
      if (!stillWritable()) return;
      if (preview.uid !== uid || preview.applied !== false || !Number.isSafeInteger(preview.serial)) {
        throw new Error("未收到有效的快进预览");
      }
      const confirmed = await confirmAction("基建快进",
        "将 UID " + uid + " 的基建推进 " + numberFormat.format(deltaTime) + " 秒。此操作会保存进度，不修改其他玩法时钟。",
        "确认快进", false);
      if (!stillWritable()) return;
      if (!confirmed) {
        setText("buildingFastForwardStatus", "已取消");
        return;
      }
      submitted = true;
      const result = await send({deltaTime, expectedSerial: preview.serial});
      if (!isCurrent()) return;
      if (result.uid !== uid || result.applied !== true || result.serial !== preview.serial + 1) {
        throw new Error("未收到有效的快进回执");
      }
      setText("buildingFastForwardStatus", "已快进 " + numberFormat.format(deltaTime) + " 秒，重新进入基建可刷新。");
      timeline.load();
      const building = $("partitionList").querySelector('button[data-key="building"]');
      if (building?.getAttribute("aria-pressed") === "true") void loadPartition(building);
    } catch (error) {
      if (!isCurrent()) return;
      handle(error, message => setText("buildingFastForwardStatus", submitted
        ? "未确认快进结果。请先查看基建进度，不要立即重复提交。"
        : message));
    } finally {
      if (isCurrent()) button.disabled = false;
    }
  }

  function setImportOpen(open) {
    $("saveImportToggle").setAttribute("aria-expanded", String(open));
    $("saveImportPanel").hidden = !open;
  }

  function importStatus(message, error = false) {
    const status = $("saveImportStatus");
    status.classList.toggle("error", error);
    status.textContent = message;
    status.hidden = false;
  }

  function importConfirmation(preview, file) {
    const action = preview.existed ? "覆盖存档" : "创建存档";
    const source = [preview.nickname, preview.sourceUid && ("官服 UID " + preview.sourceUid),
      preview.level != null && ("Lv." + preview.level)].filter(Boolean).join(" · ");
    const message = "目标私服 UID " + preview.uid + "\n来源 " + (source || file.name);
    return {action, message};
  }

  function importSave() {
    const uid = $("saveImportUid").value.trim();
    const file = $("saveImportFile").files[0];
    const selection = view.selection;
    const valid = () => canWrite(selection) && uid === $("saveImportUid").value.trim() &&
      file === $("saveImportFile").files[0];
    if (!uid || !file || !valid()) return;
    if (!session.hasCsrf) {
      importStatus("请重新登录管理控制台后再导入。", true);
      return;
    }
    return runButton("saveImportBtn", async () => {
      importStatus("正在读取预览…");
      const path = playerPath(uid, "/import-save?mode=");
      const preview = await post(path + "preview", file);
      const {action, message} = importConfirmation(preview, file);
      if (!valid() || !await confirmAction("确认" + action, message, action, preview.existed) || !valid()) {
        importStatus("已取消导入。");
        return;
      }
      importStatus("正在导入…");
      await post(path + (preview.existed ? "replace" : "create"), file);
      $("saveImportFile").value = "";
      importStatus("已导入到私服 UID " + uid + "。请重新登录游戏以加载存档。");
      await refresh(uid);
    }, message => importStatus(message || "导入失败", true));
  }

  function clearLuaGrant() {
    grantConfig.invalidate();
    clearTimeout(grantTimer);
    $("luaGrantPanel").hidden = $("luaGrantCode").hidden = true;
    $("luaGrantCode").value = "";
    $("luaGrantBtn").disabled = false;
    setText("luaGrantStatus", "");
  }

  function checkLuaGrant() {
    if (!canWrite(view.selection) || !view.selection.uid) return;
    return grantConfig.run(() => get("/config"), config => {
      $("luaGrantPanel").hidden = !config.luaConsoleWrite;
    });
  }

  async function issueLuaGrant() {
    const selection = view.selection;
    const button = $("luaGrantBtn");
    const code = $("luaGrantCode");
    if (!selection.uid || !canWrite(selection) || $("luaGrantPanel").hidden || button.disabled) return;
    button.disabled = true;
    try {
      const result = await post(playerPath(selection.uid, "/lua-console-grant"));
      if (selection !== view.selection) return;
      code.value = result.grantToken;
      code.hidden = false;
      code.focus();
      code.select();
      setText("luaGrantStatus", "仅限该 UID 调整一次龙门币，5 分钟内有效。请勿公开授权码。");
      clearTimeout(grantTimer);
      grantTimer = setTimeout(() => {
        code.value = "";
        code.hidden = true;
        setText("luaGrantStatus", "授权码已过期。");
      }, result.expiresIn * 1000);
    } catch (error) {
      if (selection === view.selection) handle(error);
    } finally {
      if (selection === view.selection) button.disabled = false;
    }
  }

  onSubmit("searchForm", searchPlayers);
  onSubmit("saveImportForm", importSave);
  onSubmit("buildingFastForward", fastForwardBuilding);
  onRow("playerRows", "uid", openPlayer);
  $("saveImportToggle").addEventListener("click", () => {
    setImportOpen($("saveImportPanel").hidden);
    if (!$("saveImportPanel").hidden && !$("saveImportForm").hidden) $("saveImportUid").focus();
  });
  $("closePlayerBtn").addEventListener("click", () => closePlayer(true));
  $("partitionList").addEventListener("click", (event) => {
    const button = event.target.closest("button[data-key]");
    if (button) loadPartition(button);
  });
  $("luaGrantBtn").addEventListener("click", issueLuaGrant);
  return {reset, setActive, setReadonly};
}
