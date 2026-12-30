// Labs that exist in this computer.

import { get } from "../api.js";
import { t } from "../i18n.js";
import { aboutOf, askDelete, controls, forgetter, lastProblem, leftovers, machines, memoryIn, signature, stateOf, titleOf, usage, working } from "../labs.js";
import { button, card, h, said } from "../dom.js";
import { empty } from "../ui.js";
import { latelyInLabs } from "./activity.js";

export async function show() {
  const [all, tasks] = await Promise.all([get("labs"), get("activity")]);
  const { labs, foreign, unreturned } = all;
  return {
    title: t("menu.labs"),
    text: t("labs.help"),
    live: ["labs", "settings"],
    watch: { value: signature(labs), read: async () => signature((await get("labs")).labs) },
    content: labs.length || foreign.length || unreturned.length
      ? [unreturned.map(gone), labs.map(unit), foreign.map(other), usage(all, "grows"), latelyInLabs(tasks)]
      : empty("labs", t("labs.empty"), h("a", { class: "button main", href: "/certifications" }, t("menu.library"))),
  };
}

function unit(lab) {
  return card(
    { title: h("a", { class: "whole", href: `/labs/${lab.id}` }, said(titleOf(lab), lab.language)), image: "labs", side: stateOf(lab), flush: true },
    h("p", { class: "note thin small soft" }, aboutOf(lab)),
    !lab.busy && lab.problem && h("div", { class: "note" }, lastProblem(lab)),
    lab.complete && lab.machines.length > 0 && machines(lab, memoryIn),
    lab.busy ? h("div", { class: "note last" }, working(lab)) : lab.complete ? controls(lab) : h("div", { class: "note last buttons" }, leftovers(lab)),
  );
}

// One that was deleted without giving back what it had outside, which only the learner can do now.
function gone(problem) {
  return card({ title: problem.facts.title, image: "labs", size: "wide" }, lastProblem({ problem }));
}

// One that another version of the application made. This one only knows how to delete it.
function other(lab) {
  return card(
    { title: titleOf(lab, "labs.foreign"), image: "labs", flush: true },
    h("p", { class: "note thin" }, t("labs.foreign.help")),
    h("div", { class: "note last buttons" }, button(t("labs.delete"), () => askDelete(lab), "danger"), lab.elsewhere && forgetter(lab, lab.elsewhere)),
  );
}
