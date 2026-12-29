import { messages } from "./messages.js";

export const locale = document.documentElement.lang;

export function t(key, values) {
  const message = locale === "en-US" && Object.hasOwn(messages, key) ? messages[key] : key;
  if (!values) return message;
  return message.replace(/\{(\w+)\}/g, (token, name) => Object.hasOwn(values, name) ? values[name] : token);
}

for (const button of document.querySelectorAll("[data-language]")) {
  if (locale === "en-US") {
    button.lang = "zh-CN";
    button.textContent = "简体中文";
  }
  button.addEventListener("click", () => {
    document.cookie = "dtnext-lang=" + button.lang + "; Path=/; Max-Age=31536000; SameSite=Lax";
    location.reload();
  });
}
