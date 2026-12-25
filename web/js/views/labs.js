// Labs that exist in this computer.

import { get } from "../api.js";
import { h, icon } from "../dom.js";
import { t } from "../i18n.js";
import { aboutOf, inside, lastProblem, powers, signature, stateOf, working } from "../labs.js";
import { empty } from "../ui.js";

export async function show() {
  const { labs } = await get("labs");
  return {
    title: t("menu.labs"),
    text: t("labs.help"),
    live: ["labs"],
    watch: { value: signature(labs), read: async () => signature((await get("labs")).labs) },
    content: labs.length
      ? h("ul", { class: "cards broad" }, labs.map((lab) => h("li", { class: "card" }, unit(lab))))
      : empty("labs", t("labs.empty"), h("a", { class: "button main", href: "/certifications" }, t("menu.library"))),
  };
}

function unit(lab) {
  return [
    h(
      "div",
      { class: "row" },
      h("span", { class: "sign" }, icon("labs")),
      h("div", { class: "grow" }, h("h3", {}, h("a", { class: "whole", href: `/labs/${lab.id}` }, lab.title)), h("p", { class: "small soft" }, aboutOf(lab))),
      stateOf(lab),
    ),
    lab.complete && inside(lab),
    lab.busy ? working(lab) : lastProblem(lab),
    lab.complete && h("div", { class: "row last" }, powers(lab)),
  ];
}
