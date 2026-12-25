// A certification: its summary and only the modules that it uses.

import { get, patch, post, remove } from "../api.js";
import { draw, go } from "../app.js";
import { button, card, facts, figure, h, lines, meter, tag } from "../dom.js";
import { language, languageName, t } from "../i18n.js";
import { overview, sum } from "../modules/blocks.js";
import { modulesOf } from "../modules/index.js";
import { hero, stepLine, stepsOf } from "../next.js";
import { attempt, confirm } from "../ui.js";
import * as exam from "./exam.js";

export async function show({ key, module: chosen }) {
  const item = await get(`certifications/${key}`);
  const place = { certification: key, live: ["library", "labs"] };
  const modules = modulesOf(item.modules);
  const labs = modules.some(({ name }) => name === "practice") ? (await get("labs")).labs : [];
  const steps = stepsOf(item, labs);
  if (!chosen) return { ...place, title: item.title, ...summary(item, modules, steps) };
  const module = modules.find(({ name }) => name === chosen);
  // There is nothing to choose.
  if (chosen === "exam" && item.exams.length === 1) return exam.show({ key, exam: item.exams[0].id });
  return {
    ...place,
    trail: [[item.title, `/certifications/${key}`]],
    title: t(`module.${module ? module.name : "about"}`),
    ...(module ? { content: module.show(item), side: module.tally && overview(item, module, steps) } : about(item)),
  };
}

function summary(item, modules, steps) {
  const update = () => attempt(() => post(`certifications/${item.key}/install`));
  const figures = modules
    .filter((module) => module.tally)
    .map(({ name, tally }) => {
      const [done, total] = sum(item.blocks.map(tally));
      const place = { href: `/certifications/${item.key}/${name}`, image: name, name: t(`module.${name}`) };
      return figure({ ...place, done, total, value: t("progress.of", { done, total }), note: t(`done.${name}`) });
    });
  const blocks = item.blocks.filter((block) => block.total);
  const more = steps.slice(1);
  return {
    marks: item.busy && tag(t("activity.state.running"), "", "running"),
    actions: item.update && !item.busy && button(t("update.to", { version: item.update }), update, "main"),
    content: [
      hero(item, steps, h("p", {}, item.description)),
      // With only one, it would say the same as all of it.
      figures.length > 1 && h("div", { class: "figures" }, figures),
      h(
        "div",
        { class: "halves" },
        more.length > 0 && card({ title: t("next.title"), image: "next", flush: true }, lines(more.map(stepLine))),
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
  return {
    content: card({ title: t("module.about"), image: "about" }, facts(list)),
    side: card(
      { title: t("about.changes"), image: "settings" },
      item.languages.length > 1 && languages(item),
      previous && button(t("roll-back.to", { version: previous }), rollBack, "", { disabled: item.busy }),
      button(t("remove"), () => confirmRemoval(item), "danger", { disabled: item.busy }),
    ),
  };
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
  const select = h("select", { id: "content-language", onchange: change }, options);
  return h("div", { class: "stack tight" }, h("label", { for: "content-language", class: "small soft" }, t("about.language")), select);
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
