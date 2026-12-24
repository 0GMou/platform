// List of items by block, common to several modules.

import { h, rich, tag } from "../dom.js";
import { t } from "../i18n.js";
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

// Adds what several tallies say.
export function sum(tallies) {
  return tallies.reduce(([done, total], [more, others]) => [done + more, total + others], [0, 0]);
}

// A module whose engine arrives in a later version.
export function unavailable(text) {
  return h("p", { class: "message notice" }, text);
}
