// Pieces of a lab that several screens share.

import { post, remove } from "./api.js";
import { bar, button, card, facts, h, icon, lamp, line, lines, tag, tool } from "./dom.js";
import { bytes, date, t } from "./i18n.js";
import { attempt, confirm, dialog, problem, toast } from "./ui.js";

const POWERS = { on: "good", off: "", saved: "notice", moving: "", missing: "bad", silent: "bad" };

const MIB = 1024 * 1024;

// Operations of the record that happen in a lab. Its own screens already show them.
export const OPERATIONS = [
  "exam-discard",
  "exam-grade",
  "exam-pause",
  "exam-prepare",
  "exam-restore",
  "exam-resume",
  "exam-task",
  "exercise",
  "grade",
  "lab-start",
  "lab-save",
  "lab-stop",
  "lab-restart",
  "lab-delete",
  "point-add",
  "point-restore",
  "point-remove",
];

// What is being done with a lab now. The events replace it while it advances.
export function stage(place, now) {
  const text = t(now ? `stage.${now.name}` : "activity.state.running");
  return h(
    "div",
    { class: "stack tight grow", "data-place": place, role: "status" },
    h("div", { class: "row" }, icon("running"), text),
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
    attempt(() => post("cancel", { place: view.place }));
  };
  return h("div", { class: "message row over" }, stage(view.place, view.stage), canCancel && button(t("cancel"), cancel));
}

export function lastProblem(view) {
  const found = view.problem;
  if (!found) return null;
  const { error, detail, facts, labs = [] } = found;
  // Only these two are amounts of space.
  const space = ["not-enough-memory", "not-enough-disk"].includes(error) && facts;
  const amount = (name) => bytes(facts[name] * MIB);
  const message = [t(`error.${error}`), space && t("labs.missing", { needed: amount("needed"), free: amount("free") })];
  return problem({ message: message.filter(Boolean).join(" "), detail }, labs.length > 0 && others(labs));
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
const isOpen = (machine) => isOn(machine) && machine.access;

// Memory that its machines have now, in bytes.
export function memoryOf(lab) {
  return lab.machines.reduce((sum, machine) => sum + machine["memory-mib"], 0) * MIB;
}

// Text and tone of how all of it is.
function conditionOf({ machines: all }) {
  const [{ power }] = all;
  if (all.every((machine) => machine.power === power)) return [t(`labs.power.${power}`), POWERS[power]];
  return [t("labs.some-on", { on: all.filter(isOn).length, total: all.length }), "notice"];
}

export function stateOf(lab) {
  return lab.busy ? tag(t("activity.state.running"), "", "running") : tag(...conditionOf(lab));
}

export function aboutOf(lab) {
  return [lab["certification-title"], t("labs.machines", { count: lab.machines.length }), t("labs.memory", { amount: bytes(memoryOf(lab)) })].join(" · ");
}

// A lab in one line.
export function summary(lab) {
  const [text, tone] = conditionOf(lab);
  return { image: lab.busy ? icon("running") : lamp(tone, text), title: lab.title, text: aboutOf(lab) };
}

export function current(lab) {
  if (lab.exam) return h("a", { class: "button", href: `/attempts/${lab.exam}` }, t("exam.go-on"));
  const { exercise, done } = lab.current;
  const address = `/certifications/${lab.certification}/exercises/${exercise}`;
  return h("a", { class: "button", href: address }, t(done ? "labs.see" : "labs.continue"));
}

export function powers(lab) {
  // That of an exam only works during its time.
  if (lab.exam && !lab.current) return [];
  const disabled = lab.busy;
  const change = (power, name, tone = "") => button(t(name), () => attempt(() => post(`labs/${lab.id}/power`, { power })), tone, { disabled });
  const someOn = lab.machines.some(isOn);
  return [
    !lab.machines.every(isOn) && change("on", "labs.start", "main"),
    someOn && change("saved", "labs.save"),
    someOn && change("restart", "labs.restart"),
    someOn && change("off", "labs.stop"),
  ];
}

// The same, at the end of a card.
export function controls(lab) {
  const all = powers(lab);
  return all.length > 0 && h("div", { class: "buttons" }, all);
}

// The machines, only with how they are.
export function inside(lab) {
  const one = ({ id, power, "memory-mib": memory }) =>
    line({ image: lamp(POWERS[power], t(`power.${power}`)), title: id, side: h("span", { class: "small soft" }, bytes(memory * MIB)) });
  return lines(lab.machines.map(one));
}

// The machines, their addresses and how to enter.
export function machines(lab) {
  return [howToEnter(lab), h("ul", { class: "machines" }, eachMachine(lab).map((content) => h("li", {}, content)))];
}

export function howToEnter(lab) {
  return lab.machines.some(isOpen) && h("p", { class: "small soft" }, t("labs.access"));
}

// What there is to say of each machine.
export function eachMachine(lab) {
  const canEnter = lab.machines.some(isOpen);
  return lab.machines.map((machine) => one(machine, lab.networks, canEnter));
}

// When some can be entered, the others say why they cannot in the same place.
function one(machine, networks, canEnter) {
  const about = [
    bytes(machine["memory-mib"] * MIB),
    t("labs.processors", { count: machine.processors }),
    machine.internet && t("labs.internet"),
  ];
  const addresses = networks.map(({ id }) => machine.addresses[id] && [t("labs.network", { name: id }), h("code", {}, machine.addresses[id])]);
  return [
    h(
      "div",
      { class: "stack tight" },
      h("div", { class: "row spread" }, h("strong", {}, machine.id), tag(t(`power.${machine.power}`), POWERS[machine.power], machine.power === "moving" ? "running" : undefined)),
      h("p", { class: "small soft" }, about.filter(Boolean).join(" · ")),
    ),
    // Before the networks, which are not the same in all, so that it is in the same place.
    isOpen(machine) ? command(machine) : canEnter && !machine.access && h("p", { class: "command closed small soft" }, t("labs.closed")),
    addresses.some(Boolean) && facts(addresses),
  ];
}

function command({ access: text }) {
  const code = h("code", {}, text);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      toast(t("labs.copied"));
    } catch {
      // Some browsers do not let a page write there. It stays selected to copy it by hand.
      getSelection().selectAllChildren(code);
      toast(t("labs.not-copied"));
    }
  };
  return h("div", { class: "command" }, code, tool("copy", t("copy"), copy));
}

export function points(lab) {
  const disabled = lab.busy;
  const back = (point) =>
    confirm(
      t("points.restore"),
      t("points.restore.question", { name: point.title }),
      t("points.restore"),
      () => post(`labs/${lab.id}/points/${point.id}`),
    );
  const forget = (point) => attempt(() => remove(`labs/${lab.id}/points/${point.id}`));
  const items = lab.points.map((point) =>
    line({
      title: point.title,
      text: date(point.created),
      side: [
        tool("cross", t("points.remove", { name: point.title }), () => forget(point), { disabled }),
        button(t("points.restore"), () => back(point), "small all", { disabled }),
      ],
    }),
  );
  return card(
    { title: t("points.title"), image: "points" },
    h("p", { class: "small soft" }, t("points.help")),
    items.length > 0 && lines(items),
    button(t("points.add"), () => askPoint(lab), "", { disabled }),
  );
}

function askPoint(lab) {
  const input = h("input", { class: "input", id: "point-title", type: "text", maxlength: "80", autocomplete: "off" });
  const send = () => {
    if (!input.value.trim()) return input.focus();
    input.closest("dialog").close();
    attempt(() => post(`labs/${lab.id}/points`, { title: input.value }));
  };
  const onsubmit = (event) => {
    event.preventDefault();
    send();
  };
  const content = h("form", { class: "stack tight", onsubmit }, h("label", { for: "point-title" }, t("points.name")), input);
  dialog(t("points.add"), content, (close) => [button(t("cancel"), close), button(t("points.add"), send, "main")]);
}

export function askDelete(lab) {
  confirm(t("labs.delete"), t("labs.delete.question", { name: lab.title }), t("labs.delete"), () => remove(`labs/${lab.id}`), "danger");
}
