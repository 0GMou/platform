// List of items by block, common to several modules.

import { h, rich } from "../dom.js";

// `items` gives the elements of a block. Blocks without any are not shown.
export function blocks(certification, items) {
  return certification.blocks
    .map((block) => [block, items(block)])
    .filter(([, list]) => list.length)
    .map(([block, list]) =>
      h(
        "section",
        { class: "stack" },
        h(
          "div",
          { class: "stack tight" },
          h("h2", {}, block.title),
          block.description && rich(block.description),
        ),
        h("ul", { class: "items" }, list.map((item) => h("li", {}, item))),
      ),
    );
}

// A module whose engine arrives in a later version.
export function unavailable(text) {
  return h("p", { class: "message notice" }, text);
}
