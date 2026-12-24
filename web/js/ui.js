// Dialogs and messages that several screens share.

import { button, h } from "./dom.js";
import { t } from "./i18n.js";

export function dialog(title, content, actions) {
  const element = h("dialog", { "aria-labelledby": "dialog-title" });
  const close = () => element.close();
  element.append(
    h(
      "div",
      { class: "stack" },
      h("h2", { id: "dialog-title" }, title),
      content,
      h("div", { class: "row" }, actions(close)),
    ),
  );
  element.addEventListener("close", () => element.remove());
  document.body.append(element);
  element.showModal();
}

export function confirm(title, text, action, work, tone = "main") {
  const accept = (close) => () => {
    close();
    attempt(work);
  };
  dialog(title, h("p", {}, text), (close) => [
    button(action, accept(close), tone),
    button(t("cancel"), close),
  ]);
}

// Runs something that the learner has asked for, and says so if it fails.
export async function attempt(work) {
  try {
    return await work();
  } catch (failure) {
    failed(failure);
  }
}

export function failed(failure) {
  // The page already explains that the application is closed.
  if (failure.code === "closed") return;
  if (!failure.code) console.error(failure);
  toast(failure.code ? failure.message : t("error.unknown"));
}

const TOASTS = 2;
const toasts = h("div", { class: "toasts", role: "status" });

export function toast(content, seconds = 5) {
  if (!toasts.isConnected) document.body.append(toasts);
  const element = h("div", { class: "toast" }, content);
  toasts.append(element);
  // More than a few would cover the page.
  while (toasts.children.length > TOASTS) toasts.firstChild.remove();
  if (seconds) setTimeout(() => element.remove(), seconds * 1000);
  return element;
}

export function problem(failure) {
  return h(
    "div",
    { class: "message bad stack tight" },
    h("p", {}, failure.message),
    failure.detail &&
      h(
        "details",
        {},
        h("summary", {}, t("technical-detail")),
        h("pre", { class: "log" }, failure.detail),
      ),
  );
}

export function empty(text, ...actions) {
  return h("div", { class: "stack" }, h("p", { class: "lead soft" }, text), h("div", { class: "row" }, actions));
}
