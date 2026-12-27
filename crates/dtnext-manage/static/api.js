import { $, toast } from "./ui.js";

const csrfKey = "dtnext-admin-csrf";
let csrf = sessionStorage.getItem(csrfKey) || "";
let requests = new AbortController();

export const session = {
  onExpired: null,
  get hasCsrf() { return Boolean(csrf); },
  async login(token) {
    requests = new AbortController();
    const {ticket} = await post("/session/ticket", {token});
    const login = await post("/session/login", {ticket});
    csrf = login.csrf;
    sessionStorage.setItem(csrfKey, csrf);
  },
  stop(clearCsrf) {
    requests.abort();
    if (clearCsrf) {
      csrf = "";
      sessionStorage.removeItem(csrfKey);
    }
  },
};

export function get(path) {
  return request(path, "GET");
}

export function post(path, data) {
  return request(path, "POST", data instanceof Blob ? data : JSON.stringify(data));
}

async function request(path, method, body) {
  const headers = new Headers();
  if (body !== undefined) headers.set("Content-Type", "application/json");
  if (method === "POST" && csrf) headers.set("X-CSRF-Token", csrf);
  const {signal} = requests;
  const writes = method === "POST" && !path.startsWith("/session/");
  const unknown = "未收到最终写入回执，结果未知；请刷新核对，不要重复提交。";
  let response;
  try {
    response = await fetch("/admin/v1" + path, {
      method, body, headers, credentials: "same-origin", signal,
    });
  } catch (error) {
    if (writes && !signal.aborted) throw new Error(unknown);
    throw error;
  }
  const payload = await response.json().catch(() => null);
  signal.throwIfAborted();
  if (response.ok && payload?.ok) return payload.data;
  const error = new Error(payload?.error?.msg || (writes ? unknown : "请求失败（HTTP " + response.status + "）"));
  error.code = payload?.error?.code;
  error.auth = response.status === 401 || payload?.error?.code === "ADMIN_FORBIDDEN_CSRF";
  throw error;
}

export function handle(error, report = message => toast(message, true)) {
  if (error.name === "AbortError") return;
  if (error.auth) session.onExpired();
  else report(error.message || "请求失败");
}

export async function runButton(id, work, report) {
  const button = $(id);
  if (button.disabled) return;
  button.disabled = true;
  try {
    await work();
  } catch (error) {
    handle(error, report);
  } finally {
    button.disabled = false;
  }
}

// 切页或发起新读取后，旧请求的结果、错误和收尾动作都不能更新当前页面。
export function latestRead() {
  let active = null;
  return {
    get pending() { return active !== null; },
    invalidate() { active = null; },
    async run(read, render, report, finish) {
      const ticket = Symbol();
      active = ticket;
      try {
        const data = await read();
        if (active === ticket) render(data);
      } catch (error) {
        if (active === ticket) handle(error, report);
      } finally {
        if (active === ticket) {
          active = null;
          finish?.();
        }
      }
    },
  };
}
