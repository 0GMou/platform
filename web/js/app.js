// Shows the screen of each address and keeps it up to date.

import { get, post } from "./api.js";
import { bar, h, icon } from "./dom.js";
import { t, useLanguage } from "./i18n.js";
import { OPERATIONS, updateStage } from "./labs.js";
import { confirm, failed, problem, toast } from "./ui.js";
import * as activity from "./views/activity.js";
import * as attempt from "./views/attempt.js";
import * as catalog from "./views/catalog.js";
import * as certification from "./views/certification.js";
import * as exercise from "./views/exercise.js";
import * as labs from "./views/labs.js";
import * as lesson from "./views/lesson.js";
import * as library from "./views/library.js";
import * as progress from "./views/progress.js";
import * as settings from "./views/settings.js";

// Screens that are always in the menu, whatever certifications there are.
const MENU = [
  { path: "/", name: "library", view: library },
  { path: "/catalog", name: "catalog", view: catalog },
  { path: "/labs", name: "labs", view: labs },
  { path: "/progress", name: "progress", view: progress },
  { path: "/activity", name: "activity", view: activity },
  { path: "/settings", name: "settings", view: settings },
];

const ROUTES = [
  ...MENU.map(({ path, view }) => [new RegExp(`^${path}$`), view]),
  [/^\/certifications\/(?<key>\w+)\/lessons\/(?<lesson>[\w-]+)$/, lesson],
  [/^\/certifications\/(?<key>\w+)\/exercises\/(?<exercise>[\w-]+)$/, exercise],
  [/^\/certifications\/(?<key>\w+)(\/(?<module>\w+))?$/, certification],
  [/^\/attempts\/(?<id>\d+)$/, attempt],
];

const main = h("main", { tabindex: "-1" });
const nav = h("nav", { class: "shell-nav" });
export let state;

let shown = {};
let drawn;
let drawing = 0;

export function go(path) {
  history.pushState(null, "", path);
  return draw({ moved: true });
}

// Draws the current screen. A view gives its title, its content and what makes it change.
export async function draw({ moved = false } = {}) {
  const turn = ++drawing;
  const path = location.pathname;
  drawn = path;
  const [view, parameters] = find(path);
  let result;
  try {
    result = await view.show(parameters);
  } catch (failure) {
    if (failure.code === "closed") return;
    if (!failure.code) failed(failure);
    result = { title: t("error.title"), content: [h("h1", {}, t("error.title")), problem(failure)] };
  }
  // Another screen has been asked for while this one was loading.
  if (turn !== drawing) return;
  if (moved) openMenu(false);
  shown = result;
  document.title = `${result.title} · ${state.brand.name}`;
  main.replaceChildren(...[result.content].flat().filter(Boolean));
  for (const link of nav.querySelectorAll("a")) {
    const own = link.getAttribute("href");
    const inside = own === "/" ? /^\/(certifications\/.*|attempts\/.*)?$/.test(path) : path === own;
    if (inside) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  if (!moved) return;
  const target = location.hash && document.getElementById(decodeURIComponent(location.hash.slice(1)));
  if (target) target.scrollIntoView();
  else window.scrollTo(0, 0);
  main.focus({ preventScroll: true });
}

function find(path) {
  for (const [pattern, view] of ROUTES) {
    const match = path.match(pattern);
    if (match) return [view, match.groups ?? {}];
  }
  return [{ show: () => ({ title: t("error.not-found"), content: h("h1", {}, t("error.not-found")) }) }, {}];
}

function drawMenu() {
  const items = MENU.map(({ path, name }) => h("a", { href: path }, t(`menu.${name}`)));
  const close = h("button", { type: "button", onclick: closeApplication }, icon("close"), t("close"));
  const brand = h("p", { class: "brand" }, h("img", { src: "/brand/logo.svg", alt: "" }), state.brand.name);
  // Only when the window is narrow.
  const onclick = () => openMenu(!nav.classList.contains("open"));
  const toggle = h("button", { type: "button", class: "toggle", "aria-expanded": "false", onclick }, t("menu"));
  nav.replaceChildren(brand, toggle, h("div", { class: "sections" }, items, close));
}

function openMenu(open) {
  nav.classList.toggle("open", open);
  nav.querySelector(".toggle").setAttribute("aria-expanded", `${open}`);
}

nav.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || !nav.classList.contains("open")) return;
  openMenu(false);
  nav.querySelector(".toggle").focus();
});

export function closeApplication() {
  confirm(t("close"), t("close.question"), t("close"), () => post("close"));
}

function showAlone(title, text) {
  document.title = title;
  const page = h(
    "main",
    { class: "alone" },
    h("img", { src: "/brand/logo.svg", alt: "" }),
    h("h1", {}, title),
    h("p", { class: "lead soft" }, text),
  );
  document.body.replaceChildren(page);
}

// Links inside the application do not load the page again.
document.addEventListener("click", (event) => {
  const link = event.target.closest?.("a[href]");
  const special = event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey;
  if (!link || special || link.target || link.hasAttribute("download") || link.origin !== location.origin) return;
  if (link.pathname === location.pathname && link.hash) return;
  event.preventDefault();
  go(link.pathname + link.hash);
});
addEventListener("popstate", () => {
  // Moving inside a text also changes the address.
  if (location.pathname !== drawn) draw({ moved: true });
});

// Changes that happen in the background.

// Seconds between two looks at what can change without the application knowing.
const LOOK = 10;

setInterval(async () => {
  const { watch } = shown;
  if (!watch || document.hidden) return;
  // If it fails, the events say why.
  const value = await watch.read().catch(() => watch.value);
  if (value !== watch.value && shown.watch === watch) draw();
}, LOOK * 1000);

const pending = new Set();
let waiting;

function changed(what) {
  pending.add(what);
  clearTimeout(waiting);
  waiting = setTimeout(async () => {
    const changes = [...pending];
    pending.clear();
    if (changes.includes("settings")) await start();
    else if (shown.live?.some((name) => changes.includes(name))) draw();
    if (changes.includes("activity")) announce();
  }, 80);
}

const announced = new Map();
// Those that continue after the request, so nothing else tells how they end.
const IN_BACKGROUND = ["install", "update", ...OPERATIONS];
const SILENT = ["refresh", "link", "unlink"];

// Whether the screen that is open already shows it.
const isShown = (task) => OPERATIONS.includes(task.kind) && shown.live?.includes("labs");

function isTold({ kind, state: result }) {
  return result === "done" ? !SILENT.includes(kind) : IN_BACKGROUND.includes(kind);
}

// Tells how each operation goes, on any screen.
async function announce({ first = false } = {}) {
  for (const task of await get("activity")) {
    const known = announced.get(task.id);
    if (known?.state === task.state) continue;
    known?.element?.remove();
    const name = t(`activity.${task.kind}`, { subject: task.subject });
    let element;
    if (isShown(task)) {
      // Its own screen says it better.
    } else if (task.state === "running") {
      element = toast([name, h("div", {})], 0);
    } else if (!first && isTold(task)) {
      const text = task.state === "failed" ? t(`error.${task.problem}`) : t("activity.done");
      toast([h("strong", {}, name), h("div", {}, text)]);
    }
    announced.set(task.id, { state: task.state, element });
  }
}

function listen() {
  const events = new EventSource("/api/events");
  events.onmessage = ({ data }) => {
    const event = JSON.parse(data);
    if (event.type === "changed") changed(event.what);
    if (event.type === "progress") {
      const element = announced.get(event.id)?.element;
      element?.lastChild.replaceWith(bar(event.done, event.total, t("activity.state.running")));
    }
    if (event.type === "stage") updateStage(event);
    if (event.type === "closed") closed();
  };
  let failures = 0;
  events.onopen = () => {
    // Something may have changed without connection.
    if (failures) changed("library");
    failures = 0;
  };
  events.onerror = () => {
    failures += 1;
    if (failures > 2 || events.readyState === EventSource.CLOSED) closed();
  };
  const closed = () => {
    events.close();
    showAlone(t("closed.title"), t("closed.text", { name: state.brand.name }));
  };
  addEventListener("pagehide", () => events.close());
  // The browser can bring back a page as it was, without its connection.
  addEventListener("pageshow", (event) => event.persisted && location.reload());
}

async function start() {
  state = await get("state");
  await useLanguage(state.settings.language, state.languages);
  drawMenu();
  await draw();
}

document.body.append(nav, main);
try {
  await start();
  listen();
  announce({ first: true });
} catch (failure) {
  // Without a session there is no way to know which languages exist.
  await useLanguage(null, ["es", "en"]);
  showAlone(t("no-session.title"), t(failure.code === "no-session" ? "no-session.text" : "error.unknown"));
}
