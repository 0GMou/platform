// List of items by block, common to several modules.

import { card, h, rich, ring, tag } from "../dom.js";
import { percent, t } from "../i18n.js";
import { lead } from "../next.js";
import { fold } from "../ui.js";

// `tally` says how many things of a block are done, and how many there are. `items` shows them, or
// gives nothing. Blocks without any are not shown.
export function blocks(certification, name, tally, items) {
  return certification.blocks
    .map((block) => [block, tally(block), items(block)])
    .filter(([, [, total], shown]) => total && shown)
    .map(([block, [done, total], shown]) =>
      fold(
        `${name} ${certification.key} ${block.id}`,
        { class: "card flush", open: true },
        [
          h("h2", {}, block.title),
          h("div", { class: "row end" }, tag(t("progress.of", { done, total }), done === total ? "good" : "")),
        ],
        block.description && h("div", { class: "note soft" }, rich(block.description)),
        shown,
      ),
    );
}

// How a whole module goes, and its next step.
export function overview(certification, { name, tally, filters }, steps) {
  const [done, total] = sum(certification.blocks.map(tally));
  const step = steps.find(({ module }) => module === name);
  return card(
    { title: t("menu.progress"), image: "progress" },
    h(
      "div",
      { class: "row score" },
      ring(done, total, percent(done, total)),
      h("div", { class: "grow" }, h("p", { class: "name" }, t("progress.of", { done, total })), h("p", { class: "small soft" }, t(`done.${name}`))),
    ),
    step && lead(step),
    filters?.(),
  );
}

// Adds what several tallies say.
export function sum(tallies) {
  return tallies.reduce(([done, total], [more, others]) => [done + more, total + others], [0, 0]);
}
