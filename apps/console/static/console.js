import { t } from "./i18n.js";
import { get, post, runButton, session } from "./api.js";
import { $, dismissConfirm, onSubmit, setText } from "./ui.js";
import { createOverview } from "./overview.js";
import { createCatalogPage, createSystemPage } from "./modules.js";
import { createPlayerPage } from "./players.js";
import { createCapturePage } from "./capture.js";

const players = createPlayerPage();
const overview = createOverview(players.setReadonly);
const pages = {
  overview,
  players,
  catalog: createCatalogPage(),
  system: createSystemPage(),
  capture: createCapturePage(),
};
const navigation = Array.from(document.querySelectorAll("[data-page]"), (link) => {
  const id = link.dataset.page;
  return {link, page: pages[id], section: $(id)};
});
let current;

function showLogin(message = "", clearCsrf = true) {
  session.stop(clearCsrf);
  dismissConfirm();
  current?.page.setActive?.(false);
  current = null;
  for (const page of Object.values(pages)) page.reset();
  $("app").hidden = true;
  $("loginPanel").hidden = false;
  document.title = t("登录控制台 · DoctorateNext");
  $("tokenInput").value = "";
  setText("loginError", message);
  $("loginError").hidden = !message;
  setText("toast", "");
  $("tokenInput").focus();
}

function showApp(snapshot) {
  $("loginPanel").hidden = true;
  $("app").hidden = false;
  overview.start(snapshot);
  showPage();
}

async function login() {
  const token = $("tokenInput").value.trim();
  const button = $("loginBtn");
  if (!token || button.disabled) return;
  button.disabled = true;
  $("loginError").hidden = true;
  try {
    await session.login(token);
    $("tokenInput").value = "";
    showApp();
  } catch (error) {
    showLogin(error.auth ? t("管理 token 无效或登录票据已过期。") : error.message, false);
  } finally {
    button.disabled = false;
  }
}

async function logout() {
  await post("/session/logout");
  showLogin();
}

function showPage(focus = false) {
  if ($("app").hidden) return;
  const next = navigation.find(({link}) => link.hash === location.hash) || navigation[0];
  if (current === next) return;
  dismissConfirm();
  current?.page.setActive?.(false);
  current = next;
  for (const {link, section} of navigation) {
    section.hidden = link !== current.link;
    if (link === current.link) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  setText("currentPage", current.link.textContent);
  document.title = current.link.textContent + " · DoctorateNext";
  current.page.setActive?.(true);
  if (focus) {
    $(current.section.getAttribute("aria-labelledby")).focus({preventScroll: true});
    window.scrollTo(0, 0);
  }
}

function applyTheme(dark) {
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  $("themeBtn").setAttribute("aria-pressed", String(dark));
  $("themeBtn").title = dark ? t("切换浅色模式") : t("切换深色模式");
}

async function boot() {
  try {
    showApp(await get("/overview"));
  } catch (error) {
    showLogin(error.auth ? "" : error.message, Boolean(error.auth));
  }
}

$("themeBtn").addEventListener("click", () => {
  const dark = document.documentElement.dataset.theme !== "dark";
  localStorage.setItem("dtnext-admin-theme", dark ? "dark" : "light");
  applyTheme(dark);
});
applyTheme(localStorage.getItem("dtnext-admin-theme") === "dark");
document.querySelector(".skip-link").addEventListener("click", (event) => {
  event.preventDefault();
  $("mainContent").focus();
});
window.addEventListener("hashchange", () => showPage(true));
session.onExpired = () => showLogin(t("请重新登录管理控制台。"));
onSubmit("loginForm", login);
$("logoutBtn").addEventListener("click", () => runButton("logoutBtn", logout));
boot();
