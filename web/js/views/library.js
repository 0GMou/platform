// Certifications of the learner.

import { get, post } from "../api.js";
import { bar, button, h, tag } from "../dom.js";
import { percent, t } from "../i18n.js";
import { modulesOf } from "../modules/index.js";
import { attempt, empty, origin } from "../ui.js";
import { confirmRemoval } from "./certification.js";

export async function show() {
  const items = await get("certifications");
  const catalog = h("a", { class: "button main", href: "/catalog" }, t("library.open-catalog"));
  return {
    title: t("menu.library"),
    live: ["library"],
    content: items.length ? shelf(items) : empty("library", t("library.empty"), catalog),
  };
}

export function shelf(items) {
  return h("ul", { class: "cards" }, items.map((item) => h("li", { class: `card ${item.problem ? "" : "beside-picture"}` }, item.problem ? damaged(item) : unit(item, items))));
}

function unit(item, items) {
  const address = `/certifications/${item.key}`;
  const names = modulesOf(item.modules).map((module) => t(`module.${module.name}`));
  return [
    h("img", { class: "picture", src: item.image, alt: "" }),
    h(
      "div",
      { class: "stack" },
      h(
        "div",
        { class: "stack tight" },
        h("h3", {}, h("a", { class: "whole", href: address }, item.title)),
        origin(item, items),
        h("p", { class: "small soft" }, names.join(" · ")),
      ),
      item.update && h("div", {}, tag(t("update.available", { version: item.update }), "notice")),
      item.total > 0 &&
        h(
          "div",
          { class: "stack tight last" },
          h("span", { class: "small" }, t("progress.percent", { percent: percent(item.done, item.total) })),
          bar(item.done, item.total, t("menu.progress")),
        ),
    ),
  ];
}

// The material is not on this computer, as after recovering a copy.
function damaged(item) {
  const install = () => attempt(() => post(`certifications/${item.key}/install`));
  return [
    h("h3", {}, item.title),
    h("p", {}, t(`error.${item.problem}`)),
    !item.available && h("p", { class: "small soft address" }, t("library.not-in-catalogs", { address: item.catalog })),
    h(
      "div",
      { class: "row last" },
      item.available && button(t("install.again"), install, "main", { disabled: item.busy }),
      button(t("remove"), () => confirmRemoval(item)),
    ),
  ];
}
