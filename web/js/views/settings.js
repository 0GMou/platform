// Language, updates, copies of the data and information about the application.

import { get, patch, post } from "../api.js";
import { closeApplication, state } from "../app.js";
import { button, h } from "../dom.js";
import { bytes, date, languageName, t } from "../i18n.js";
import { attempt, confirm } from "../ui.js";

export async function show() {
  const copies = await get("backups");
  return {
    title: t("menu.settings"),
    live: ["library"],
    content: h(
      "div",
      { class: "stack wide" },
      h("h1", {}, t("menu.settings")),
      language(),
      updates(),
      labs(),
      backups(copies),
      about(),
    ),
  };
}

const change = (name, value) => attempt(() => patch("settings", { [name]: value }));

function section(title, ...content) {
  return h("section", { class: "stack" }, h("h2", {}, title), content);
}

function language() {
  const current = state.settings.language;
  const options = [
    h("option", { value: "", selected: !current }, t("settings.language.browser")),
    state.languages.map((tag) => h("option", { value: tag, selected: tag === current }, languageName(tag))),
  ];
  const onchange = (event) => change("language", event.target.value || null);
  const select = h("select", { id: "language", onchange }, options);
  return section(t("settings.language"), h("label", { for: "language", class: "soft" }, t("settings.language.help")), h("div", {}, select));
}

function updates() {
  const properties = {
    type: "checkbox",
    checked: state.settings["automatic-updates"],
    onchange: (event) => change("automatic-updates", event.target.checked),
  };
  return section(
    t("settings.updates"),
    h("label", { class: "choice" }, h("input", properties), h("span", {}, t("settings.updates.automatic"))),
    h("p", { class: "small soft" }, t("settings.updates.help")),
  );
}

function labs() {
  const choices = ["save", "keep"].map((value) => {
    const properties = {
      type: "radio",
      name: "labs-on-close",
      checked: state.settings["labs-on-close"] === value,
      onchange: () => change("labs-on-close", value),
    };
    return h("label", { class: "choice" }, h("input", properties), h("span", {}, t(`settings.labs.${value}`)));
  });
  return section(
    t("menu.labs"),
    h("fieldset", { class: "choices" }, h("legend", { class: "soft" }, t("settings.labs")), choices),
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
    h(
      "li",
      {},
      h(
        "div",
        { class: "item" },
        h("span", { class: "name" }, date(copy)),
        button(t("backup.restore"), () => restore(`backups/${copy}`)),
      ),
    ),
  );
  return section(
    t("settings.backup"),
    h("p", { class: "soft" }, t("backup.help")),
    h("div", { class: "row" }, button(t("backup.export"), save, "main"), button(t("backup.import"), () => input.click()), input),
    copies.length > 0 &&
      h("details", {}, h("summary", {}, t("backup.automatic", { count: copies.length })), h("ul", { class: "items" }, rows)),
  );
}

function about() {
  const facts = [
    [t("settings.version"), state.version],
    [t("settings.standard"), state.standard],
    [t("settings.folder"), state.folder],
  ];
  const outside = { target: "_blank", rel: "noopener noreferrer" };
  return section(
    t("settings.about"),
    h("dl", { class: "facts" }, facts.map(([name, value]) => [h("dt", {}, name), h("dd", {}, value)])),
    h(
      "p",
      { class: "row" },
      h("a", { href: state.repository, ...outside }, t("settings.source")),
      h("a", { href: "/brand/typography-license.txt", ...outside }, t("settings.typography")),
    ),
    h("div", {}, button(t("close"), closeApplication)),
  );
}
