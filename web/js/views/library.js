// Certifications of the learner.

import { get, post } from "../api.js";
import { bar, button, h, tag } from "../dom.js";
import { percent, t } from "../i18n.js";
import { modulesOf } from "../modules/index.js";
import { attempt, empty, origin } from "../ui.js";
import { confirmRemoval } from "./certification.js";

export async function show() {
  const items = await get("certifications");
  const content = items.length
    ? h("ul", { class: "units" }, items.map((item) => unit(item, items)))
    : empty(t("library.empty"), h("a", { class: "button main", href: "/catalog" }, t("library.open-catalog")));
  return {
    title: t("menu.library"),
    live: ["library"],
    content: h("div", { class: "stack wide" }, h("h1", {}, t("menu.library")), content),
  };
}

function unit(item, items) {
  if (item.problem) return damaged(item);
  const address = `/certifications/${item.key}`;
  const names = modulesOf(item.modules).map((module) => t(`module.${module.name}`));
  return h(
    "li",
    { class: "plate" },
    h(
      "a",
      { class: "picture-link", href: address, tabindex: "-1", "aria-hidden": "true" },
      h("img", { class: "picture", src: item.image, alt: "" }),
    ),
    h(
      "div",
      { class: "stack tight" },
      h("h2", {}, h("a", { href: address }, item.title)),
      origin(item, items),
      h("p", { class: "soft" }, names.join(" · ")),
      item.update && h("div", {}, tag(t("update.available", { version: item.update }), "notice")),
    ),
    item.total > 0 &&
      h(
        "div",
        { class: "stack tight gauge" },
        h("span", { class: "small" }, t("progress.percent", { percent: percent(item.done, item.total) })),
        bar(item.done, item.total, t("menu.progress")),
      ),
  );
}

// The material is not on this computer, as after recovering a copy.
function damaged(item) {
  const install = () => attempt(() => post(`certifications/${item.key}/install`));
  return h(
    "li",
    { class: "plate damaged" },
    h(
      "div",
      { class: "stack tight" },
      h("h2", {}, item.title),
      h("p", {}, t(`error.${item.problem}`)),
      !item.available && h("p", { class: "small soft" }, t("library.not-in-catalogs", { address: item.catalog })),
      h(
        "div",
        { class: "row" },
        item.available && button(t("install.again"), install, "main", { disabled: item.busy }),
        button(t("remove"), () => confirmRemoval(item)),
      ),
    ),
  );
}
