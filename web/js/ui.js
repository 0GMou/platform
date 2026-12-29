// Dialogs and messages that several screens share.

import { drawAfter } from "./app.js";
import { button, h, icon, tool } from "./dom.js";
import { language, t } from "./i18n.js";

export function dialog(title, content, actions) {
  const element = h("dialog", { "aria-labelledby": "ui:dialog-title" });
  const close = () => element.close();
  element.append(
    h("div", { class: "content stack" }, h("h2", { id: "ui:dialog-title" }, title), content),
    h("div", { class: "row actions" }, actions(close)),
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
  dialog(title, text instanceof Node ? text : h("p", {}, text), (close) => [
    button(t("cancel"), close),
    button(action, accept(close), tone),
  ]);
}

// Asks for something in a dialog, and does it with `work`. What it says when it fails stays in the dialog, and
// meanwhile nobody can ask for it twice. `content` receives how to do anything else that can fail there.
export function askFor(title, action, content, work) {
  const failure = h("p", { class: "message bad", role: "alert", hidden: true });
  const form = h("form", { class: "stack", onsubmit: (event) => send(event) });
  let doing = 0;
  const tried = async (work) => {
    failure.hidden = true;
    doing += 1;
    form.ariaBusy = "true";
    try {
      await work();
    } catch (error) {
      failure.textContent = error.message;
      failure.hidden = false;
    }
    doing -= 1;
    if (!doing) form.ariaBusy = null;
  };
  const send = async (event) => {
    event.preventDefault();
    if (accept.disabled) return;
    accept.disabled = true;
    await tried(async () => {
      await work();
      form.closest("dialog").close();
    });
    accept.disabled = false;
  };
  const accept = button(action, send, "main");
  form.append(h("div", { class: "stack" }, content(tried)), failure);
  dialog(title, form, (close) => [button(t("cancel"), close), accept]);
}

// Runs something that the learner has asked for, and says so if it fails. Until the screen shows it,
// no other button of the screen works.
export async function attempt(work) {
  const main = document.querySelector("main");
  asked += 1;
  main.ariaBusy = "true";
  await quietly(() => drawAfter(work));
  asked -= 1;
  if (!asked) main.ariaBusy = null;
}

let asked = 0;

document.addEventListener(
  "click",
  (event) => {
    if (!asked || !event.target.closest?.("main button")) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  },
  true,
);

// The same without stopping anything, for what is changed while the learner goes on.
export async function quietly(work) {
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
  warn(failure.code ? failure.message : t("error.unknown"));
}

const TOASTS = 3;
const toasts = h("div", { class: "toasts", role: "status" });

export function toast(content, seconds = 5) {
  if (!toasts.isConnected) document.body.append(toasts);
  const element = h("div", { class: "toast" }, content);
  // The same notice again takes the place of the previous one.
  for (const other of [...toasts.children]) if (other.textContent === element.textContent) other.remove();
  toasts.append(element);
  // More than a few would cover the page.
  while (toasts.children.length > TOASTS) toasts.firstChild.remove();
  if (seconds) setTimeout(() => element.remove(), seconds * 1000);
  return element;
}

// Something that has gone wrong stays until it is closed, because it can take a while to read.
export function warn(...content) {
  const close = tool("cross", t("notice.close"), () => element.remove());
  const element = toast(h("div", { class: "row" }, h("div", { class: "grow" }, content), close), 0);
  return element;
}

// Whether it ended because the learner asked for it, which is not a failure.
export const isCancelled = (code) => code === "cancelled";

export function problem(failure, ...more) {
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
    more,
  );
}

// Details that stay as the learner left them when the screen is drawn again.
const folds = new Map();

export function fold(key, { open = false, ...properties }, title, ...content) {
  const ontoggle = (event) => folds.set(key, event.target.open);
  return h("details", { ...properties, open: folds.get(key) ?? open, ontoggle }, h("summary", {}, title), content);
}

// Address of the catalog, only when another item has the same title.
export function origin(item, items) {
  const repeated = items.some((other) => other !== item && other.title === item.title);
  return repeated && h("p", { class: "small soft address" }, item.catalog);
}

// Where a fact comes from, and when it was last read.
export function source({ title, url, checked }) {
  const day = new Intl.DateTimeFormat(language, { dateStyle: "medium", timeZone: "UTC" });
  const link = h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, title);
  const when = new Date(checked);
  // Some catalogs have dates that do not exist.
  return h("div", {}, link, ` (${Number.isNaN(when.getTime()) ? checked : day.format(when)})`);
}

export function empty(image, text, ...actions) {
  return h("div", { class: "card empty long" }, icon(image), h("p", {}, text), actions);
}

// Copies a text. Some browsers do not let a page do it. Then it is shown, already selected, to copy it by
// hand.
export async function copy(text, done = t("labs.copied")) {
  try {
    await navigator.clipboard.writeText(text);
    toast(done);
  } catch {
    const shown = h("pre", { class: "log" }, text);
    dialog(t("copy"), [h("p", {}, t("labs.not-copied")), shown], (close) => [button(t("understood"), close, "main")]);
    getSelection().selectAllChildren(shown);
  }
}

// Opens in another tab the address that a request gives.
export function visit(ask) {
  return quietly(async () => {
    // It has to be opened before waiting for anything, or the browser would not let it.
    const page = window.open("", "_blank");
    if (page) page.opener = null;
    try {
      const { address } = await ask();
      if (page) page.location = address;
      else toast(t("ui.blocked"));
    } catch (failure) {
      page?.close();
      throw failure;
    }
  });
}

// Why something cannot be done here, and where each thing that the learner can put right is.
export function missing(problems) {
  const reasons = problems.map((reason) => h("li", {}, t(`unsupported.${reason}`)));
  const link = (text, href, ...known) => known.some((reason) => problems.includes(reason)) && h("a", { class: "button main", href }, text);
  const links = [
    link(t("own.choose"), "/systems", "own-image"),
    link(t("data.write"), "/connections", "learner-data"),
    link(t("connection.connect"), "/connections", "cloud", "connection"),
  ].filter(Boolean);
  return [h("ul", { class: "plain" }, reasons), links.length > 0 && h("div", { class: "buttons" }, links)];
}
