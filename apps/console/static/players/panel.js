import { get, handle, latestRead, post } from "../api.js";
import { setText } from "../ui.js";

export function playerPath(uid, suffix = "") {
  return "/players/" + encodeURIComponent(uid) + suffix;
}

export function operationId() {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, "0")).join("");
}

export function createPlayerPanel(player, status, conflict, syncControls) {
  const list = latestRead();
  const pending = new Map();
  let busy = false;

  function load(path, render) {
    const {uid} = player.selection;
    if (!uid || !player.active) return;
    return list.run(() => get(playerPath(uid, path)), render, message => setText(status, message));
  }

  async function run(work, onFailure) {
    const selection = player.selection;
    if (busy || !selection.uid || !player.canWrite(selection)) return;
    busy = true;
    syncControls();
    try {
      await work(selection);
    } catch (error) {
      handle(error);
      if (selection.uid === player.selection.uid) onFailure?.();
    } finally {
      busy = false;
      syncControls();
    }
  }

  // 回执未知时按 UID 保留原请求和幂等编号，直到成功或收到明确拒绝。
  async function sendOnce(uid, path, body) {
    pending.set(uid, body);
    try {
      const result = await post(playerPath(uid, path), body);
      pending.delete(uid);
      return result;
    } catch (error) {
      if ([conflict, "ADMIN_NOT_FOUND", "ADMIN_INVALID_PARAM"].includes(error.code)) pending.delete(uid);
      throw error;
    }
  }

  return {
    load, run, sendOnce, invalidate: list.invalidate,
    get busy() { return busy; },
    pending(uid) { return pending.get(uid); },
  };
}
