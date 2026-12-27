// What a lab costs in another computer, and what the learner has in an account of the cloud.

import { post } from "./api.js";
import { button, facts, h, icon, line, lines, tool } from "./dom.js";
import { date, money, t } from "./i18n.js";
import { attempt, confirm, problem, quietly, toast, visit } from "./ui.js";

export const nameOf = (environment) => t(`environment.${environment}`);

export const needsPrice = (view) => !view.busy && view.problem?.error === "cost-not-accepted";

// What it would cost to make a lab, with the button to do it anyway.
export function price({ problem: { facts: found } }, accept) {
  const { environment, cost, account, resources, made, changed, problem: failure } = found;
  return [
    changed && h("p", { class: "message" }, t("cost.changed")),
    environment && [
      h("p", {}, t("cost.before", { name: nameOf(environment) })),
      cost && facts(pricesOf(cost)),
      failure && h("p", { class: "message bad" }, t("cost.unknown", { reason: t(`error.${failure.error}`) })),
      h("p", { class: "small soft" }, t("cost.help")),
    ],
    account && [
      h("p", {}, t("cost.account", { name: nameOf(account) })),
      h("div", { class: "row" }, resources.map((kind) => h("code", { class: "small" }, kind))),
      made.length > 0 && [h("p", {}, t("cost.made")), lines(made.map(ready), "brief")],
      h("p", { class: "small soft" }, t("cost.account.help")),
    ],
    button(t("cost.accept"), accept, "main"),
  ];
}

// Something that the application makes by itself, with everything that decides what it costs.
function ready({ resource, name, properties }) {
  const shown = (value) => (typeof value === "object" ? JSON.stringify(value) : `${value}`);
  const details = Object.entries(properties ?? {}).map(([key, value]) => `${key}: ${shown(value)}`);
  return line({ title: name, text: [resource, ...details].join(" · ") });
}

function pricesOf(cost) {
  return [
    [t("cost.on"), t("cost.hour", { amount: money(cost["on-hour"]) })],
    [t("cost.off"), t("cost.month", { amount: money(cost["off-month"]) })],
    cost["copy-month"] > 0 && [t("cost.point"), t("cost.point.month", { amount: money(cost["copy-month"]) })],
  ];
}

const isAnyOn = (lab) => lab.machines.some(({ power }) => power === "on");

// What some labs cost now, in few words. Nothing if none of them is paid.
export function rate(labs) {
  const paid = labs.filter((lab) => lab.cost);
  if (!paid.length) return null;
  const on = paid.filter(isAnyOn);
  const sum = (list, name) => money(list.reduce((total, lab) => total + lab.cost[name], 0));
  return on.length ? t("cost.hour", { amount: sum(on, "on-hour") }) : t("cost.month", { amount: sum(paid, "off-month") });
}

export const costs = (lab) => (lab.cost ? facts(pricesOf(lab.cost)) : null);

// Whether something is still being paid although the application is closed.
export const isPaid = (lab) => Boolean(lab.cost || lab.space?.own.length || lab.space?.unclear.length);

// The account.

// The key only lasts for a while, so it is asked for each time.
export function entrance(lab) {
  const open = () => visit(() => post(`labs/${lab.id}/entry`));
  const copy = async (system) => {
    const { variables } = await post(`labs/${lab.id}/entry`);
    const one = ([name, value]) => (system === "windows" ? `$env:${name}="${value}"` : `export ${name}="${value}"`);
    await navigator.clipboard.writeText(Object.entries(variables).map(one).join("\n"));
    toast(t("account.copied"));
  };
  const own = navigator.userAgent.includes("Windows") ? "windows" : "linux";
  // It is also used from the machines of the lab, which can have another system.
  const systems = [...new Set([own, ...lab.machines.map(({ system }) => system)])].filter((system) => ["windows", "linux"].includes(system));
  const nameIn = (system) => t(systems.length > 1 ? `account.copy.${system}` : "account.copy");
  const extra = { disabled: lab.busy || !lab.complete };
  return h("div", { class: "buttons" }, button(t("account.open"), open, "main", extra), systems.map((system) => button(nameIn(system), () => quietly(() => copy(system)), "", extra)));
}

const claim = (lab, resources, own) => attempt(() => post(`labs/${lab.id}/resources`, { resources, own }));

// What the lab has in the account. It is what will be deleted with it.
export function resources(lab) {
  const { own, unclear, seen } = lab.space;
  const extra = { disabled: lab.busy };
  const not = (one) =>
    confirm(t("account.not-own"), t("account.not-own.question", { name: one.id }), t("account.not-own"), () => post(`labs/${lab.id}/resources`, { resources: [one], own: false }));
  const row = (one, side) => line({ image: icon("systems"), title: one.id, text: one.kind, side });
  return [
    unclear.length > 0 && [
      h("div", { class: "note stack tight" }, h("p", {}, t("account.unclear")), h("p", { class: "small soft" }, t("account.unclear.help"))),
      lines(
        unclear.map((one) =>
          row(one, [
            button(t("account.others"), () => claim(lab, [one], false), "small", extra),
            button(t("account.own"), () => claim(lab, [one], true), "small", extra),
          ]),
        ),
      ),
    ],
    own.length > 0
      ? lines(own.map((one) => row(one, tool("cross", t("account.not-own"), () => not(one), extra))), "brief")
      : h("p", { class: "note soft" }, t("account.nothing")),
    h("p", { class: "note thin small soft" }, t("account.seen", { date: date(seen) })),
  ];
}

// What is going to be deleted, with its names. `machines` is what happens to them, if it has any.
export function deleted(lab, machines) {
  if (!lab.space) return h("p", {}, machines);
  return h(
    "div",
    { class: "stack" },
    lab.machines.length > 0 && h("p", {}, machines),
    h("p", {}, t("account.delete.question", { name: lab.title })),
    lab.space.own.length > 0 ? lines(lab.space.own.map((one) => line({ title: one.id, text: one.kind }))) : h("p", { class: "soft" }, t("account.nothing")),
  );
}

// Something that takes a while to be known. Meanwhile it says what was known the last time.
const last = new Map();

export function later(key, work, show, fail = (failure) => problem(failure)) {
  const element = h("div", { class: "stack" });
  const put = (...content) => {
    element.replaceChildren(...content.flat(Infinity).filter(Boolean));
    element.hidden = !element.childElementCount;
  };
  put(last.has(key) ? show(last.get(key)) : h("p", { class: "soft" }, t("connection.looking")));
  work().then(
    (value) => {
      last.set(key, value);
      put(show(value));
    },
    (failure) => {
      last.delete(key);
      put(fail(failure));
    },
  );
  return element;
}
