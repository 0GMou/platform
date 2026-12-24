// Linked catalogs, and what each certification asks for before installing it.

import { get, post, remove } from "../api.js";
import { state } from "../app.js";
import { button, h, icon, tag } from "../dom.js";
import { bytes, date, languageName, t } from "../i18n.js";
import { modulesOf } from "../modules/index.js";
import { attempt, confirm, dialog, empty } from "../ui.js";

export async function show() {
  const catalogs = await get("catalogs");
  const refresh = () => attempt(() => post("catalogs/refresh"));
  return {
    title: t("menu.catalog"),
    live: ["library"],
    content: h(
      "div",
      { class: "stack wide" },
      h(
        "div",
        { class: "row spread" },
        h("h1", {}, t("menu.catalog")),
        h(
          "div",
          { class: "row" },
          catalogs.length > 0 && button(t("catalog.refresh"), refresh),
          button(t("catalog.link"), link, "main"),
        ),
      ),
      catalogs.length ? catalogs.map(section) : empty(t("catalog.none")),
    ),
  };
}

function section(catalog) {
  const unlink = () =>
    confirm(
      t("catalog.unlink"),
      t("catalog.unlink.question", { name: catalog.title ?? catalog.address }),
      t("catalog.unlink"),
      () => remove(`catalogs/${catalog.key}`),
    );
  const cards = catalog.certifications.map((item) => h("li", { class: "card" }, card(item, catalog)));
  return h(
    "section",
    { class: "stack" },
    h(
      "div",
      { class: "row spread" },
      h(
        "div",
        { class: "stack tight grow" },
        h("h2", {}, catalog.title ?? catalog.address),
        catalog.description && h("p", { class: "soft" }, catalog.description),
        h("p", { class: "small soft" }, catalog.address),
        catalog.refreshed && h("p", { class: "small soft" }, t("catalog.refreshed", { date: date(catalog.refreshed) })),
      ),
      button(t("catalog.unlink"), unlink),
    ),
    catalog.problem && h("p", { class: "message notice" }, t(`error.${catalog.problem}`)),
    cards.length ? h("ul", { class: "cards" }, cards) : catalog.title && h("p", { class: "soft" }, t("catalog.empty")),
  );
}

function card(item, catalog) {
  const names = modulesOf(item.modules ?? []).map((module) => t(`module.${module.name}`));
  return [
    item.image ? h("img", { class: "picture", src: item.image, alt: "" }) : h("div", { class: "picture" }),
    h(
      "div",
      { class: "body" },
      h("h3", {}, item.title),
      h("p", {}, item.description),
      h("p", { class: "small soft" }, [t("version", { version: item.version }), ...names].join(" · ")),
      h("div", { class: "row actions" }, actions(item, catalog)),
    ),
  ];
}

function actions(item, catalog) {
  if (item.busy) return tag(t("activity.state.running"), "", "running");
  if (item.compatibility !== "supported") return h("p", { class: "message notice small" }, incompatible(item));
  if (!item.installed) return button(t("install"), () => ask(item, catalog), "main");
  return [
    item.update
      ? button(t("update.to", { version: item.version }), () => ask(item, catalog), "main")
      : tag(t("installed"), "good", "check"),
    h("a", { class: "button", href: `/certifications/${item.key}` }, t("open")),
  ];
}

function incompatible(item) {
  const name = `catalog.${item.compatibility}`;
  return t(name, { standard: item.standard, supported: item["supported-standard"] });
}

function link() {
  const input = h("input", {
    class: "input",
    id: "catalog-address",
    type: "text",
    autocomplete: "off",
    spellcheck: "false",
    placeholder: "https://github.com/…",
  });
  const failure = h("p", { class: "message bad", role: "alert", hidden: true });
  const send = async (close) => {
    failure.hidden = true;
    const submit = input.closest("dialog").querySelector(".button.main");
    submit.disabled = true;
    try {
      await post("catalogs", { address: input.value });
      close();
    } catch (error) {
      failure.textContent = error.message;
      failure.hidden = false;
    }
    submit.disabled = false;
  };
  const content = h(
    "form",
    {
      class: "stack",
      onsubmit: (event) => {
        event.preventDefault();
        send(() => input.closest("dialog").close());
      },
    },
    h("label", { for: "catalog-address" }, t("catalog.address")),
    input,
    h("p", { class: "small soft" }, t("catalog.address.help")),
    h("p", { class: "message notice" }, t("catalog.trust", { name: state.brand.name })),
    failure,
  );
  dialog(t("catalog.link"), content, (close) => [
    button(t("catalog.link"), () => send(close), "main"),
    button(t("cancel"), close),
  ]);
}

// Shows everything that the certification asks for. Nothing is downloaded before accepting.
function ask(item, catalog) {
  const install = (close) => () => {
    close();
    attempt(() => post(`certifications/${item.key}/install`));
  };
  const missing = modulesOf(item.modules).filter((module) => !module.available);
  const languages = [item.language, ...Object.keys(item.translations ?? {})];
  const facts = [
    [t("install.origin"), catalog.address],
    [t("install.version"), item.version],
    [t("install.languages"), languages.map(languageName).join(", ")],
    [t("install.license"), item.license],
    [t("install.download"), bytes(item.size)],
  ];
  const content = h(
    "div",
    { class: "stack" },
    h("p", {}, item.description),
    missing.length > 0 &&
      h(
        "p",
        { class: "message notice" },
        t("install.missing", { modules: missing.map((module) => t(`module.${module.name}`)).join(", ") }),
      ),
    list(facts),
    item.labs.map((lab) => h("div", { class: "stack tight" }, h("h3", {}, lab.title), list(requirements(lab)))),
    item.images.map((image) => h("div", { class: "stack tight" }, h("h3", {}, image.title), list(system(image)))),
  );
  const title = item.installed ? t("update.to", { version: item.version }) : item.title;
  dialog(title, content, (close) => [
    button(item.installed ? t("update") : t("install"), install(close), "main"),
    button(t("cancel"), close),
  ]);
}

function list(facts) {
  return h("dl", { class: "facts" }, facts.map(([name, value]) => [h("dt", {}, name), h("dd", {}, value)]));
}

function requirements(lab) {
  const memory = lab["memory-mib"];
  const facts = [[t("lab.environments"), lab.providers.map(provider).join(", ")]];
  if (lab.machines) {
    facts.push(
      [t("lab.machines"), `${lab.machines}`],
      [t("lab.memory"), t("lab.amount", { minimum: mebibytes(memory.minimum), ideal: mebibytes(memory.ideal) })],
      [t("lab.disk"), mebibytes(lab["disk-gib"] * 1024)],
    );
  }
  facts.push([t("lab.internet"), t(lab.internet || lab.cloud ? "yes" : "no")]);
  if (lab.cloud) facts.push([t("lab.permissions"), lab.cloud.permissions.join(", ")]);
  return facts;
}

function system(image) {
  const sources = image.sources.map((source) => {
    const size = source["size-mib"] ? ` (${mebibytes(source["size-mib"])})` : "";
    return t(`source.${source.kind}`) + size;
  });
  const facts = [[t("image.source"), sources.join(", ")]];
  if (image.license) {
    facts.push([t("install.license"), image.license.name]);
    if (image.license.notice) facts.push([t("image.notice"), image.license.notice]);
  }
  return facts;
}

const mebibytes = (value) => bytes(value * 1024 * 1024);

// Names of the environments, which are the same in every language.
const PROVIDERS = { "hyper-v": "Hyper-V", kvm: "KVM", proxmox: "Proxmox" };

function provider(name) {
  if (name.startsWith("cloud:")) return t("lab.cloud", { service: name.slice(6) });
  return PROVIDERS[name] ?? t(`lab.${name}`);
}
