// List of items by block, common to several modules.

import { card, h, meter, rich, ring, said, tag } from "../dom.js";
import { percent, t } from "../i18n.js";
import { lead } from "../next.js";
import { fold } from "../ui.js";

// `tally` says how many things of a block are done, and how many there are. `items` shows them, or
// gives nothing. Blocks without any are not shown. `above` goes before all of them.
export function blocks(certification, name, tally, items, above) {
  const found = certification.blocks
    .map((block) => [block, tally(block), items(block)])
    .filter(([, [, total], shown]) => total && shown)
    .map(([block, [done, total], shown]) =>
      fold(
        `${name} ${certification.key} ${block.id}`,
        { class: "card flush", open: true },
        [
          h("h2", {}, said(block.title, certification.language)),
          h("div", { class: "row end" }, tag(t("progress.of", { done, total }), done === total ? "good" : "")),
        ],
        block.description && h("div", { class: "note soft" }, rich(block.description, certification.language)),
        shown,
      ),
    );
  return h("section", { class: "card flush panel long" }, above && h("div", { class: "note" }, above), found.length ? found : h("p", { class: "note soft" }, t("exercise.filter.none")));
}

// How a whole module goes, and its next step.
export function overview(certification, { name, tally }, steps) {
  const [done, total] = sum(certification.blocks.map(tally));
  const step = steps.find(({ module }) => module === name);
  return card(
    { title: t("menu.progress"), image: "progress" },
    progress(done, total, t(`done.${name}`)),
    step && lead(step),
  );
}

// The same, block by block.
export function byBlock(certification, { tally }) {
  const rows = certification.blocks.map((block) => [said(block.title, certification.language), tally(block)]).filter(([, [, total]]) => total);
  return card({ title: t("progress.blocks"), image: "summary" }, rows.map(([title, [done, total]]) => meter(title, t("progress.of", { done, total }), done, total)));
}

// How each point of the syllabus goes, by block. A block shows its points when there are few of them.
export function syllabus({ key, language, blocks: all, syllabus: points }) {
  if (!points.length) return null;
  const one = ({ title, number, done, total }) =>
    total ? meter(pointName({ title, number }, language), t("progress.of", { done, total }), done, total) : h("p", { class: "row spread small" }, pointName({ title, number }, language), h("span", { class: "soft" }, t("syllabus.nothing")));
  const parts = all
    .map((block) => [block, points.filter((point) => point.block === block.id)])
    .filter(([, own]) => own.length)
    .map(([block, own]) => {
      // What nothing works on cannot be done.
      const covered = own.filter(({ total }) => total);
      const complete = covered.filter(({ done, total }) => done === total);
      const count = covered.length ? t("progress.of", { done: complete.length, total: covered.length }) : t("syllabus.nothing");
      return fold(`syllabus ${key} ${block.id}`, { open: points.length <= FEW }, [h("strong", {}, said(block.title, language)), ` · ${count}`], h("div", { class: "stack" }, own.map(one)));
    });
  return card({ title: t("syllabus"), image: "points", size: "whole" }, h("p", { class: "small soft" }, t("syllabus.help")), parts);
}

export const pointName = ({ title, number }, language) => h("span", {}, number && `${number} · `, said(title, language));

const FEW = 12;

// More parts than these do not leave room for what is done in all of them.
const PARTS = 3;

// How much is done in all, and in each part.
export function progress(done, total, text, parts = []) {
  const all = h(
    "div",
    { class: "row score" },
    ring(done, total, percent(done, total)),
    h("div", { class: "grow" }, h("p", { class: "name" }, t("progress.of", { done, total })), h("p", { class: "small soft" }, text)),
  );
  return [parts.length <= PARTS && all, parts.map((part) => meter(said(part.title, part.language), t("progress.of", part), part.done, part.total))];
}

// Adds what several tallies say.
export function sum(tallies) {
  return tallies.reduce(([done, total], [more, others]) => [done + more, total + others], [0, 0]);
}
