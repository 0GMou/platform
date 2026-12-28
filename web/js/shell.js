// What surrounds every screen: the menu at the side, and the bar at the top with what is happening.

import { patch, post } from "./api.js";
import { go, state } from "./app.js";
import { clock } from "./clock.js";
import { isPaid, rate } from "./costs.js";
import { h, icon, redraw, said, tool } from "./dom.js";
import { apart, t, written } from "./i18n.js";
import { modulesOf } from "./modules/index.js";
import { confirm, quietly } from "./ui.js";

// Name and address of each screen of the menu, by groups.
const GROUPS = [
  [null, [["home", "/"]]],
  ["learning", [["library", "/certifications"], ["progress", "/progress"]]],
  ["infrastructure", [["labs", "/labs"], ["connections", "/connections"], ["systems", "/systems"], ["activity", "/activity"]]],
];
// Always in sight, however low the window is.
const ADMINISTRATION = ["administration", [["catalog", "/catalog"], ["settings", "/settings"]]];

// The groups stay when the menu is drawn again, and with them how far they have been moved.
const [brand, groups, foot] = ["brand", "groups", "foot"].map((name) => h("div", { class: name }));
const menu = h("nav", { class: "menu", id: "ui:menu" }, brand, groups, foot);
const top = h("header", { class: "top" });
export const main = h("main", { id: "ui:content", tabindex: "-1", "aria-labelledby": "ui:place" });
export const shell = h("div", { class: "shell" }, menu, h("div", { class: "work" }, top, main));

// What the menu and the bar tell, wherever the learner is.
const known = { certifications: [], labs: [], tasks: [], exam: null };
let place = {};

export function tell(news) {
  Object.assign(known, news);
  drawShell();
}

// `section` is the address of the menu to which the screen belongs. `heading` is what the bar says of it.
export function moveTo({ section, certification, heading }) {
  place = { section, heading };
  if (certification && certification !== state.settings["current-certification"]) {
    remember("current-certification", certification);
  }
  drawShell();
}

// It is seen at once, and the application keeps it for the next time.
function remember(name, value) {
  state.settings[name] = value;
  quietly(() => patch("settings", { [name]: value }));
}

// The last certification opened, or the first one.
export function currentOf(certifications) {
  const usable = certifications.filter((item) => !item.problem);
  return usable.find((item) => item.key === state.settings["current-certification"]) ?? usable[0];
}

export function drawShell() {
  document.documentElement.style.colorScheme = state.settings.theme;
  menu.setAttribute("aria-label", t("menu"));
  redraw(brand, h("a", { class: "button skip", href: "#ui:content" }, t("menu.skip")), h("a", { class: "home", href: "/" }, h("img", { src: "/brand/logo.svg", alt: "" }), h("span", {}, state.brand.name)));
  redraw(groups, GROUPS.map(group));
  redraw(foot, group(ADMINISTRATION), h("button", { type: "button", onclick: closeApplication }, icon("close"), t("close")));
  redraw(top, tool("bars", t("menu"), () => openMenu(!isOpen()), { "aria-controls": "ui:menu", "aria-expanded": `${isOpen()}` }), place.heading, happening(), theme());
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
    { href: address, "aria-current": address === place.section ? "page" : null },
    icon(image),
    text,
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
    chooser(item),
    link("summary", t("module.summary"), address),
    modulesOf(item.modules).map(({ name }) => link(name, t(`module.${name}`), `${address}/${name}`)),
    link("about", t("module.about"), `${address}/about`),
  );
}

// To go from one certification to another.
function chooser(current) {
  const items = known.certifications.filter((item) => !item.problem);
  if (items.length < 2) return h("p", { class: "name" }, said(current.title, current.language));
  const onchange = (event) => go(`/certifications/${event.target.value}`);
  const options = items.map((item) => h("option", { value: item.key, selected: item === current, ...written(item.language) }, item.title));
  return h("select", { id: "ui:certification", "aria-label": t("menu.library"), onchange }, options);
}

function closeApplication() {
  const { exam } = known;
  // Its time does not stop.
  const goesOn = exam?.phase === "resting" || (exam?.phase === "running" && !exam.pausable);
  const text = t(goesOn ? "close.question.exam" : "close.question");
  // The machines are turned off, and what is left goes on being paid.
  const paid = known.labs.some(isPaid) && h("strong", {}, " ", t("close.question.paid"));
  confirm(t("close"), [text, paid].filter(Boolean), t("close"), () => post("close"));
}

const running = () => known.tasks.filter((task) => task.state === "running");

function happening() {
  const count = running().length;
  // What is paid is always seen, also when it is off, and apart from what is not.
  const paid = known.labs.filter(isPaid);
  const free = known.labs.filter((lab) => !isPaid(lab) && lab.machines.some((machine) => machine.power === "on"));
  const priced = (text, cost) => [text, cost].filter(Boolean).join(" · ");
  const chip = (href, image, text, kind = "") => h("a", { class: `tag chip ${kind}`, href, title: text.textContent ?? text }, icon(image), h("span", {}, text));
  const { exam } = known;
  const inUse = (labs, name) => {
    if (!labs.length) return null;
    const [href, text] = labs.length === 1 ? [`/labs/${labs[0].id}`, apart(labs[0].title ?? t("lost.lab"))] : ["/labs", t(name, { count: labs.length })];
    return chip(href, "labs", priced(text, rate(labs)));
  };
  const isOwn = location.pathname === `/attempts/${exam?.id}`;
  return [
    // Its own screen shows the time at its side, if it has room for it.
    exam && chip(`/attempts/${exam.id}`, "exam", exam.phase === "running" ? clock(exam) : said(exam.title, exam.language), isOwn && "own"),
    count > 0 && chip("/activity", "running", t("menu.running", { count })),
    inUse(paid, "menu.labs-paid"),
    inUse(free, "menu.labs-on"),
  ];
}

function theme() {
  const other = state.settings.theme === "dark" ? "light" : "dark";
  const change = () => {
    remember("theme", other);
    drawShell();
  };
  return tool(other, t(`theme.use-${other}`), change, { id: "ui:theme" });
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
