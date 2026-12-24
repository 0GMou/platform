// Record of what the application does in the background.

import { get } from "../api.js";
import { h, tag } from "../dom.js";
import { date, t } from "../i18n.js";
import { empty, remembered } from "../ui.js";

const STATES = { running: ["", "running"], done: ["good", "check"], failed: ["bad", "cross"] };

export async function show() {
  const tasks = await get("activity");
  return {
    title: t("menu.activity"),
    live: ["activity"],
    content: h(
      "div",
      { class: "stack wide" },
      h("h1", {}, t("menu.activity")),
      tasks.length ? h("ul", { class: "items" }, tasks.map(row)) : empty(t("activity.empty")),
    ),
  };
}

function row(task) {
  return h(
    "li",
    {},
    h(
      "div",
      { class: "item" },
      h("span", { class: "name" }, t(`activity.${task.kind}`, { subject: task.subject })),
      h("span", { class: "soft small" }, date(task.started)),
      tag(t(`activity.state.${task.state}`), ...STATES[task.state]),
      task.problem && h("p", { class: "message bad grow" }, t(`error.${task.problem}`)),
    ),
    task.log && remembered(`activity ${task.id}`, t("technical-detail"), h("pre", { class: "log" }, task.log)),
  );
}
