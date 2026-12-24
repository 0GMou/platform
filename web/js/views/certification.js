// A certification: its summary and only the modules that it uses.

import { get, patch, post, remove } from "../api.js";
import { draw, go } from "../app.js";
import { button, card, facts, figure, h, meter, tag } from "../dom.js";
import { language, languageName, percent, t } from "../i18n.js";
import { sum } from "../modules/blocks.js";
import { modulesOf } from "../modules/index.js";
import { next } from "../next.js";
import { attempt, confirm } from "../ui.js";

export async function show({ key, module: chosen }) {
  const item = await get(`certifications/${key}`);
  const place = { certification: key, live: ["library"] };
  if (!chosen) return { ...place, live: ["library", "labs"], title: item.title, text: item.description, ...(await summary(item)) };
  const module = modulesOf(item.modules).find(({ name }) => name === chosen);
  return {
    ...place,
    trail: [[item.title, `/certifications/${key}`]],
    title: t(`module.${module ? module.name : "about"}`),
    content: module ? module.show(item) : about(item),
  };
}

async function summary(item) {
  const modules = modulesOf(item.modules);
  const labs = modules.some(({ name }) => name === "practice") ? (await get("labs")).labs : [];
  const update = () => attempt(() => post(`certifications/${item.key}/install`));
  const figures = modules
    .filter((module) => module.tally)
    .map((module) => {
      const [done, total] = sum(item.blocks.map(module.tally));
      return figure(t(`module.${module.name}`), t("progress.of", { done, total }), t(`done.${module.name}`));
    });
  const blocks = item.blocks.filter((block) => block.total);
  return {
    marks: item.busy && tag(t("activity.state.running"), "", "running"),
    actions: item.update && !item.busy && button(t("update.to", { version: item.update }), update, "main"),
    content: [
      item.total > 0 &&
        h("div", { class: "figures" }, figure(t("menu.progress"), percent(item.done, item.total), t("done.all")), figures),
      h(
        "div",
        { class: "halves" },
        next(item, labs, t("next.title")),
        blocks.length > 0 && card({ title: t("progress.blocks"), image: "progress" }, blocks.map(progressOf)),
      ),
    ],
  };
}

export function progressOf(block) {
  return meter(block.title, t("progress.of", block), block.done, block.total);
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
  ];
  return card(
    {},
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
      await go("/certifications");
    },
    "danger",
  );
}
