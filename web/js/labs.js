// Pieces of a lab that several screens share.

import { post, reasonOf, remove } from "./api.js";
import { state } from "./app.js";
import { deleted, entrance, nameOf, rate, resources } from "./costs.js";
import { bar, button, card, facts, h, icon, lamp, line, lines, said, tag, tool } from "./dom.js";
import { apart, bytes, date, number, t } from "./i18n.js";
import { attempt, confirm, copy, dialog, problem, quietly, visit } from "./ui.js";

const POWERS = { on: "good", off: "", saved: "notice", moving: "moving", missing: "bad", silent: "bad" };

const MIB = 1024 * 1024;

// Operations of the record that happen in a lab. Its own screens already show them.
export const OPERATIONS = [
  "exam-discard",
  "exam-give-up",
  "exam-grade",
  "exam-pause",
  "exam-prepare",
  "exam-restore",
  "exam-resume",
  "exam-task",
  "exercise",
  "exercise-test",
  "grade",
  "lab-start",
  "lab-save",
  "lab-stop",
  "lab-restart",
  "machine-restart",
  "lab-delete",
  "lab-forget",
  "point-add",
  "point-restore",
  "point-remove",
  "simulator-install",
  "image-choose",
];

// What is being done with a lab now. The events replace it while it advances.
export function stage(place, now) {
  const text = t(now ? `stage.${now.name}` : "activity.state.running");
  return h(
    "div",
    { class: "stack tight grow", "data-place": place, role: "status" },
    h("div", { class: "row" }, icon("running"), h("span", { title: text }, text)),
    now?.percent != null && bar(now.percent, 100, text),
  );
}

export function updateStage({ place, name, percent }) {
  for (const element of document.querySelectorAll("[data-place]")) {
    if (element.dataset.place === place) element.replaceWith(stage(place, { name, percent }));
  }
}

export function working(view, canCancel = true) {
  const cancel = (event) => {
    event.target.disabled = true;
    quietly(() => post("cancel", { place: view.place }));
  };
  const stop = () => button(t("cancel"), cancel, "", { disabled: view.stage?.cancelled });
  return h("div", { class: "row over working" }, stage(view.place, view.stage), canCancel && stop());
}

// Those that say how much there is of something, and how much is needed.
const LACKS = ["not-enough-memory", "not-enough-disk", "not-enough-processors"];

// What some machines ask of a computer. In that of a provider, most of it is not asked of the learner.
export function room(needs) {
  const amount = (name) => bytes(needs[name] * MIB);
  const isFirst = needs["first-disk-mib"] > needs["disk-mib"];
  return [
    needs["memory-mib"] > 0 && [t("lab.memory"), t("exercise.at-least", { amount: amount("memory-mib") })],
    // Any computer has one.
    needs.processors > 1 && [t("lab.processors"), t("exercise.processors", { count: needs.processors })],
    needs["disk-mib"] > 0 && [t("lab.disk"), [t("exercise.up-to", { amount: amount("disk-mib") }), isFirst && `. ${t("exercise.first-disk", { amount: amount("first-disk-mib") })}`]],
    needs["download-mib"] > 0 && [t("install.download"), t("exercise.once", { amount: amount("download-mib") })],
  ];
}

export function lastProblem(view) {
  const found = view.problem;
  if (!found) return null;
  const { error, detail, facts, labs = [] } = found;
  const lacks = LACKS.includes(error) && facts;
  const amount = (name) => (error === "not-enough-processors" ? number(facts[name]) : bytes(facts[name] * MIB));
  const free = error === "free-limit" && facts;
  const names = error === "not-admitted" && facts.names.join(", ");
  const message = [reasonOf(error, facts), facts?.["not-released"] && t("error.not-released"), names && t("own.admitted", { names }), free && t(`labs.free.${facts.what}`, facts), lacks && t(facts.promised ? "labs.missing.promised" : "labs.missing", { needed: amount("needed"), free: amount("free"), promised: facts.promised && amount("promised") })];
  for (const one of facts?.why ?? []) message.push(reasonOf(one.error, one.facts));
  const can = facts?.["can-prepare"];
  return problem({ message: message.filter(Boolean).join(" "), detail }, labs.length > 0 && others(labs), can && preparation());
}

// The application can do it, but only the learner can allow it, and Windows needs to start again.
function preparation() {
  const prepare = async () => {
    const { next } = await post("hyper-v");
    dialog(t("hyper-v.prepare"), h("p", {}, t(`hyper-v.${next}`)), (close) => [button(t("understood"), close, "main")]);
  };
  return h("div", { class: "stack tight" }, h("p", {}, t("hyper-v.help")), h("p", {}, t("hyper-v.power")), h("div", { class: "row" }, button(t("hyper-v.prepare"), () => attempt(prepare))));
}

// The learner chooses which one waits. None is saved without asking.
function others(labs) {
  const save = (lab) => () => attempt(() => post(`labs/${lab.id}/power`, { power: "saved" }));
  const name = (lab) => t("labs.save-other", { name: lab.title, amount: bytes(lab["memory-mib"] * MIB) });
  return h(
    "div",
    { class: "stack tight" },
    h("p", {}, t("labs.others")),
    h("div", { class: "row" }, labs.map((lab) => button(name(lab), save(lab)))),
  );
}

// Changes when a machine is turned on or off by other means.
export function signature(labs) {
  return JSON.stringify(labs.map((lab) => lab.machines.map((machine) => machine.power)));
}

const isOn = (machine) => machine.power === "on";
// What is changing is almost always about to be on, and its buttons are already there, waiting.
const isActive = (machine) => isOn(machine) || machine.power === "moving";
const isOpen = (machine) => isOn(machine) && machine.access;

// Memory that its machines have now, in bytes.
export function memoryOf(lab) {
  return lab.machines.reduce((sum, machine) => sum + machine["memory-mib"], 0) * MIB;
}

// Text and tone of how all of it is.
function conditionOf({ machines: all, space }) {
  if (space && (space.unclear.length || !all.length)) return space.unclear.length ? [t("account.state.unclear"), "notice"] : [t("account.state", { count: space.own.length }), space.own.length ? "good" : ""];
  if (!all.length) return [t("labs.power.missing"), "bad"];
  const [{ power }] = all;
  if (all.every((machine) => machine.power === power)) return [t(`labs.power.${power}`), POWERS[power]];
  return [t("labs.some-on", { on: all.filter(isOn).length, total: all.length }), "notice"];
}

export function stateOf(lab) {
  return lab.busy ? tag(t("activity.state.running"), "", "running") : tag(...conditionOf(lab));
}

export function aboutOf(lab) {
  const memory = lab.machines.length > 0 && t("labs.memory", { amount: bytes(memoryOf(lab)) });
  return [apart(lab["certification-title"]), lab.remote && nameOf(lab.environment), memory, rate([lab])].filter(Boolean).join(" · ");
}

// Of one that this computer did not know, there is only its name.
export const titleOf = (lab, unknown = "lost.lab") => lab.title ?? t(unknown);

// A lab in one line.
export function summary(lab) {
  const [text, tone] = conditionOf(lab);
  return { image: lab.busy ? icon("running") : lamp(tone, text), title: said(titleOf(lab), lab.language), text: [apart(lab["certification-title"]), rate([lab])].filter(Boolean).join(" · ") };
}

export function current(lab) {
  if (lab.exam) return h("a", { class: "button", href: `/attempts/${lab.exam}` }, t("exam.go-on"));
  if (!lab.current) return null;
  const { exercise, done } = lab.current;
  const address = `/certifications/${lab.certification}/exercises/${exercise}`;
  return h("a", { class: "button", href: address }, t(done ? "labs.see" : "labs.continue"));
}

export function powers(lab) {
  // That of an exam only works during its time.
  if (lab.exam && !lab.current) return [];
  const disabled = lab.busy;
  const ask = (power) => () => post(`labs/${lab.id}/power`, { power });
  const change = (power, name, tone = "") => button(t(name), () => attempt(ask(power)), tone, { disabled });
  const isInUse = lab.machines.some(isActive);
  const isSaved = lab.machines.some(({ power }) => power === "saved");
  // What a saved machine had in its memory is lost if it cannot be brought back.
  const end = (power, name) => (isSaved ? button(t(name), () => confirm(t(name), t("labs.saved.question"), t(name), ask(power)), "", { disabled }) : change(power, name));
  return [
    // One that was left changing goes on with it.
    !lab.machines.every(isOn) && !(disabled && isInUse) && change("on", "labs.start", "main"),
    // What is in a simulator is kept by its devices, so turning it off is enough.
    isInUse && !lab.simulator && change("saved", "labs.save"),
    isInUse && end("restart", "labs.restart"),
    (isInUse || isSaved) && end("off", "labs.stop"),
  ];
}

// The same, at the end of a card.
export function controls(lab, ...more) {
  const all = [...powers(lab), ...more].filter(Boolean);
  return all.length > 0 && h("div", { class: "note last buttons" }, all);
}

// The machines in a list, with what `side` gives of each one. While one changes it says so next to its
// name, where it takes no room from anything.
export function machines(lab, side) {
  const one = (machine) => {
    const { id, power, addresses } = machine;
    const name = t(`power.${power}`);
    const title = power === "moving" ? [id, " ", h("span", { class: "small soft" }, name)] : id;
    const text = Object.values(addresses).filter(Boolean).join(" · ");
    return line({ image: lamp(POWERS[power], name), title, text, side: side(machine) });
  };
  return lines(lab.machines.map(one), "brief");
}

export const memoryIn = (machine) => h("span", { class: "small soft" }, bytes(machine["memory-mib"] * MIB));

// The account, for the labs that happen in it.
export function inAccount(lab, size) {
  return card(
    { title: t("account.title", { name: nameOf(lab.account ?? lab.environment) }), image: "connections", flush: true, size },
    lab.space.displaced && h("p", { class: "note" }, t("account.displaced")),
    h("div", { class: "note stack tight" }, h("p", { class: "small soft" }, t("account.help")), entrance(lab)),
    resources(lab),
  );
}

// Turns off and on one of which there is only its console.
function pressPower(lab, { id }) {
  const press = () => attempt(() => post(`labs/${lab.id}/machines/${id}/restart`));
  return tool("close", t("labs.console.power", { name: id }), press, { disabled: lab.busy });
}

// The buttons that open the pages of a machine. Those of a network device go through another machine.
function pages(lab, machine) {
  const { id, reach } = machine;
  const open = (page) => () => visit(() => post(`labs/${lab.id}/machines/${id}/pages/${page.id}`));
  const isReached = !reach || lab.machines.some((other) => other.id === reach.machine && isOn(other));
  return machine.pages.map((page) => button(t("labs.page", { title: page.title }), open(page), "small all", { disabled: !isOn(machine) || !isReached }));
}

// Through which machine they go, or why they cannot be opened.
function route({ id, reach }) {
  if (!reach) return null;
  const { machine, address } = reach;
  return machine ? t("labs.page.through", { name: id, machine, address }) : t("labs.page.unreachable", { name: id });
}

// The machines with how to enter, for the screens where they are used.
export function toUse(lab, ...more) {
  return [lab.machines.length > 0 && inMachines(lab, more), lab.space && inAccount(lab)];
}

function inMachines(lab, more) {
  const canEnter = lab.machines.some(({ access }) => access);
  const consoles = lab.machines.filter((machine) => machine.console);
  // In a mock exam, another task can be the one that needs it.
  const isOfAnother = consoles.every((machine) => machine["console-of-another"]);
  const enter = (machine) => {
    const { id, access, power, screen } = machine;
    const disabled = !isOn(machine);
    const terminal = access && tool("copy", t("labs.copy", { name: id }), () => copy(access), { disabled });
    if (machine.console) return [tool("copy", t("labs.console.copy", { name: id }), () => copy(machine.console)), pressPower(lab, machine)];
    if (screen) return [tool("screen", t("labs.screen.of", { name: id }), () => show(lab, machine), { disabled }), terminal, ...pages(lab, machine)];
    if (access) return [terminal, ...pages(lab, machine)];
    return canEnter && power !== "moving" && h("span", { class: "small soft" }, t("labs.closed"));
  };
  return card(
    { title: t("lab.machines"), image: "labs", side: !lab.exam && h("a", { href: `/labs/${lab.id}` }, t("lab.title")), flush: true },
    canEnter && h("p", { class: "note thin small soft" }, t(lab.machines.some(({ screen }) => screen) ? "labs.enter.help" : "labs.copy.help")),
    consoles.length > 0 && h("p", { class: "note thin small soft" }, t(isOfAnother ? "labs.console.shared" : "labs.console.help")),
    machines(lab, enter),
    lab.machines.map(route).filter(Boolean).map((text) => h("p", { class: "note thin small soft" }, text)),
    passwords(lab),
    controls(lab, ...more),
  );
}

// Those of its machines, which are almost always the same one.
function passwords({ machines }) {
  const all = [...new Map(machines.filter(hasUser).map((machine) => [machine.user + machine.password, machine])).values()];
  return all.length > 0 && h("div", { class: "note stack enter" }, all.map(credentials));
}

// Whether it asks who enters. Some systems have a user without a password.
const hasUser = ({ password }) => password !== null;

function credentials({ user, password, system }) {
  const text = password ? (system === "windows" ? "labs.password" : "labs.password.console") : "labs.password.none";
  return [h("p", { class: "small soft" }, t(text, { user })), password && command({ access: password })];
}

// It is opened by the application, because a page cannot.
const show = (lab, { id }) => attempt(() => post(`labs/${lab.id}/machines/${id}/screen`));

// The address of a machine in a network, or why there is none to say.
export function address(machine, network, isShort) {
  // An empty one only has that of its card, which is long.
  const known = !(isShort && machine.empty) && machine.addresses[network];
  if (known) return h("code", {}, known);
  return h("span", { class: "soft" }, t(network in machine.addresses ? "labs.network.link" : "labs.network.none"));
}

// A machine, with everything that there is to say of it.
export function whole(machine, lab) {
  const { networks, machines } = lab;
  const about = [
    bytes(machine["memory-mib"] * MIB),
    t("labs.processors", { count: machine.processors }),
    machine.internet && t("labs.internet"),
  ];
  const addresses = networks.map(({ id }) => [t("labs.network", { name: id }), address(machine, id)]);
  const state = tag(t(`power.${machine.power}`), POWERS[machine.power]);
  // Every machine has the same lines, so that nothing is moved when they are turned on or off.
  const way = machine.access ? "labs.access" : "labs.access.none";
  const enter = isOpen(machine) ? command(machine) : h("p", { class: "command closed small soft" }, t(machine.access ? "labs.access.off" : "labs.closed"));
  const through = route(machine);
  return card(
    { title: machine.id, image: "labs", side: state },
    h("p", { class: "small soft" }, about.filter(Boolean).join(" · ")),
    addresses.length > 0 && facts(addresses),
    machine.console && h("div", { class: "stack enter last" }, h("p", { class: "small soft" }, t(machine.empty ? "labs.console.empty" : "labs.console")), command({ access: machine.console }, pressPower(lab, machine))),
    !machine.console && machines.some(({ access }) => access) && h("div", { class: "stack enter last" }, h("p", { class: "small soft" }, t(way)), enter, isOpen(machine) && [pages(lab, machine), through && h("p", { class: "small soft" }, through)], hasUser(machine) && credentials(machine), machine.screen && button(t("labs.screen"), () => show(lab, machine), "", { disabled: !isOn(machine) })),
  );
}

// What the labs take of this computer.
export function usage({ labs, images }, size) {
  const sum = (list) => bytes(list.reduce((total, value) => total + value, 0));
  const on = labs.filter((lab) => !lab.remote && lab.machines.some(isOn));
  const isHere = (one) => !one.remote;
  const cost = rate(labs);
  return card(
    { title: t("labs.usage"), image: "progress", size },
    facts([
      [t("labs.usage.memory"), sum(on.flatMap((lab) => lab.machines.filter(isOn).map((machine) => machine["memory-mib"] * MIB)))],
      [t("labs.usage.labs"), sum(labs.filter(isHere).map((lab) => lab.size))],
      [t("labs.usage.images"), sum(images.filter(isHere).map((image) => image.size))],
      [t("settings.reserve"), bytes(state.settings["memory-reserve-mib"] * MIB)],
      cost && [t("cost.now"), cost],
    ]),
    h("a", { class: "button", href: "/settings" }, t("menu.settings")),
  );
}

function command({ access }, ...more) {
  return h("div", { class: "command" }, h("code", {}, access), tool("copy", t("copy"), () => copy(access)), more);
}

export function points(lab, size) {
  const disabled = lab.busy;
  // The one that the application makes by itself has no name.
  const name = (point) => point.title || t("points.kept");
  const back = (point) =>
    confirm(
      t("points.restore"),
      t("points.restore.question", { name: name(point) }),
      t("points.restore"),
      () => post(`labs/${lab.id}/points/${point.id}`),
    );
  const forget = (point) => attempt(() => remove(`labs/${lab.id}/points/${point.id}`));
  const items = lab.points.map((point) =>
    line({
      title: name(point),
      text: date(point.created),
      side: [
        tool("cross", t("points.remove", { name: name(point) }), () => forget(point), { disabled }),
        button(t("points.restore"), () => back(point), "small all", { disabled }),
      ],
    }),
  );
  return card(
    { title: t("points.title"), image: "points", size },
    h("p", { class: "small soft" }, t("points.help")),
    items.length > 0 && lines(items),
    button(t("points.add"), () => askPoint(lab), "", { disabled }),
  );
}

function askPoint(lab) {
  const input = h("input", { class: "input", id: "ui:point-title", type: "text", maxlength: "80", autocomplete: "off" });
  const send = () => {
    if (!input.value.trim()) return input.focus();
    input.closest("dialog").close();
    attempt(() => post(`labs/${lab.id}/points`, { title: input.value }));
  };
  const onsubmit = (event) => {
    event.preventDefault();
    send();
  };
  const content = h("form", { class: "stack tight", onsubmit }, h("label", { for: "ui:point-title" }, t("points.name")), input);
  dialog(t("points.add"), content, (close) => [button(t("cancel"), close), button(t("points.add"), send, "main")]);
}

export function askDelete(lab) {
  const machines = t("labs.delete.question", { name: titleOf(lab) });
  confirm(t("labs.delete"), lab.space ? deleted(lab, machines) : machines, t("labs.delete"), () => remove(`labs/${lab.id}`), "danger");
}

// What can be done with one that could not be deleted. It is also tried again without asking.
export function leftovers(lab) {
  if (lab.complete || lab.busy) return [];
  return [button(t("labs.delete-again"), () => attempt(() => remove(`labs/${lab.id}`)), "main"), lab.elsewhere && !lab.exam && forgetter(lab, lab.account ?? lab.environment)];
}

// For what was in a place that is no longer there.
export function forgetter(lab, place) {
  const forget = () => confirm(t("labs.forget"), t("labs.forget.question", { name: nameOf(place) }), t("labs.forget"), () => post(`labs/${lab.id}/forget`), "danger");
  return button(t("labs.forget"), forget, "danger");
}
