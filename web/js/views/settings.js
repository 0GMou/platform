// Language, updates, copies of the data and information about the application.

import { get, patch, post } from "../api.js";
import { state } from "../app.js";
import { button, card, facts, h, line, lines } from "../dom.js";
import { bytes, date, languageName, t } from "../i18n.js";
import { attempt, confirm, fold } from "../ui.js";

export async function show() {
  const copies = await get("backups");
  return {
    title: t("menu.settings"),
    live: ["library", "settings"],
    content: h("div", { class: "halves" }, [
      h("div", { class: "stack" }, language(), theme(), updates()),
      h("div", { class: "stack" }, labs(), backups(copies), about()),
    ]),
  };
}

const change = (name, value) => attempt(() => patch("settings", { [name]: value }));

// One of a few values of a setting, each with its text.
function choices(name, values, legend) {
  const options = values.map(([value, text]) => {
    const properties = {
      type: "radio",
      name,
      id: `${name}-${value}`,
      checked: state.settings[name] === value,
      onchange: () => change(name, value),
    };
    return h("label", { class: "choice" }, h("input", properties), h("span", {}, text));
  });
  return h("fieldset", { class: "choices", "aria-label": legend }, options);
}

function theme() {
  const values = [["dark", t("theme.dark")], ["light", t("theme.light")]];
  return card({ title: t("settings.theme"), image: "light" }, choices("theme", values, t("settings.theme")));
}

function language() {
  const current = state.settings.language;
  const options = [
    h("option", { value: "", selected: !current }, t("settings.language.browser")),
    state.languages.map((tag) => h("option", { value: tag, selected: tag === current }, languageName(tag))),
  ];
  const onchange = (event) => change("language", event.target.value || null);
  const select = h("select", { id: "language", onchange }, options);
  return card({ title: t("settings.language"), image: "language" }, h("label", { for: "language", class: "soft" }, t("settings.language.help")), h("div", {}, select));
}

function updates() {
  const properties = {
    type: "checkbox",
    id: "automatic-updates",
    checked: state.settings["automatic-updates"],
    onchange: (event) => change("automatic-updates", event.target.checked),
  };
  return card(
    { title: t("settings.updates"), image: "catalog" },
    h("label", { class: "choice" }, h("input", properties), h("span", {}, t("settings.updates.automatic"))),
    h("p", { class: "small soft" }, t("settings.updates.help")),
  );
}

function labs() {
  const values = ["save", "keep"].map((value) => [value, t(`settings.labs.${value}`)]);
  return card(
    { title: t("menu.labs"), image: "labs" },
    h("p", { class: "soft" }, t("settings.labs")),
    choices("labs-on-close", values, t("settings.labs")),
    h("label", { for: "reserve", class: "soft" }, t("settings.reserve")),
    h("div", {}, reserve()),
  );
}

function reserve() {
  const current = state.settings["memory-reserve-mib"];
  const amounts = [...new Set([1024, 2048, 4096, 8192, current])].sort((one, other) => one - other);
  const option = (amount) => h("option", { value: `${amount}`, selected: amount === current }, bytes(amount * 1024 * 1024));
  const onchange = (event) => change("memory-reserve-mib", Number(event.target.value));
  return h("select", { id: "reserve", onchange }, amounts.map(option));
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
    h("p", { class: "soft" }, t("backup.help")),
    h("div", { class: "row" }, button(t("backup.export"), save), button(t("backup.import"), () => input.click()), input),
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
    { title: t("settings.about"), image: "about" },
    facts(list),
    h(
      "p",
      { class: "row small" },
      h("a", { href: state.repository, ...outside }, t("settings.source")),
      h("a", { href: "/brand/typography-license.txt", ...outside }, t("settings.typography")),
    ),
  );
}
