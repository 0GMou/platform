// A certification: its cover and only the modules that it uses.

import { get, patch, post, remove } from "../api.js";
import { draw, go } from "../app.js";
import { bar, button, facts, h, tag } from "../dom.js";
import { language, languageName, percent, t } from "../i18n.js";
import { modulesOf } from "../modules/index.js";
import { attempt, confirm } from "../ui.js";

const DETAILS = "about";

export async function show({ key, module: chosen }) {
  const item = await get(`certifications/${key}`);
  const modules = modulesOf(item.modules);
  const current = chosen ?? modules[0]?.name;
  const link = (name, text, address) =>
    h("a", { href: address, "aria-current": name === current ? "page" : null }, text);
  const tabs = modules.map(({ name }, index) => {
    const address = index ? `/certifications/${key}/${name}` : `/certifications/${key}`;
    return link(name, t(`module.${name}`), address);
  });
  const active = modules.find(({ name }) => name === current);
  return {
    title: item.title,
    live: ["library"],
    content: h(
      "div",
      { class: "stack wide" },
      h(
        "div",
        { class: "plate" },
        cover(item),
        h(
          "nav",
          { class: "tabs", "aria-label": item.title },
          tabs,
          link(DETAILS, t("module.about"), `/certifications/${key}/${DETAILS}`),
        ),
      ),
      active ? active.show(item) : about(item),
    ),
  };
}

function cover(item) {
  const update = () => attempt(() => post(`certifications/${item.key}/install`));
  return h(
    "header",
    { class: "cover" },
    h(
      "div",
      { class: "stack" },
      h("h1", {}, item.title),
      h("p", { class: "lead soft" }, item.description),
      item.total > 0 &&
        h(
          "div",
          { class: "stack tight" },
          h("span", { class: "soft" }, t("progress.percent", { percent: percent(item.done, item.total) })),
          bar(item.done, item.total, t("menu.progress")),
        ),
      item.busy && h("div", {}, tag(t("activity.state.running"), "", "running")),
      item.update &&
        !item.busy &&
        h("div", {}, button(t("update.to", { version: item.update }), update, "main")),
    ),
    h("img", { class: "picture", src: item.image, alt: "" }),
  );
}

// Where it comes from, its language and its versions.
function about(item) {
  const { version, previous } = item.installed;
  const rollBack = () =>
    confirm(
      t("roll-back"),
      t("roll-back.question", { version: previous }),
      t("roll-back"),
      () => post(`certifications/${item.key}/roll-back`),
    );
  const list = [
    [t("install.version"), version],
    [t("install.origin"), item.catalog],
    [t("install.license"), item.license],
    item.authors.length && [t("about.authors"), item.authors.join(", ")],
    item.sources.length && [t("about.sources"), item.sources.map(source)],
  ].filter(Boolean);
  return h(
    "div",
    { class: "stack wide" },
    facts(list),
    item.languages.length > 1 && languages(item),
    h(
      "div",
      { class: "row" },
      previous && button(t("roll-back.to", { version: previous }), rollBack, "", { disabled: item.busy }),
      button(t("remove"), () => confirmRemoval(item), "danger", { disabled: item.busy }),
    ),
  );
}

function source({ title, url, checked }) {
  const day = new Intl.DateTimeFormat(language, { dateStyle: "medium", timeZone: "UTC" });
  const link = h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, title);
  return h("div", {}, link, ` (${day.format(new Date(checked))})`);
}

function languages(item) {
  const change = (event) =>
    attempt(async () => {
      await patch(`certifications/${item.key}`, { language: event.target.value });
      await draw();
    });
  const options = item.languages.map((tag) =>
    h("option", { value: tag, selected: tag === item.language }, languageName(tag)),
  );
  return h(
    "div",
    { class: "stack tight" },
    h("label", { for: "content-language" }, t("about.language")),
    h("div", {}, h("select", { id: "content-language", onchange: change }, options)),
  );
}

export function confirmRemoval(item) {
  confirm(
    t("remove"),
    t("remove.question", { name: item.title }),
    t("remove"),
    async () => {
      await remove(`certifications/${item.key}`);
      await go("/");
    },
    "danger",
  );
}
