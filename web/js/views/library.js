// Certifications of the learner.

import { get, post } from "../api.js";
import { bar, button, card, h, line, lines, picture, said, tag } from "../dom.js";
import { percent, t } from "../i18n.js";
import { progress } from "../modules/blocks.js";
import { modulesOf } from "../modules/index.js";
import { attempt, empty, origin } from "../ui.js";
import { confirmRemoval } from "./certification.js";

export async function show() {
  const [items, catalogs] = await Promise.all([get("certifications"), get("catalogs")]);
  const catalog = h("a", { class: "button main", href: "/catalog" }, t("library.open-catalog"));
  return {
    title: t("menu.library"),
    live: ["library"],
    content: items.length ? [shelf(items), whole(items), others(catalogs)] : empty("library", t("library.empty"), catalog),
  };
}

function whole(items) {
  const counted = items.filter((item) => item.total);
  const add = (name) => counted.reduce((total, item) => total + item[name], 0);
  return counted.length > 0 && card({ title: t("menu.progress"), image: "progress" }, progress(add("done"), add("total"), t("progress.done"), counted));
}

// Those of the linked catalogs that are not here yet.
function others(catalogs) {
  const found = catalogs.flatMap((catalog) => catalog.certifications.filter((item) => !item.installed));
  return found.length > 0 && card(
    { title: t("library.more"), image: "catalog", side: h("a", { href: "/catalog" }, t("menu.catalog")), flush: true, size: "grows" },
    lines(found.map((item) => line({ title: said(item.title, item["shown-in"]), text: said(item.description, item["shown-in"]) }))),
  );
}

export function shelf(items) {
  return items.map((item) => h("section", { class: `card ${item.problem ? "" : "pictured"}` }, item.problem ? damaged(item) : unit(item, items)));
}

function unit(item, items) {
  const address = `/certifications/${item.key}`;
  const names = modulesOf(item.modules).map((module) => t(`module.${module.name}`));
  return [
    item.image && picture(item.image),
    h(
      "div",
      { class: "stack" },
      h(
        "div",
        { class: "stack tight" },
        h("h3", {}, h("a", { class: "whole", href: address }, said(item.title, item.language))),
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
    h("h3", {}, said(item.title, item.language)),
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
