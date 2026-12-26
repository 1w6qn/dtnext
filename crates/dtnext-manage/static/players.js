"use strict";

const playerPage = (() => {
  const view = {
    visit: null,
    readonly: null,
    selection: {uid: null},
    playerRequest: 0,
    partitionRequest: 0,
    pendingPartition: null,
    refreshOnEnter: false,
    luaGrant: 0,
    hasBuilding: false,
  };

  function canWrite(selection) {
    return view.visit !== null && view.readonly === false && selection === view.selection;
  }

  function postJson(path, body) {
    return request(path, {
      method: "POST", headers: {"Content-Type": "application/json"}, body: JSON.stringify(body),
    });
  }

  function operationId() {
    return Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, "0")).join("");
  }

  // 页面切换使所有请求失效，同一页面的邮箱和备份各自只接收最后一次读取。
  function panelReader(status) {
    let revision = 0;

    function begin() {
      const visit = view.visit;
      const {uid} = view.selection;
      if (!visit || !uid) return null;
      const requestId = ++revision;
      const current = () => visit === view.visit && requestId === revision;
      function failed(error) {
        if (!current() || error.name === "AbortError") return;
        if (error.auth) handle(error);
        else setText(status, error.message);
      }
      return {uid, current, failed};
    }

    return {begin, invalidate() { revision++; }};
  }

  function invalidateSelection() {
    // 即使 UID 不变，离开页面或权限变化也会让之前的写入确认失效。
    view.selection = {uid: view.selection.uid};
    clearLuaGrant();
  }

  function setActive(active) {
    if (active === Boolean(view.visit)) return;
    view.visit = active ? Symbol("players") : null;
    invalidateSelection();
    if (!active) {
      if ($("searchBtn").disabled) {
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
    checkLuaGrant(view.selection.uid);
    playerBackups.load();
    playerMail.load();
    if (view.pendingPartition) loadPartition(view.pendingPartition);
  }

  function setReadonly(readonly) {
    const changed = view.readonly !== readonly;
    view.readonly = readonly;
    $("saveImportForm").hidden = readonly !== false;
    $("saveImportReadonly").hidden = readonly !== true;
    $("buildingFastForward").hidden = readonly !== false || !view.hasBuilding;
    playerMail.syncControls();
    playerBackups.syncControls();
    if (changed) {
      invalidateSelection();
      if (view.visit && view.selection.uid) checkLuaGrant(view.selection.uid);
    }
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

  async function searchPlayers(event) {
    event.preventDefault();
    const button = $("searchBtn");
    const visit = view.visit;
    if (!visit || button.disabled) return;
    const query = new URLSearchParams({ q: $("qInput").value.trim(), limit: "50" });
    closePlayer();
    setText("playerCount", "");
    renderRows("playerRows", [], "正在搜索…");
    button.disabled = true;
    try {
      const result = await request("/players?" + query);
      if (visit !== view.visit) return;
      const rows = result.items.map((player) => {
        const tr = tableRow(actionCell(player.uid, "detailPanel"), cell(player.shard, "number"));
        tr.dataset.uid = player.uid;
        return tr;
      });
      renderRows("playerRows", rows, "没有匹配的玩家");
      const shown = result.truncated ? "显示 " + rows.length + " 条，" : "";
      setText("playerCount", shown + "共 " + numberFormat.format(result.total) + " 条");
    } catch (error) {
      if (visit !== view.visit) return;
      if (!error.auth && error.name !== "AbortError") {
        renderRows("playerRows", [], "搜索失败，请重试");
      }
      handle(error);
    } finally {
      if (visit === view.visit) button.disabled = false;
    }
  }

  function closePlayer(focus = false) {
    const previous = selectRow("playerRows", "uid", null);
    view.playerRequest += 1;
    view.partitionRequest += 1;
    view.pendingPartition = null;
    view.refreshOnEnter = false;
    view.selection = {uid: null};
    view.hasBuilding = false;
    $("detailPanel").hidden = true;
    playerMail.close();
    playerBackups.close();
    clearLuaGrant();
    if (focus) (previous || $("qInput")).focus();
  }

  function showPlayer(player, focus) {
    view.pendingPartition = null;
    view.refreshOnEnter = false;
    view.selection = {uid: player.uid};
    view.partitionRequest += 1;
    $("saveImportUid").value = player.uid;
    $("detailPanel").hidden = false;
    clearLuaGrant();
    checkLuaGrant(player.uid);
    setText("detailUid", player.uid);
    setText("detailShard", player.shard);
    setText("detailVersion", player.version);
    setText("partitionMeta", "");
    setText("partitionView", "选择分区以查看内容");
    const partitions = player.partitions || [];
    renderPartitions(partitions);
    view.hasBuilding = partitions.includes("building");
    $("buildingFastForward").hidden = view.readonly !== false || !view.hasBuilding;
    setText("buildingFastForwardStatus", "");
    $("buildingFastForwardButton").disabled = false;
    playerBackups.open();
    playerMail.open();
    selectRow("playerRows", "uid", player.uid);
    if (focus) $("playerDetailTitle").focus();
  }

  async function openPlayer(uid, focus = true) {
    const visit = view.visit;
    if (!visit) return;
    if (view.selection.uid && uid !== view.selection.uid) closePlayer();
    const selection = ++view.playerRequest;
    const current = () => visit === view.visit && selection === view.playerRequest;
    try {
      const player = await request("/players/" + encodeURIComponent(uid));
      if (!current()) return;
      showPlayer(player, focus);
    } catch (error) {
      if (current()) handle(error);
    }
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

  async function loadPartition(button) {
    const visit = view.visit;
    if (!view.selection.uid) return;
    view.pendingPartition = button;
    if (!visit) return;
    const selection = ++view.partitionRequest;
    const current = () => visit === view.visit && selection === view.partitionRequest;
    const key = button.dataset.key;
    for (const item of $("partitionList").querySelectorAll("button")) {
      item.setAttribute("aria-pressed", String(item === button));
    }
    setText("partitionMeta", key);
    setText("partitionView", "正在读取分区…");
    try {
      const path = "/players/" + encodeURIComponent(view.selection.uid) + "/partitions/" + encodeURIComponent(key);
      const data = await request(path);
      if (!current()) return;
      setText("partitionView", data.json == null ? (data.textPreview || "（空内容）") : JSON.stringify(data.json, null, 2));
      setText("partitionMeta", key + " · " + formatBytes(data.rawLen));
    } catch (error) {
      if (!current()) return;
      if (error.auth || error.name === "AbortError") handle(error);
      else setText("partitionView", error.message);
    } finally {
      if (current()) view.pendingPartition = null;
    }
  }

  async function fastForwardBuilding(event) {
    event.preventDefault();
    const selection = view.selection;
    const {uid} = selection;
    const deltaTime = $("buildingDelta").valueAsNumber;
    const button = $("buildingFastForwardButton");
    const generation = view.playerRequest;
    const isCurrent = () => view.selection.uid === uid && view.playerRequest === generation;
    if (!uid || button.disabled || !canWrite(selection) || !Number.isInteger(deltaTime) ||
        deltaTime < 1 || deltaTime > 86400) return;
    button.disabled = true;
    const path = "/players/" + encodeURIComponent(uid) + "/building/fast-forward";
    const send = (body) => postJson(path, body);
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
      const partition = $("partitionList").querySelector('button[data-key="building"]');
      if (partition?.getAttribute("aria-pressed") === "true") void loadPartition(partition);
    } catch (error) {
      if (!isCurrent()) return;
      if (error.auth) handle(error);
      else if (error.name !== "AbortError") {
        setText("buildingFastForwardStatus", submitted
          ? "未确认快进结果。请先查看基建进度，不要立即重复提交。"
          : error.message);
      }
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

  async function importSave(event, hasCsrf) {
    event.preventDefault();
    const uid = $("saveImportUid").value.trim();
    const file = $("saveImportFile").files[0];
    const button = $("saveImportBtn");
    const selection = view.selection;
    const valid = () => canWrite(selection) && uid === $("saveImportUid").value.trim() &&
      file === $("saveImportFile").files[0];
    if (!uid || !file || button.disabled || !valid()) return;
    if (!hasCsrf()) {
      importStatus("请重新登录管理控制台后再导入。", true);
      return;
    }
    button.disabled = true;
    importStatus("正在读取预览…");
    try {
      const path = "/players/" + encodeURIComponent(uid) + "/import-save?mode=";
      const options = { method: "POST", headers: { "Content-Type": "application/json" }, body: file };
      const preview = await request(path + "preview", options);
      const {action, message} = importConfirmation(preview, file);
      if (!valid() || !await confirmAction("确认" + action, message, action, preview.existed) || !valid()) {
        importStatus("已取消导入。");
        return;
      }
      importStatus("正在导入…");
      await request(path + (preview.existed ? "replace" : "create"), options);
      $("saveImportFile").value = "";
      importStatus("已导入到私服 UID " + uid + "。请重新登录游戏以加载存档。");
      await refresh(uid);
    } catch (error) {
      if (error.auth || error.name === "AbortError") handle(error);
      else importStatus(error.message || "导入失败", true);
    } finally {
      button.disabled = false;
    }
  }

  function clearLuaGrant() {
    view.luaGrant++;
    $("luaGrantPanel").hidden = $("luaGrantCode").hidden = true;
    $("luaGrantCode").value = "";
    $("luaGrantBtn").disabled = false;
    setText("luaGrantStatus", "");
  }

  async function checkLuaGrant(uid) {
    if (view.readonly !== false) return;
    const marker = view.luaGrant;
    try {
      const config = await request("/config");
      if (marker === view.luaGrant && uid === view.selection.uid) $("luaGrantPanel").hidden = !config.luaConsoleWrite;
    } catch (error) {
      if (marker === view.luaGrant) handle(error);
    }
  }

  function bind(hasCsrf) {
    $("searchForm").addEventListener("submit", searchPlayers);
    $("saveImportToggle").addEventListener("click", () => {
      setImportOpen($("saveImportPanel").hidden);
      if (!$("saveImportPanel").hidden && !$("saveImportForm").hidden) $("saveImportUid").focus();
    });
    $("saveImportForm").addEventListener("submit", (event) => importSave(event, hasCsrf));
    $("playerRows").addEventListener("click", (event) => {
      const row = event.target.closest("tr[data-uid]");
      if (row) openPlayer(row.dataset.uid);
    });
    $("closePlayerBtn").addEventListener("click", () => closePlayer(true));
    $("buildingFastForward").addEventListener("submit", fastForwardBuilding);
    $("partitionList").addEventListener("click", (event) => {
      const button = event.target.closest("button[data-key]");
      if (button && view.selection.uid) loadPartition(button);
    });
    $("luaGrantBtn").addEventListener("click", async () => {
      const uid = view.selection.uid, marker = view.luaGrant;
      if (!uid || !canWrite(view.selection) || $("luaGrantPanel").hidden || $("luaGrantBtn").disabled) return;
      $("luaGrantBtn").disabled = true;
      try {
        const result = await request("/players/" + encodeURIComponent(uid) + "/lua-console-grant", {method:"POST"});
        if (marker !== view.luaGrant) return;
        $("luaGrantCode").value = result.grantToken;
        $("luaGrantCode").hidden = false;
        $("luaGrantCode").focus();
        $("luaGrantCode").select();
        setText("luaGrantStatus", "仅限该 UID 调整一次龙门币，5 分钟内有效。请勿公开授权码。");
        setTimeout(() => {
          if (marker !== view.luaGrant || $("luaGrantCode").value !== result.grantToken) return;
          $("luaGrantCode").value = "";
          $("luaGrantCode").hidden = true;
          setText("luaGrantStatus", "授权码已过期。");
        }, result.expiresIn * 1000);
      } catch (error) {
        if (marker === view.luaGrant) handle(error);
      } finally {
        if (marker === view.luaGrant) $("luaGrantBtn").disabled = false;
      }
    });
    playerMail.bind();
    playerBackups.bind();
  }

  function refresh(uid) {
    if (uid !== view.selection.uid) return;
    view.refreshOnEnter = true;
    if (view.visit) return openPlayer(uid, false);
  }

  return {
    bind, reset, setActive, setReadonly, canWrite, refresh,
    postJson, operationId, panelReader,
    get selection() { return view.selection; },
    get writable() { return view.readonly === false; },
  };
})();
