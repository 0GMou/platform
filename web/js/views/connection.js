// How to connect a server or an account: what to do in it, and what to write here.

import { get, put } from "../api.js";
import { go } from "../app.js";
import { button, card, h } from "../dom.js";
import { nameOf } from "../costs.js";
import { t } from "../i18n.js";
import { dialog, empty, failed, toast } from "../ui.js";
import { copying } from "./connections.js";

const PROXMOX = "proxmox";

// What each one asks for: its name, and whether it is secret.
const FIELDS = {
  [PROXMOX]: [["address"], ["token"], ["key", true]],
  "cloud:aws": [["id"], ["key", true], ["region"]],
};

// Those that every account has from the beginning. Any other one can be written.
const REGIONS = [
  "eu-central-1", "eu-north-1", "eu-west-1", "eu-west-2", "eu-west-3",
  "us-east-1", "us-east-2", "us-west-1", "us-west-2", "ca-central-1", "sa-east-1",
  "ap-northeast-1", "ap-northeast-2", "ap-northeast-3", "ap-south-1", "ap-southeast-1", "ap-southeast-2",
];
const USERS = "https://console.aws.amazon.com/iam/home#/users";

export async function show({ name }) {
  const place = { section: "/connections", trail: [[t("menu.connections"), "/connections"]] };
  const one = (await get("connections")).find((one) => one.name === name);
  if (!one) return { ...place, title: t("error.not-found"), content: empty("connections", t("error.not-found")) };
  return { ...place, title: nameOf(name), text: t(`connection.${name}.help`), content: [steps(one), form(one)] };
}

function steps({ name, texts }) {
  const count = name === PROXMOX ? 3 : 4;
  const text = (index) => h("li", {}, t(`connection.${name}.step-${index + 1}`));
  const outside = { target: "_blank", rel: "noopener noreferrer" };
  return card(
    { title: t(name === PROXMOX ? "connection.prepare" : "connection.make-key"), image: "practice", size: "grows" },
    h("ol", { class: "steps" }, Array.from({ length: count }, (_, index) => text(index))),
    name === PROXMOX
      ? copying(t("connection.script.copy"), texts.prepare)
      : h("div", { class: "buttons" }, copying(t("connection.policy.copy"), texts.policy), h("a", { class: "button", href: USERS, ...outside }, t("connection.users"))),
    h("p", { class: "small soft" }, t(`connection.${name}.limits`)),
  );
}

function form({ name, settings }) {
  const known = { region: REGIONS[2], ...settings };
  const field = ([id, isSecret]) => {
    const input = h("input", {
      class: "input",
      id: `connection-${id}`,
      name: id,
      type: isSecret ? "password" : "text",
      value: isSecret ? "" : (known[id] ?? ""),
      required: true,
      autocomplete: "off",
      spellcheck: "false",
      list: id === "region" ? "regions" : null,
    });
    return h("div", { class: "field" }, h("label", { for: input.id }, t(`connection.${name}.${id}`)), input);
  };
  const send = button(t("connection.connect"), null, "main", { type: "submit" });
  const connect = async (written) => {
    send.disabled = true;
    send.textContent = t("connection.trying");
    try {
      await put(`connections/${name}`, written);
      await go("/connections");
    } catch (failure) {
      if (failure.code === "unknown-certificate") return compare(failure.facts.fingerprint, (fingerprint) => connect({ ...written, fingerprint }));
      // It says which one is wrong.
      const wrong = FIELDS[name].find(([id]) => failure.code === "invalid-request" && failure.detail === id);
      if (wrong) toast(t("connection.wrong", { name: t(`connection.${name}.${wrong[0]}`) }));
      else failed(failure);
    } finally {
      send.disabled = false;
      send.textContent = t("connection.connect");
    }
  };
  const onsubmit = (event) => {
    event.preventDefault();
    connect(Object.fromEntries(new FormData(event.target)));
  };
  return card(
    { title: t("connection.write"), image: "connections", size: "grows" },
    h(
      "form",
      { class: "stack", onsubmit },
      FIELDS[name].map(field),
      name !== PROXMOX && h("datalist", { id: "regions" }, REGIONS.map((region) => h("option", { value: region }))),
      h("p", { class: "small soft" }, t("connection.kept")),
      send,
    ),
  );
}

// The system does not know who signs the certificate of the server, so the learner has to look.
function compare(shown, accept) {
  const content = h("div", { class: "stack" }, h("p", {}, t("connection.compare.help")), h("code", { class: "address" }, shown));
  dialog(t("connection.compare"), content, (close) => [
    button(t("connection.compare.no"), close),
    button(t("connection.compare.yes"), () => {
      close();
      accept(shown);
    }, "main"),
  ]);
}
