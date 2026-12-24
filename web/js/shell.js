// What surrounds every screen: the menu at the side, and the bar at the top with what is happening.

import { patch, post } from "./api.js";
import { go, state } from "./app.js";
import { clock } from "./clock.js";
import { h, icon, redraw, tool } from "./dom.js";
import { t } from "./i18n.js";
import { modulesOf } from "./modules/index.js";
import { attempt, confirm } from "./ui.js";

// Name and address of each screen of the menu, by groups.
const GROUPS = [
  [null, [["home", "/"]]],
  ["learning", [["library", "/certifications"], ["progress", "/progress"]]],
  ["infrastructure", [["labs", "/labs"], ["systems", "/systems"], ["activity", "/activity"]]],
  ["administration", [["catalog", "/catalog"], ["settings", "/settings"]]],
];

const menu = h("nav", { class: "menu", id: "menu" });
const top = h("div", { class: "top" });
export const main = h("main", { tabindex: "-1" });
export const shell = h("div", { class: "shell" }, menu, h("div", { class: "work" }, top, main));

// What the menu and the bar tell, wherever the learner is.
const known = { certifications: [], labs: [], tasks: [], exam: null };
let place = {};

export function tell(news) {
  Object.assign(known, news);
  drawShell();
}

// `section` is the address of the menu to which the screen belongs.
export function moveTo(section, certification) {
  place = { section, certification };
  if (certification && certification !== state.settings["current-certification"]) {
    remember("current-certification", certification);
  }
  drawShell();
}

// It is seen at once, and the application keeps it for the next time.
function remember(name, value) {
  state.settings[name] = value;
  attempt(() => patch("settings", { [name]: value }));
}

// The last certification opened, or the first one.
export function currentOf(certifications) {
  const usable = certifications.filter((item) => !item.problem);
  return usable.find((item) => item.key === state.settings["current-certification"]) ?? usable[0];
}

export function drawShell() {
  document.documentElement.style.colorScheme = state.settings.theme;
  shell.classList.toggle("folded", state.settings["menu-folded"]);
  menu.setAttribute("aria-label", t("menu"));
  redraw(menu, brand(), GROUPS.map(group), foot());
  redraw(top, tool("bars", t("menu"), () => openMenu(!isOpen()), { "aria-controls": "menu", "aria-expanded": `${isOpen()}` }), chooser(), h("span", { class: "grow" }), happening(), theme());
}

function brand() {
  return h("a", { class: "brand", href: "/" }, h("img", { src: "/brand/logo.svg", alt: "" }), h("span", {}, state.brand.name));
}

function group([name, items]) {
  const links = items.map(([item, address]) => [
    link(item, t(`menu.${item}`), address, item === "activity" && running().length),
    item === "library" && opened(),
  ]);
  return h("div", { class: "group" }, name && h("p", { class: "label" }, t(`menu.${name}`)), links);
}

function link(image, text, address, count) {
  return h(
    "a",
    { href: address, title: text, "aria-current": address === place.section ? "page" : null },
    icon(image),
    h("span", {}, text),
    count > 0 && h("span", { class: "count" }, `${count}`),
  );
}

// The certification in use, with only the parts that it has.
function opened() {
  const item = currentOf(known.certifications);
  if (!item) return null;
  const address = `/certifications/${item.key}`;
  return h(
    "div",
    { class: "opened" },
    h("a", { class: "name", href: address }, item.title),
    link("summary", t("module.summary"), address),
    modulesOf(item.modules).map(({ name }) => link(name, t(`module.${name}`), `${address}/${name}`)),
    link("about", t("module.about"), `${address}/about`),
  );
}

function foot() {
  const folded = state.settings["menu-folded"];
  const fold = () => {
    remember("menu-folded", !folded);
    drawShell();
  };
  const action = (image, text, onclick, extra) => h("button", { type: "button", title: text, onclick, ...extra }, icon(image), h("span", {}, text));
  return h(
    "div",
    { class: "group foot" },
    action("close", t("close"), closeApplication),
    action(folded ? "go" : "fold", t(folded ? "menu.unfold" : "menu.fold"), fold, { id: "fold", class: "wide" }),
  );
}

function closeApplication() {
  const { exam } = known;
  // Its time does not stop.
  const goesOn = exam?.phase === "running" && !exam.pausable;
  confirm(t("close"), t(goesOn ? "close.question.exam" : "close.question"), t("close"), () => post("close"));
}

// To go from one certification to another, inside any of them.
function chooser() {
  const items = known.certifications.filter((item) => !item.problem);
  if (!place.certification || items.length < 2) return null;
  const onchange = (event) => go(`/certifications/${event.target.value}`);
  const options = items.map((item) => h("option", { value: item.key, selected: item.key === place.certification }, item.title));
  return h("select", { id: "certification", "aria-label": t("menu.library"), onchange }, options);
}

const running = () => known.tasks.filter((task) => task.state === "running");

function happening() {
  const count = running().length;
  const labs = known.labs.filter((lab) => lab.machines.some((machine) => machine.power === "on"));
  const chip = (href, image, text, kind = "") => h("a", { class: `tag chip ${kind}`, href, title: text.textContent ?? text }, icon(image), h("span", {}, text));
  const { exam } = known;
  const isOwn = location.pathname === `/attempts/${exam?.id}`;
  return [
    // Its own screen shows the time at its side, if it has room for it.
    exam && chip(`/attempts/${exam.id}`, "exam", exam.phase === "running" ? clock(exam.deadline) : exam.title, isOwn && "own"),
    count > 0 && chip("/activity", "running", t("menu.running", { count })),
    labs.length === 1 && chip(`/labs/${labs[0].id}`, "labs", labs[0].title),
    labs.length > 1 && chip("/labs", "labs", t("menu.labs-on", { count: labs.length })),
  ];
}

function theme() {
  const other = state.settings.theme === "dark" ? "light" : "dark";
  const change = () => {
    remember("theme", other);
    drawShell();
  };
  return tool(other, t(`theme.use-${other}`), change, { id: "theme" });
}

// In a narrow window the menu opens over the screen.

const isOpen = () => shell.classList.contains("open");
const toggle = () => top.querySelector("button");

export function openMenu(open) {
  shell.classList.toggle("open", open);
  toggle()?.setAttribute("aria-expanded", `${open}`);
  if (open) menu.querySelector("a").focus();
}

document.addEventListener("click", (event) => {
  if (isOpen() && !menu.contains(event.target) && !toggle().contains(event.target)) openMenu(false);
});
menu.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || !isOpen()) return;
  openMenu(false);
  toggle().focus();
});
