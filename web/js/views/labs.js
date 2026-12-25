// Labs that exist in this computer.

import { get } from "../api.js";
import { card, h } from "../dom.js";
import { t } from "../i18n.js";
import { aboutOf, controls, lastProblem, machines, memoryIn, signature, stateOf, usage, working } from "../labs.js";
import { empty } from "../ui.js";
import { latelyInLabs } from "./activity.js";

export async function show() {
  const [all, tasks] = await Promise.all([get("labs"), get("activity")]);
  const { labs } = all;
  return {
    title: t("menu.labs"),
    text: t("labs.help"),
    live: ["labs", "settings"],
    watch: { value: signature(labs), read: async () => signature((await get("labs")).labs) },
    content: labs.length
      ? [labs.map(unit), usage(all, "grows"), latelyInLabs(tasks)]
      : empty("labs", t("labs.empty"), h("a", { class: "button main", href: "/certifications" }, t("menu.library"))),
  };
}

function unit(lab) {
  return card(
    { title: h("a", { class: "whole", href: `/labs/${lab.id}` }, lab.title), image: "labs", side: stateOf(lab), flush: true },
    h("p", { class: "note thin small soft" }, aboutOf(lab)),
    !lab.busy && lab.problem && h("div", { class: "note" }, lastProblem(lab)),
    lab.complete && machines(lab, memoryIn),
    lab.busy ? h("div", { class: "note last" }, working(lab)) : lab.complete && controls(lab),
  );
}
