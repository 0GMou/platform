// Shows the screen of each address and keeps it up to date.

import { get } from "./api.js";
import { layOut } from "./board.js";
import { PICTURES, bar, h, icon, redraw, said } from "./dom.js";
import { listen } from "./events.js";
import { t, useLanguage } from "./i18n.js";
import { OPERATIONS, updateStage } from "./labs.js";
import { drawShell, main, moveTo, openMenu, shell, tell } from "./shell.js";
import { empty, failed, isCancelled, problem, toast, warn } from "./ui.js";
import * as activity from "./views/activity.js";
import * as attempt from "./views/attempt.js";
import * as catalog from "./views/catalog.js";
import * as certification from "./views/certification.js";
import * as connection from "./views/connection.js";
import * as connections from "./views/connections.js";
import * as exercise from "./views/exercise.js";
import * as exam from "./views/exam.js";
import * as home from "./views/home.js";
import * as lab from "./views/lab.js";
import * as labs from "./views/labs.js";
import * as lesson from "./views/lesson.js";
import * as library from "./views/library.js";
import * as progress from "./views/progress.js";
import * as settings from "./views/settings.js";
import * as systems from "./views/systems.js";

const ROUTES = [
  [/^\/$/, home],
  [/^\/certifications$/, library],
  [/^\/certifications\/(?<key>\w+)\/lessons\/(?<lesson>[\w-]+)$/, lesson],
  [/^\/certifications\/(?<key>\w+)\/exercises\/(?<exercise>[\w-]+)$/, exercise],
  [/^\/certifications\/(?<key>\w+)\/exams\/(?<exam>[\w-]+)$/, exam],
  [/^\/certifications\/(?<key>\w+)(\/(?<module>\w+))?$/, certification],
  [/^\/attempts\/(?<id>\d+)$/, attempt],
  [/^\/progress$/, progress],
  [/^\/labs$/, labs],
  [/^\/labs\/(?<id>[\w-]+)$/, lab],
  [/^\/connections$/, connections],
  [/^\/connections\/(?<name>[\w:-]+)$/, connection],
  [/^\/systems$/, systems],
  [/^\/activity$/, activity],
  [/^\/catalog$/, catalog],
  [/^\/settings$/, settings],
];

export let state;

let shown = {};
let drawn;
let drawing = 0;
// The last drawing that was asked for, and whether one that has not ended goes to another screen, as the first
// one does.
let latest;
let isMoving = true;
// How many things that the learner has asked for go on, and whether the screen waits for them to say that it
// can no longer be shown.
let doing = 0;
let isBehind = false;

export function go(path) {
  history.pushState(null, "", path);
  return draw({ moved: true });
}

// Draws the current screen. A view gives its title, with its language if a certification has written it,
// and what goes around it, what has gone wrong in it, its content, what goes at its side, the rest, which
// goes under both if they do not fit together, the part of the menu to which it belongs and what makes it
// change. `isNews` draws it again because something has changed without asking for it here.
export function draw({ moved = false, isNews = false } = {}) {
  isMoving ||= moved;
  latest = paint(++drawing, isNews);
  return latest;
}

// Milliseconds that a screen can take without saying that it is on its way.
const QUIET = 400;

// The simulator of the learner, or a server, can take seconds to answer.
function wait() {
  main.ariaBusy = "true";
  if (!main.hasChildNodes()) redraw(main, h("p", { class: "soft" }, t("loading")));
}

// Runs something that changes what is on the screen, and ends when the screen shows it.
export async function drawAfter(work) {
  const turn = drawing;
  doing += 1;
  try {
    const result = await work();
    await (turn === drawing ? draw() : latest);
    return result;
  } finally {
    doing -= 1;
    if (isBehind) await draw();
  }
}

async function paint(turn, isNews) {
  const path = location.pathname;
  drawn = path;
  const [view, parameters] = find(path);
  let result;
  const waiting = setTimeout(wait, QUIET);
  try {
    result = await view.show(parameters);
  } catch (failure) {
    if (failure.code === "closed") return;
    // What the learner has just asked for can take away what is here before it takes them to another screen.
    if (isNews && doing) {
      isBehind = true;
      return;
    }
    if (!failure.code) failed(failure);
    result = { title: t("error.title"), content: problem(failure), hasFailed: true };
  } finally {
    clearTimeout(waiting);
  }
  // The application has been closed while this screen was loading.
  if (isOver) return;
  // Another screen has been asked for while this one was loading.
  if (turn !== drawing) return latest;
  main.ariaBusy = null;
  isBehind = false;
  const moved = isMoving;
  isMoving = false;
  if (moved) openMenu(false);
  shown = result;
  document.title = `${result.title} · ${state.brand.name}`;
  const { notice, side, rest } = result;
  const board = (cards) => h("div", { class: "board" }, cards);
  const content = board(result.content);
  const read = side ? main.querySelector(".side")?.scrollTop : 0;
  // What is written in a screen is not for another one.
  if (moved) main.replaceChildren();
  redraw(main, state.warnings.map(warning), header(result), notice, side ? h("div", { class: "thirds" }, content, h("aside", { class: "side board" }, side), rest && board(rest)) : content);
  layOut({ moved });
  moveTo({ section: result.section ?? path, certification: result.certification, heading: heading(result) });
  if (!moved) {
    if (read) main.querySelector(".side").scrollTop = read;
    return;
  }
  const target = document.getElementById(nameIn(location));
  if (target) reach(target);
  else window.scrollTo(0, 0);
  main.focus({ preventScroll: true });
}

// Goes to a heading, and again when what is before it receives its size, unless the learner moves first.
function reach(heading) {
  heading.scrollIntoView();
  const watch = new AbortController();
  const options = { once: true, passive: true, signal: watch.signal };
  for (const picture of main.querySelectorAll(PICTURES)) {
    for (const sized of ["load", "loadedmetadata"]) picture.addEventListener(sized, () => heading.scrollIntoView(), options);
  }
  for (const move of ["wheel", "touchmove", "pointerdown", "keydown"]) addEventListener(move, () => watch.abort(), options);
}

// The heading that an address names. A person can have written it badly.
function nameIn({ hash }) {
  const name = hash.slice(1);
  try {
    return decodeURIComponent(name);
  } catch {
    return name;
  }
}

// What has to be known in any screen, for as long as it is so.
const warning = (name) => h("p", { class: "message bad", role: "alert" }, t(`warning.${name}`));

// Where the learner is. The text of some screens already begins with its own title.
function heading({ title, titled, language, trail = [] }) {
  const steps = titled ? trail.slice(0, -1) : trail;
  const name = titled ? h("p", { id: "ui:place" }, h("a", { href: trail.at(-1)[1] }, trail.at(-1)[0])) : h("h1", { id: "ui:place" }, language ? said(title, language) : title);
  const links = steps.map(([step, address], index) => [index > 0 && icon("go"), h("a", { href: address }, step)]);
  return h("div", { class: "grow heading" }, links.length > 0 && h("div", { class: "trail" }, links), name);
}

// What this screen is for, and what can be done in all of it.
function header({ text, marks, actions }) {
  const shown = [marks].flat().filter(Boolean);
  if (!text && !shown.length && !actions) return null;
  return h("header", { class: "row spread" }, h("div", { class: "row grow" }, text && h("p", { class: "soft" }, text), shown), actions && h("div", { class: "row" }, actions));
}

function find(path) {
  for (const [pattern, view] of ROUTES) {
    const match = path.match(pattern);
    if (match) return [view, match.groups ?? {}];
  }
  const home = () => h("a", { class: "button main", href: "/" }, t("menu.home"));
  return [{ show: () => ({ title: t("error.not-found"), content: empty("help", t("error.not-found"), home()) }) }, {}];
}

function showAlone(title, text) {
  document.title = title;
  const page = h(
    "main",
    { class: "alone" },
    h("img", { src: "/brand/logo.svg", alt: "" }),
    h("h1", {}, title),
    h("p", { class: "soft" }, text),
  );
  document.body.replaceChildren(page);
}

// Links inside the application do not load the page again.
document.addEventListener("click", (event) => {
  const link = event.target.closest?.("a[href]");
  const special = event.button || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey;
  if (!link || special || event.defaultPrevented || link.target || link.hasAttribute("download") || link.origin !== location.origin) return;
  if (link.pathname === location.pathname && link.hash) {
    // Two texts of a screen can have the same heading, and the browser only looks at the first one.
    const own = link.closest(".text")?.querySelector(`#${CSS.escape(nameIn(link))}`);
    if (!own || own === document.getElementById(own.id)) return;
    event.preventDefault();
    reach(own);
    return;
  }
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

// Each look waits for the one before, because a server can take longer than that to answer.
async function watch() {
  const { watch: seen } = shown;
  if (seen && !document.hidden) {
    // If it fails, the events say why.
    const value = await seen.read().catch(() => seen.value);
    if (value !== seen.value && shown.watch === seen) {
      draw();
      look("labs");
    }
  }
  setTimeout(watch, LOOK * 1000);
}
setTimeout(watch, LOOK * 1000);

// What the menu and the bar tell of each thing that changes.
const LOOKS = {
  library: async () => ({ certifications: await get("certifications") }),
  labs: async () => ({ labs: (await get("labs")).labs }),
  exam: async () => ({ exam: await get("exam") }),
  settings: async () => ({}),
  activity: async () => ({ tasks: await get("activity") }),
};

// How many times each thing has been asked for, and which of those answers was the last one used. Some take
// longer than others, so an old one can arrive after a newer one.
const asked = {};
const used = {};

// Reads something. It gives nothing if something newer has already been used.
async function newest(what, read) {
  const turn = (asked[what] = (asked[what] ?? 0) + 1);
  const answer = await read();
  if (turn < used[what]) return undefined;
  used[what] = turn;
  return answer;
}

async function readState() {
  state = (await newest("state", () => get("state"))) ?? state;
}

// The screen says it if something fails, so here it only stays as it was.
function look(what) {
  const show = (news) => {
    if (!news) return;
    tell(news);
    if (news.tasks) announce(news.tasks);
  };
  if (what in LOOKS) newest(what, LOOKS[what]).then(show, () => {});
}

const pending = new Set();
let waiting;

function changed(what) {
  pending.add(what);
  clearTimeout(waiting);
  waiting = setTimeout(async () => {
    // A screen that is still loading can show what there was before the change. If it fails, it says so.
    await latest.catch(() => {});
    const changes = [...pending];
    pending.clear();
    const { language } = state.settings;
    const warnings = state.warnings.join();
    if (changes.includes("settings")) await readState();
    // Another language changes everything.
    if (state.settings.language !== language) return start();
    // Of what a screen needed to be shown, any change can be the one.
    const isOld = shown.hasFailed || shown.live?.some((name) => changes.includes(name));
    if (state.warnings.join() !== warnings || isOld) draw({ isNews: true });
    changes.forEach(look);
  }, 80);
}

const announced = new Map();
// What had already ended when the page was opened is not told.
let hasAnnounced = false;
// Those that continue after the request, so nothing else tells how they end.
const IN_BACKGROUND = ["install", "update", ...OPERATIONS];
const SILENT = ["refresh", "link", "unlink"];

// Whether the screen that is open already shows it.
const isShown = (task) => OPERATIONS.includes(task.kind) && shown.live?.includes("labs");

function isTold({ kind, state: result }) {
  return result === "done" ? !SILENT.includes(kind) : IN_BACKGROUND.includes(kind);
}

// Tells how each operation goes, on any screen.
function announce(tasks) {
  const isFirst = !hasAnnounced;
  hasAnnounced = true;
  for (const task of tasks) {
    const known = announced.get(task.id);
    if (known?.state === task.state) continue;
    known?.element?.remove();
    const name = t(`activity.${task.kind}`, { subject: task.subject });
    let element;
    if (isShown(task)) {
      // Its own screen says it better.
    } else if (task.state === "running") {
      element = toast([name, h("div", {})], 0);
    } else if (!isFirst && isTold(task)) {
      const title = h("strong", {}, name);
      if (isCancelled(task.problem)) toast([title, h("div", {}, t("error.cancelled"))]);
      else if (task.state === "failed") warn(title, h("div", {}, t(`error.${task.problem}`)));
      else toast([title, h("div", {}, t("activity.done"))]);
    }
    announced.set(task.id, { state: task.state, element });
  }
}

// Stops listening to the application.
let leave;
// Nothing else is drawn once the page says that the application is closed.
let isOver = false;

// What is done with each thing that the application tells.
const HEARD = {
  opened: () => Object.keys(LOOKS).forEach(changed),
  changed: ({ what }) => changed(what),
  progress: ({ id, done, total }) => announced.get(id)?.element?.lastChild.replaceWith(bar(done, total, t("activity.state.running"))),
  stage: updateStage,
  closed: () => {
    isOver = true;
    leave();
    showAlone(t("closed.title"), t("closed.text", { name: state.brand.name }));
  },
};

async function start() {
  await readState();
  await useLanguage(state.settings.language, state.languages);
  drawShell();
  await draw();
  Object.keys(LOOKS).forEach(look);
}

document.body.append(shell);
try {
  await start();
  leave = listen((event) => HEARD[event.type]?.(event));
} catch (failure) {
  await useLanguage(null, await (await fetch("/locales")).json());
  showAlone(t("no-session.title"), t(failure.code === "no-session" ? "no-session.text" : "error.unknown"));
}
