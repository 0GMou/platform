// Language, updates, copies of the data, information about the application and how to delete everything.

import { get, patch, post } from "../api.js";
import { state } from "../app.js";
import { deleted } from "../costs.js";
import { button, card, facts, h, line, lines, segments, toggle } from "../dom.js";
import { bytes, date, languageName, t } from "../i18n.js";
import { attempt, confirm, fold, quietly } from "../ui.js";

export async function show() {
  const copies = await get("backups");
  return {
    title: t("menu.settings"),
    live: ["library", "settings"],
    content: [general(), labs(), backups(copies), about(), erase()],
  };
}

const change = (name, value) => quietly(() => patch("settings", { [name]: value }));

// A name at one side, and what changes it at the other.
function choice(id, title, control, text) {
  return line({ title: h("label", { for: id }, title), text, side: control });
}

function general() {
  const current = state.settings.language;
  const options = [
    h("option", { value: "", selected: !current }, t("settings.language.browser")),
    state.languages.map((tag) => h("option", { value: tag, selected: tag === current }, languageName(tag))),
  ];
  const select = h("select", { id: "ui:language", onchange: (event) => change("language", event.target.value || null) }, options);
  const themes = ["dark", "light"].map((name) => [name, t(`theme.${name}`)]);
  return card(
    { title: t("settings.general"), image: "settings", flush: true },
    lines([
      choice("ui:language", t("settings.language"), select, t("settings.language.help")),
      line({ title: t("settings.theme"), side: segments(t("settings.theme"), themes, state.settings.theme, (value) => change("theme", value)) }),
      updates(),
    ]),
  );
}

function updates() {
  return toggle({
    id: "ui:automatic-updates",
    title: t("settings.updates.automatic"),
    text: t("settings.updates.help"),
    checked: state.settings["automatic-updates"],
    onchange: (event) => change("automatic-updates", event.target.checked),
  });
}

function labs() {
  const keep = toggle({
    id: "ui:labs-on-close",
    title: t("settings.labs.keep"),
    text: t("settings.labs.save"),
    checked: state.settings["labs-on-close"] === "keep",
    onchange: (event) => change("labs-on-close", event.target.checked ? "keep" : "save"),
  });
  return card(
    { title: t("menu.labs"), image: "labs", flush: true },
    lines([keep, choice("ui:reserve", t("settings.reserve"), reserve(), t("settings.reserve.help"))]),
  );
}

function reserve() {
  const current = state.settings["memory-reserve-mib"];
  const amounts = [...new Set([1024, 2048, 4096, 8192, current])].sort((one, other) => one - other);
  const option = (amount) => h("option", { value: `${amount}`, selected: amount === current }, bytes(amount * 1024 * 1024));
  const onchange = (event) => change("memory-reserve-mib", Number(event.target.value));
  return h("select", { id: "ui:reserve", onchange }, amounts.map(option));
}

function backups(copies) {
  const input = h("input", { type: "file", accept: ".json,application/json", hidden: true });
  const restore = (path, body) =>
    confirm(t("backup.import"), t("backup.import.question"), t("backup.import"), () => post(path, body));
  input.addEventListener("change", async () => {
    const [file] = input.files;
    input.value = "";
    if (file) restore("backup", await file.text());
  });
  const save = () =>
    attempt(async () => {
      const content = JSON.stringify(await get("backup"));
      const address = URL.createObjectURL(new Blob([content], { type: "application/json" }));
      const now = new Date();
      const day = [now.getFullYear(), now.getMonth() + 1, now.getDate()].map((part) => `${part}`.padStart(2, "0"));
      h("a", { href: address, download: `${t("backup.file")}-${day.join("-")}.json` }).click();
      setTimeout(() => URL.revokeObjectURL(address), 60_000);
    });
  const rows = copies.map((copy) =>
    line({ title: date(copy), side: button(t("backup.restore"), () => restore(`backups/${copy}`), "small") }),
  );
  return card(
    { title: t("settings.backup"), image: "systems" },
    h("p", { class: "small soft" }, t("backup.help")),
    button(t("backup.export"), save),
    button(t("backup.import"), () => input.click()),
    input,
    copies.length > 0 && fold("backups", {}, t("backup.automatic", { count: copies.length }), lines(rows)),
  );
}

function about() {
  const list = [
    [t("settings.version"), state.version],
    [t("settings.standard"), state.standard],
    [t("settings.folder"), state.folder],
  ];
  const outside = { target: "_blank", rel: "noopener noreferrer" };
  return card(
    { title: t("settings.about"), image: "about", size: "grows" },
    facts(list),
    h(
      "p",
      { class: "row small" },
      h("a", { href: state.repository, ...outside }, t("settings.source")),
      h("a", { href: "/brand/typography-license.txt", ...outside }, t("settings.typography")),
    ),
  );
}

function erase() {
  const ask = () =>
    attempt(async () => {
      // What is in an account is seen before deleting it.
      const [{ labs: all }, now] = await Promise.all([get("labs"), get("state")]);
      const spaces = all.filter((lab) => lab.space).map((lab) => deleted(lab, lab.title));
      confirm(t("erase"), h("div", { class: "stack" }, h("p", {}, t("erase.question")), now["has-permission"] && h("p", {}, t("erase.permission")), spaces), t("erase"), () => post("erase"), "danger");
    });
  return card({ title: t("erase"), image: "cross" }, h("p", { class: "small soft" }, t("erase.help")), button(t("erase"), ask, "danger"));
}
