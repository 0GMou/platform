// The servers and accounts where there can be labs, besides this computer.

import { get, patch, put, remove } from "../api.js";
import { state } from "../app.js";
import { button, card, facts, h, icon, line, lines, rich, said, tag } from "../dom.js";
import { later, nameOf } from "../costs.js";
import { date, money, t } from "../i18n.js";
import { confirm, dialog, fold, quietly, toast } from "../ui.js";

export async function show() {
  const [all, data] = await Promise.all([get("connections"), get("learner-data")]);
  const connected = all.filter(({ settings }) => settings);
  return {
    title: t("menu.connections"),
    text: t("connections.help"),
    live: ["labs", "settings"],
    content: [all.map((one) => (one.settings ? known(one) : missing(one))), data.map(datum), connected.length > 0 && preferred(connected)],
  };
}

export const addressOf = ({ name }) => `/connections/${name}`;

function missing(one) {
  return card(
    { title: nameOf(one.name), image: "connections", side: one.home?.busy ? tag(t("activity.state.running"), "", "running") : tag(t("connection.none")) },
    h("p", {}, t(`connection.${one.name}.help`)),
    h("a", { class: "button main", href: addressOf(one) }, t("connection.connect")),
  );
}

// The one that is in a machine of this computer, which is looked after as any other lab.
export function inside({ name, labs, home }) {
  return card(
    { title: nameOf(name), image: "connections" },
    h("p", {}, t("connection.home.ready")),
    facts([[t("connections.where"), t("connection.home.here")], [t("menu.labs"), labs > 0 ? h("a", { href: "/labs" }, `${labs}`) : "0"]]),
    h("div", { class: "buttons last" }, h("a", { class: "button", href: `/labs/${home.lab}` }, t("connection.home.see"))),
  );
}

function known(one) {
  if (one.settings.lab) return inside(one);
  const { name, settings, labs, texts } = one;
  const forget = () => confirm(t("connection.forget"), t(`connection.${name}.forget`, { name: texts.place }), t("connection.forget"), () => remove(`connections/${name}`), "danger");
  const list = [
    settings.address && [t("connection.address"), settings.address],
    settings.user && [t("connection.user"), settings.user],
    settings.token && [t("connection.token"), settings.token],
    settings.account && [t("connection.account"), settings.account],
    settings.region && [t("connection.region"), settings.region],
    one.budget && [t("connection.spent"), money(one.budget.amount)],
    [t("menu.labs"), labs > 0 ? h("a", { href: "/labs" }, `${labs}`) : "0"],
  ];
  const works = () => h("p", {}, tag(t("connection.works"), "good"));
  return card(
    { title: nameOf(name), image: "connections" },
    facts(list),
    one.budget && limit(),
    later(`check ${name}`, () => get(`connections/${name}`), works),
    name === "cloud:aws" && later(`balance ${name}`, () => get(`connections/${name}/balance`), balance, () => null),
    later(`lost ${name}`, () => get(`connections/${name}/lost`), (found) => lost(name, found), () => null),
    name === "cloud:aws" && fold(`policy ${name}`, {}, t("connection.policy"), h("p", { class: "small soft" }, t("connection.policy.again")), copying(t("connection.policy.copy"), texts.policy)),
    texts.remove && fold(`remove ${name}`, {}, t("connection.undo"), h("p", { class: "small soft" }, t(`connection.${name}.undo`)), copying(t("connection.script.copy"), texts.remove)),
    h("div", { class: "buttons last" }, h("a", { class: "button", href: addressOf(one) }, t("connection.change")), button(t("connection.forget"), forget, "danger", { disabled: labs > 0 })),
  );
}

// The most that the labs can cost in a month. Zero is without a limit.
function limit() {
  const current = state.settings["cloud-limit"];
  const amounts = [...new Set([2, 5, 10, 20, 50, current])].filter(Boolean).sort((one, other) => one - other);
  const option = (amount) => h("option", { value: `${amount}`, selected: amount === current }, amount ? money(amount) : t("connection.limit.none"));
  const onchange = (event) => quietly(() => patch("settings", { "cloud-limit": Number(event.target.value) }));
  const select = h("select", { id: "cloud-limit", onchange }, [...amounts, 0].map(option));
  return lines([line({ title: h("label", { for: "cloud-limit" }, t("connection.limit")), text: t("connection.limit.help"), side: select })]);
}

// What Amazon gives for free. An account from before it does not say anything.
function balance(found) {
  if (!found?.["is-active"] || found.left == null) return null;
  const until = typeof found.until === "number" ? found.until : Date.parse(found.until) / 1000;
  return [
    facts([[t("connection.balance"), money(found.left)], until > 0 && [t("connection.balance.until"), date(until)]]),
    found["is-free"] && h("p", { class: "small soft" }, t("connection.balance.free")),
  ];
}

// What there is in it of labs that this computer does not know.
function lost(name, found) {
  if (!found.length) return null;
  const erase = (one) => () =>
    confirm(t("lost.delete"), t("lost.delete.question", { names: one.names.join(", ") }), t("lost.delete"), () => remove(`connections/${name}/lost/${one.id}`), "danger");
  const row = (one) => line({ image: icon("labs"), title: one.id, text: one.names.join(" · "), side: button(t("lost.delete"), erase(one), "small danger") });
  return [h("div", { class: "message notice stack tight" }, h("strong", {}, t("lost.title")), h("p", { class: "small" }, t("lost.help"))), lines(found.map(row))];
}

// What is copied can depend on what is written when it is copied.
export function copying(text, content, look = "") {
  const copy = () =>
    quietly(async () => {
      await navigator.clipboard.writeText(typeof content === "function" ? content() : content);
      toast(t("labs.copied"));
    });
  return button(text, copy, look);
}

// What a certification asks for, because only the learner has it.
function datum(one) {
  const { title, given, certification, language } = one;
  const address = `learner-data/${certification}/${one.id}`;
  const forget = () => confirm(t("data.forget"), t("data.forget.question", { name: title }), t("data.forget"), () => remove(address), "danger");
  return card(
    { title: said(title, language), image: "connections", side: given ? tag(t("data.given"), "good") : tag(t("data.none"), "notice") },
    facts([[t("own.for"), said(one["certification-title"], language)]]),
    help(one),
    h("div", { class: "buttons last" }, button(t(given ? "data.change" : "data.write"), () => write(one, address), given ? "" : "main"), given && button(t("data.forget"), forget, "danger")),
  );
}

// How the datum is, and where the learner gets it.
const help = ({ instructions, url, language }) => [
  rich(instructions, language),
  url && h("p", {}, h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, t("own.official"))),
];

// What it says when it fails stays in the dialog.
function write(one, address) {
  const { title, secret } = one;
  const input = h("input", { class: "input", id: "datum", type: secret ? "password" : "text", autocomplete: "off", spellcheck: "false" });
  const failure = h("p", { class: "message bad", role: "alert", hidden: true });
  const send = async (close) => {
    failure.hidden = true;
    try {
      await put(address, { value: input.value });
      close();
    } catch (error) {
      failure.textContent = error.message;
      failure.hidden = false;
    }
  };
  const onsubmit = (event) => {
    event.preventDefault();
    send(() => input.closest("dialog").close());
  };
  const field = h("div", { class: "field" }, h("label", { for: input.id }, said(title, one.language)), input);
  const content = h("form", { class: "stack", onsubmit }, help(one), field, failure, h("p", { class: "small soft" }, t("data.kept")));
  dialog(t("data.write"), content, (close) => [button(t("cancel"), close), button(t("data.write"), () => send(close), "main")]);
}

function preferred(connected) {
  const current = state.settings.environment;
  const options = [["", t("connections.automatic")], ...connected.map(({ name }) => [name, nameOf(name)])];
  const onchange = (event) => quietly(() => patch("settings", { environment: event.target.value || null }));
  const select = h("select", { id: "environment", onchange }, options.map(([value, text]) => h("option", { value, selected: value === (current ?? "") }, text)));
  return card(
    { title: t("connections.preferred"), image: "settings", flush: true },
    lines([line({ title: h("label", { for: "environment" }, t("connections.where")), text: t("connections.preferred.help"), side: select })]),
  );
}
