// A certification: its summary and only the modules that it uses.

import { get, patch, post, remove } from "../api.js";
import { draw, go } from "../app.js";
import { folder, stopped } from "../author.js";
import { bar, button, card, each, facts, h, icon, line, lines, said, table, tag } from "../dom.js";
import { language, languageName, t, written } from "../i18n.js";
import { byBlock, overview, progress, sum, syllabus } from "../modules/blocks.js";
import { modulesOf } from "../modules/index.js";
import { hero, stepsOf } from "../next.js";
import { attempt, confirm } from "../ui.js";
import * as exam from "./exam.js";
import { attemptsOf, lastAttempts } from "./progress.js";

export async function show({ key, module: chosen }) {
  const item = await get(`certifications/${key}`);
  const place = { certification: key, live: ["library", "labs"] };
  const modules = modulesOf(item.modules);
  const labs = modules.some(({ name }) => name === "practice") ? (await get("labs")).labs : [];
  const steps = stepsOf(item, labs);
  if (!chosen) return { ...place, title: item.title, language: item.language, ...(await summary(item, modules, steps)) };
  const module = modules.find(({ name }) => name === chosen);
  // There is nothing to choose.
  if (chosen === "exam" && item.exams.length === 1) return exam.show({ key, exam: item.exams[0].id });
  return {
    ...place,
    trail: [[said(item.title, item.language), `/certifications/${key}`]],
    title: t(`module.${module ? module.name : "about"}`),
    notice: stopped(item),
    ...(module ? { content: module.show(item), side: module.tally && (await beside(item, module, steps)) } : about(item, modules)),
  };
}

// What goes with the list of a module.
async function beside(item, module, steps) {
  const { kind } = module;
  return [
    overview(item, module, steps),
    kind ? lastAttempts((await attemptsOf(item.key)).filter((one) => one.kind === kind)) : byBlock(item, module),
  ];
}

async function summary(item, modules, steps) {
  const update = () => attempt(() => post(`certifications/${item.key}/install`));
  const counted = modules.filter((module) => module.tally);
  const blocks = item.blocks.filter((block) => block.total);
  return {
    marks: item.busy && tag(t("activity.state.running"), "", "running"),
    actions: item.update && !item.busy && button(t("update.to", { version: item.update }), update, "main"),
    content: [
      hero(item, steps, h("p", written(item.language), item.description)),
      blocks.length > 0 && card({ title: t("menu.progress"), image: "progress" }, wholeOf(item)),
      // With only one, it would say the same as all of it.
      counted.length > 1 && card({ title: t("module.content"), image: "summary", flush: true, size: "grows" }, lines(counted.map((module) => part(item, module)), "parts")),
      lastAttempts(await attemptsOf(item.key), "grows"),
      syllabus(item),
      folder(item),
    ],
  };
}

function part(item, { name, tally }) {
  const [done, total] = sum(item.blocks.map(tally));
  const text = `${t("progress.of", { done, total })} ${t(`done.${name}`)}`;
  return line({ href: `/certifications/${item.key}/${name}`, image: icon(name), title: t(`module.${name}`), text: [text, bar(done, total, text)] });
}

// How it goes, and how each of its blocks does.
export function wholeOf({ done, total, blocks }) {
  return progress(done, total, t("progress.done"), blocks.filter((block) => block.total));
}

// What it has, where it comes from, its language and its versions.
function about(item, modules) {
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
    item.authors.length && [t("about.authors"), each(item.authors)],
    item.sources.length && [t("about.sources"), item.sources.map(source)],
    item.report && [t("about.report"), h("a", { href: item.report, target: "_blank", rel: "noopener noreferrer" }, item.report)],
  ];
  return {
    content: [
      card({ title: t("module.about"), image: "about", size: "wide" }, item.description && h("p", written(item.language), item.description), facts(list)),
      card(
        { title: t("about.changes"), image: "settings" },
        item.languages.length > 1 && languages(item),
        previous && button(t("roll-back.to", { version: previous }), rollBack, "", { disabled: item.busy }),
        button(t("remove"), () => confirmRemoval(item), "danger", { disabled: item.busy }),
      ),
      contents(item, modules.filter((module) => module.tally)),
    ],
  };
}

// How much there is of each thing, by block.
function contents(item, modules) {
  if (!modules.length) return null;
  const rows = item.blocks.map((block) => [h("span", { class: "name" }, said(block.title, item.language)), ...modules.map(({ tally }) => `${tally(block)[1] || "–"}`)]);
  return card({ title: t("module.content"), image: "summary", flush: true, size: "whole" }, table([t("about.block"), ...modules.map(({ name }) => t(`about.${name}`))], rows));
}

function source({ title, url, checked }) {
  const day = new Intl.DateTimeFormat(language, { dateStyle: "medium", timeZone: "UTC" });
  const link = h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, title);
  const when = new Date(checked);
  // Some catalogs have dates that do not exist.
  return h("div", {}, link, ` (${Number.isNaN(when.getTime()) ? checked : day.format(when)})`);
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
