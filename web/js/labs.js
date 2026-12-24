// Pieces of a lab that several screens share.

import { post, remove } from "./api.js";
import { bar, button, h, icon, tag } from "./dom.js";
import { bytes, date, t } from "./i18n.js";
import { attempt, confirm, dialog, problem, remembered, toast } from "./ui.js";

const POWERS = { on: ["good", "check"], off: [""], saved: ["notice"], moving: ["", "running"], missing: ["bad", "cross"] };

const MIB = 1024 * 1024;

// Operations of the record that happen in a lab. Its own screens already show them.
export const OPERATIONS = [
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

export function working(view) {
  const cancel = (event) => {
    event.target.disabled = true;
    attempt(() => post("cancel", { place: view.place }));
  };
  return h("div", { class: "message row" }, stage(view.place, view.stage), button(t("cancel"), cancel));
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

const isOpen = (machine) => machine.power === "on" && machine.access;
const isOn = (lab) => lab.machines.every((machine) => machine.power === "on");

// The machines, how to enter and everything that can be done with them.
export function machines(lab) {
  const power = (wanted) => () => attempt(() => post(`labs/${lab.id}/power`, { power: wanted }));
  const on = isOn(lab);
  const disabled = lab.busy;
  const someOn = lab.machines.some((machine) => machine.power === "on");
  return h(
    "div",
    { class: "stack" },
    lab.machines.map((machine) => row(machine)),
    lab.machines.some(isOpen) && h("p", { class: "small soft" }, t("labs.access")),
    lab.machines.filter(isOpen).map((machine) => command(machine.access)),
    (lab.machines.length > 1 || lab.networks.length > 1) && map(lab),
    h(
      "div",
      { class: "row" },
      !on && button(t("labs.start"), power("on"), "main", { disabled }),
      someOn && button(t("labs.save"), power("saved"), "", { disabled }),
      someOn && button(t("labs.restart"), power("restart"), "", { disabled }),
      someOn && button(t("labs.stop"), power("off"), "", { disabled }),
      button(t("labs.delete"), () => askDelete(lab), "danger", { disabled }),
    ),
    points(lab),
  );
}

function row(machine) {
  const facts = [
    t("labs.memory", { amount: bytes(machine["memory-mib"] * MIB) }),
    t("labs.processors", { count: machine.processors }),
    ...Object.values(machine.addresses),
    machine.internet && t("labs.internet"),
    !machine.access && t("labs.closed"),
  ];
  const [tone, image] = POWERS[machine.power];
  return h(
    "div",
    { class: "row" },
    h("strong", {}, machine.id),
    tag(t(`power.${machine.power}`), tone, image),
    h("span", { class: "small soft" }, facts.filter(Boolean).join(" · ")),
  );
}

// Which machine is in which network, and with which address.
function map(lab) {
  const cell = (machine, network) => machine.addresses[network.id] ?? "";
  return remembered(
    `map ${lab.id}`,
    t("labs.map"),
    h(
      "div",
      { class: "text" },
      h(
        "table",
        {},
        h("tr", {}, h("th", {}, t("labs.network")), lab.machines.map((machine) => h("th", { scope: "col" }, machine.id))),
        lab.networks.map((network) =>
          h(
            "tr",
            {},
            h("th", { scope: "row" }, network.id, h("br"), network.cidr),
            lab.machines.map((machine) => h("td", {}, cell(machine, network))),
          ),
        ),
      ),
    ),
  );
}

function command(text) {
  const copy = () =>
    attempt(async () => {
      await navigator.clipboard.writeText(text);
      toast(t("labs.copied"));
    });
  return h("div", { class: "command" }, h("code", {}, text), button(t("copy"), copy));
}

function points(lab) {
  const back = (point) =>
    confirm(
      t("points.restore"),
      t("points.restore.question", { name: point.title }),
      t("points.restore"),
      () => post(`labs/${lab.id}/points/${point.id}`),
    );
  const items = lab.points.map((point) =>
    h(
      "li",
      {},
      h(
        "div",
        { class: "item" },
        h("span", { class: "name" }, point.title),
        h("span", { class: "small soft" }, date(point.created)),
        button(t("points.restore"), () => back(point), "", { disabled: lab.busy }),
        button(t("points.remove"), () => attempt(() => remove(`labs/${lab.id}/points/${point.id}`)), "", { disabled: lab.busy }),
      ),
    ),
  );
  return remembered(
    `points ${lab.id}`,
    t("points.title") + (lab.points.length ? ` (${lab.points.length})` : ""),
    h(
      "div",
      { class: "stack" },
      h("p", { class: "small soft" }, t("points.help")),
      items.length > 0 && h("ul", { class: "items" }, items),
      h("div", {}, button(t("points.add"), () => askPoint(lab), "", { disabled: lab.busy })),
    ),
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
  dialog(t("points.add"), content, (close) => [button(t("points.add"), send, "main"), button(t("cancel"), close)]);
}

function askDelete(lab) {
  confirm(t("labs.delete"), t("labs.delete.question", { name: lab.title }), t("labs.delete"), () => remove(`labs/${lab.id}`), "danger");
}
