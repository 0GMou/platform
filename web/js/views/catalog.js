// Linked catalogs, and what each certification asks for before installing it.

import { get, post, remove } from "../api.js";
import { state } from "../app.js";
import { problemsOf } from "../author.js";
import { button, card, each, facts, h, picture, rich, said, section, tag } from "../dom.js";
import { bytes, date, language, languageName, t, written } from "../i18n.js";
import { modulesOf } from "../modules/index.js";
import { attempt, confirm, dialog, empty, quietly } from "../ui.js";

export async function show() {
  const catalogs = await get("catalogs");
  const refresh = () => attempt(() => post("catalogs/refresh"));
  return {
    title: t("menu.catalog"),
    text: t("catalog.help"),
    live: ["library"],
    actions: [catalogs.length > 0 && button(t("catalog.refresh"), refresh), button(t("catalog.link"), link, "main")],
    content: [
      catalogs.length ? h("div", { class: "stack long" }, catalogs.map(one)) : empty("catalog", t("catalog.none")),
      !catalogs.some(({ certifications }) => certifications.length) && ways(),
    ],
  };
}

// Where the certifications come from, for whoever has none yet.
function ways() {
  const guide = h("a", { class: "button", href: state.brand.guide[language] ?? state.brand.guide.en, target: "_blank", rel: "noopener noreferrer" }, t("catalog.guide"));
  return [
    card({ title: t("catalog.others"), image: "catalog", size: "grows" }, h("p", {}, t("catalog.others.help")), h("div", { class: "buttons" }, button(t("catalog.link"), link, "main"))),
    card({ title: t("catalog.own"), image: "practice", size: "grows" }, h("p", {}, t("catalog.own.help")), h("div", { class: "buttons" }, guide)),
  ];
}

function one(catalog) {
  const unlink = () =>
    confirm(
      t("catalog.unlink"),
      t("catalog.unlink.question", { name: catalog.title ?? catalog.address }),
      t("catalog.unlink"),
      () => remove(`catalogs/${catalog.key}`),
    );
  const cards = catalog.certifications.map((item) => h("section", { class: "card pictured" }, offer(item, catalog)));
  const about = [catalog.title && catalog.address, catalog.refreshed && t("catalog.refreshed", { date: date(catalog.refreshed) })];
  return section(
    catalog.title ? said(catalog.title, catalog.language) : catalog.address,
    button(t("catalog.unlink"), unlink, "small"),
    h(
      "div",
      { class: "stack tight" },
      catalog.description && h("p", written(catalog.language), catalog.description),
      h("p", { class: "small soft address" }, about.filter(Boolean).join(" · ")),
    ),
    catalog.problem && h("p", { class: "message notice" }, t(`error.${catalog.problem}`)),
    catalog.unreadable.map(({ id, problems }) => card({ title: id, image: "notice", flush: true, size: "wide" }, problemsOf(problems))),
    cards.length ? h("div", { class: "board" }, cards) : catalog.title && h("p", { class: "soft" }, t("catalog.empty")),
  );
}

function offer(item, catalog) {
  const names = modulesOf(item.modules ?? []).map((module) => t(`module.${module.name}`));
  return [
    item.image ? picture(item.image) : h("div", { class: "picture" }),
    h(
      "div",
      { class: "stack" },
      h(
        "div",
        { class: "stack tight" },
        h("h3", {}, said(item.title, item["shown-in"])),
        h("p", { class: "small soft" }, [t("version", { version: item.version }), ...names].join(" · ")),
      ),
      h("p", { class: "small", ...written(item["shown-in"]) }, item.description),
      h("div", { class: "row last" }, actions(item, catalog)),
    ),
  ];
}

function actions(item, catalog) {
  if (item.busy) return [tag(t("activity.state.running"), "", "running"), button(t("cancel"), (event) => stop(item, event.target))];
  if (item.compatibility !== "supported") return h("p", { class: "message notice small" }, incompatible(item));
  if (!item.installed) return button(t("install"), () => ask(item, catalog), "main");
  return [
    item.update
      ? button(t("update.to", { version: item.version }), () => ask(item, catalog), "main")
      : tag(t("installed"), "good"),
    h("a", { class: "button", href: `/certifications/${item.key}` }, t("open")),
  ];
}

function stop(item, pressed) {
  pressed.disabled = true;
  quietly(() => post("cancel", { place: item.key }));
}

function incompatible(item) {
  const name = `catalog.${item.compatibility}`;
  return t(name, { standard: item.standard, supported: item["supported-standard"] });
}

function link() {
  const input = h("input", {
    class: "input",
    id: "ui:catalog-address",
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
    h("label", { for: "ui:catalog-address" }, t("catalog.address")),
    input,
    h("p", { class: "small soft" }, t("catalog.address.help")),
    h("p", { class: "message notice" }, t("catalog.trust", { name: state.brand.name })),
    failure,
  );
  dialog(t("catalog.link"), content, (close) => [
    button(t("cancel"), close),
    button(t("catalog.link"), () => send(close), "main"),
  ]);
}

// Shows everything that the certification asks for. Nothing is downloaded before accepting.
function ask(item, catalog) {
  const install = (close) => () => {
    close();
    attempt(() => post(`certifications/${item.key}/install`));
  };
  const tongue = item["shown-in"];
  const languages = [item.language, ...Object.keys(item.translations ?? {})];
  const about = [
    [t("install.origin"), catalog.address],
    [t("install.version"), item.version],
    [t("install.languages"), languages.map(languageName).join(", ")],
    [t("install.license"), item.license],
    [t("install.download"), bytes(item.size)],
  ];
  const content = h(
    "div",
    { class: "stack" },
    h("p", written(tongue), item.description),
    facts(about),
    // An index only has the translations of the title and the description.
    item.labs.map((lab) => h("div", { class: "stack tight" }, h("h3", {}, said(lab.title, item.language)), facts(requirements(lab)))),
    item.images.map((image) => h("div", { class: "stack tight" }, h("h3", {}, said(image.title, item.language)), facts(system(image, item.language)))),
  );
  const title = item.installed ? t("update.to", { version: item.version }) : said(item.title, tongue);
  dialog(title, content, (close) => [
    button(t("cancel"), close),
    button(item.installed ? t("update") : t("install"), install(close), "main"),
  ]);
}

function requirements(lab) {
  const memory = lab["memory-mib"];
  const list = [[t("lab.environments"), lab.providers.map(provider).join(", ")]];
  if (lab.machines) {
    list.push(
      [t("lab.machines"), `${lab.machines}`],
      [t("lab.memory"), t("lab.amount", { minimum: mebibytes(memory.minimum), ideal: mebibytes(memory.ideal) })],
      lab.cpus > 1 && [t("lab.processors"), t("exercise.processors", { count: lab.cpus })],
      [t("lab.disk"), mebibytes(lab["disk-gib"] * 1024)],
    );
  }
  list.push([t("lab.internet"), t(lab.internet || lab.cloud ? "yes" : "no")]);
  if (lab.cloud) list.push([t("lab.permissions"), each(lab.cloud.permissions)]);
  return list;
}

function system(image, tongue) {
  const sources = image.sources.map((source) => {
    const size = source["size-mib"] ? ` (${mebibytes(source["size-mib"])})` : "";
    return t(`source.${source.kind}`) + size;
  });
  const list = [[t("image.source"), [...new Set(sources)].join(", ")]];
  if (image.license) {
    list.push([t("install.license"), image.license.name]);
    if (image.license.notice) list.push([t("image.notice"), rich(image.license.notice, tongue)]);
  }
  return list;
}

const mebibytes = (value) => bytes(value * 1024 * 1024);

// Names of the environments, which are the same in every language.
const PROVIDERS = { "hyper-v": "Hyper-V", kvm: "KVM", proxmox: "Proxmox", "simulator:cml": "Cisco Modeling Labs" };

export function provider(name) {
  if (name.startsWith("cloud:")) return t("lab.cloud", { service: name.slice(6) });
  return PROVIDERS[name] ?? t(`lab.${name}`);
}
