// How to connect a server or an account: what to do in it, and what to write here.

import { get, post, put } from "../api.js";
import { go } from "../app.js";
import { button, card, h } from "../dom.js";
import { nameOf } from "../costs.js";
import { t } from "../i18n.js";
import { chooseFolder } from "../files.js";
import { lastProblem, working } from "../labs.js";
import { dialog, empty, failed, toast, warn } from "../ui.js";
import { addressOf, copying, inside } from "./connections.js";

const AMAZON = "cloud:aws";
const CISCO = "simulator:cml";
const ORACLE = "cloud:oci";

// What each one asks for: its name, and whether it is secret.
const FIELDS = {
  proxmox: [["address"], ["token"], ["key", true]],
  [CISCO]: [["address"], ["user"], ["key", true]],
  [ORACLE]: [["answer"]],
  [AMAZON]: [["id"], ["key", true], ["region"]],
};
// The steps to prepare each one. Those that the server has a text for are to copy it.
const STEPS = {
  proxmox: ["prepare", "made", "shown"],
  [CISCO]: ["download", "install", "write"],
  [ORACLE]: ["place", "quotas", "group", "user", "policy", "key", "write"],
  [AMAZON]: ["policy", "user", "key", "write"],
};
// The step that is wrong when it cannot be connected.
const CAUSES = {
  "no-cloud-place": "place", "no-quota": "quotas", "no-cloud-permission": "policy",
  "no-cloud-access": "key", "old-answer": "key",
};

// Those that every account has from the beginning. Any other one can be written.
const REGIONS = [
  "eu-central-1", "eu-north-1", "eu-west-1", "eu-west-2", "eu-west-3",
  "us-east-1", "us-east-2", "us-west-1", "us-west-2", "ca-central-1", "sa-east-1",
  "ap-northeast-1", "ap-northeast-2", "ap-northeast-3", "ap-south-1", "ap-southeast-1", "ap-southeast-2",
];
const SIMULATOR = "https://mkto.cisco.com/cml-free.html";
// Where each one is prepared, if everyone has it in the same place.
const PLACES = {
  [CISCO]: ["connection.simulator", SIMULATOR],
  [ORACLE]: ["connection.oracle", "https://cloud.oracle.com/"],
  [AMAZON]: ["connection.users", "https://console.aws.amazon.com/iam/home#/users"],
};
const LICENSE = "https://www.cisco.com/go/eula";

export async function show({ name }) {
  const place = { section: "/connections", trail: [[t("menu.connections"), "/connections"]] };
  const one = (await get("connections")).find((one) => one.name === name);
  if (!one) return { ...place, title: t("error.not-found"), content: empty("connections", t("error.not-found")) };
  // Only that part changes by itself.
  const isMade = one.home && !one.settings;
  return { ...place, title: nameOf(name), text: t(`connection.${name}.help`), live: isMade ? ["labs"] : [], content: [isMade && home(one), one.settings?.lab && inside(one), !one.home?.lab && [steps(one), form(one)]] };
}

// The one that the application installs in this computer, from what the learner has downloaded.
function home({ name, home: view }) {
  const steps = [1, 2].map((index) => h("li", {}, t(`connection.home.step-${index}`)));
  const list = h("ol", { class: "steps" }, steps);
  const choose = () => chooseFolder(name, t("connection.home.choose"), h("p", { class: "small" }, t("connection.home.files")), (folder) => post(`connections/${name}/install`, { folder }));
  const link = (text, href) => h("a", { class: "button", href, target: "_blank", rel: "noopener noreferrer" }, t(text));
  return card(
    { title: t("connection.home"), image: "labs", size: "wide" },
    h("p", {}, t("connection.home.help")),
    lastProblem(view),
    view.busy
      ? working(view)
      : [
          list,
          h("p", { class: "small soft" }, t("connection.home.limits")),
          h("div", { class: "buttons" }, link("connection.simulator", SIMULATOR), link("connection.home.license", LICENSE), button(t("connection.home.choose"), choose, "main")),
        ],
  );
}

function steps({ name, texts }) {
  // The permissions are only for the region that is written in the form.
  const permissions = (id) => () => texts[id].replaceAll("{region}", document.getElementById("ui:connection-region")?.value.trim());
  const step = (id, index) =>
    h("li", {}, h("p", {}, t(`connection.${name}.step-${index + 1}`, { name: texts.place })), texts[id] && copying(t("copy"), permissions(id), "small"));
  const [text, href] = PLACES[name] ?? [];
  return card(
    { title: t(name === AMAZON ? "connection.make-key" : name === CISCO ? "connection.elsewhere" : "connection.prepare"), image: "practice", size: "grows" },
    h("ol", { class: "steps" }, STEPS[name].map(step)),
    href && h("div", { class: "buttons" }, h("a", { class: "button", href, target: "_blank", rel: "noopener noreferrer" }, t(text))),
    h("p", { class: "small soft" }, t(`connection.${name}.limits`)),
  );
}

function form({ name, settings }) {
  const known = { region: REGIONS[2], ...settings };
  const field = ([id, isSecret]) => {
    // What is pasted there has several lines.
    const input = h(id === "answer" ? "textarea" : "input", {
      class: "input",
      rows: id === "answer" ? 7 : null,
      id: `ui:connection-${id}`,
      name: id,
      type: isSecret ? "password" : "text",
      value: isSecret ? "" : (known[id] ?? ""),
      required: true,
      autocomplete: "off",
      spellcheck: "false",
      list: id === "region" ? "ui:regions" : null,
    });
    return h("div", { class: "field" }, h("label", { for: input.id }, t(`connection.${name}.${id}`)), input);
  };
  const problem = h("p", { class: "message bad", role: "alert", hidden: true });
  // The learner can have gone to another screen, or this one can have been drawn again.
  const say = (text) => {
    if (!problem.isConnected) return warn(h("strong", {}, nameOf(name)), h("div", {}, text));
    problem.textContent = text;
    problem.hidden = false;
  };
  // The cloud can take minutes to know a new key.
  const wait = h("p", { class: "small soft", role: "status", hidden: true }, name === ORACLE && t("connection.waiting"));
  const send = button(t("connection.connect"), null, "main", { type: "submit" });
  const connect = async (written) => {
    send.disabled = true;
    send.textContent = t("connection.trying");
    problem.hidden = true;
    wait.hidden = name !== ORACLE;
    try {
      await put(`connections/${name}`, written);
      if (location.pathname === addressOf({ name })) await go("/connections");
      else toast([h("strong", {}, nameOf(name)), h("div", {}, t("connection.works"))]);
    } catch (failure) {
      if (failure.code === "unknown-certificate") return compare(name, failure.facts.fingerprint, (fingerprint) => connect({ ...written, fingerprint }));
      // It says which one is wrong.
      const wrong = FIELDS[name].find(([id]) => failure.code === "invalid-request" && failure.detail === id);
      const step = STEPS[name].indexOf(CAUSES[failure.code]) + 1;
      if (wrong) say(t("connection.wrong", { name: t(`connection.${name}.${wrong[0]}`) }));
      else if (step) say(`${failure.message} ${t("connection.see-step", { step })}`);
      else failed(failure);
    } finally {
      wait.hidden = true;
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
      name === AMAZON && h("datalist", { id: "ui:regions" }, REGIONS.map((region) => h("option", { value: region }))),
      h("p", { class: "small soft" }, t("connection.kept")),
      problem,
      wait,
      send,
    ),
  );
}

// The system does not know who signs the certificate of the server, so the learner has to look.
function compare(name, shown, accept) {
  const content = h("div", { class: "stack" }, h("p", {}, t(`connection.${name}.compare`)), h("code", { class: "address" }, shown));
  dialog(t("connection.compare"), content, (close) => [
    button(t("connection.compare.no"), close),
    button(t("connection.compare.yes"), () => {
      close();
      accept(shown);
    }, "main"),
  ]);
}
