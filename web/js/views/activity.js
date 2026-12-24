// Record of what the application does in the background.

import { get } from "../api.js";
import { card, h, table, tag } from "../dom.js";
import { date, duration, t } from "../i18n.js";
import { empty, fold } from "../ui.js";

const STATES = { running: ["", "running"], done: ["good"], failed: ["bad"] };

export async function show() {
  const tasks = await get("activity");
  return {
    title: t("menu.activity"),
    text: t("activity.help"),
    live: ["activity"],
    content: tasks.length ? record(tasks) : empty("activity", t("activity.empty")),
  };
}

export function record(tasks) {
  const names = [t("activity.what"), t("labs.state"), t("activity.started"), t("activity.duration")];
  return card({ flush: true }, table(names, tasks.map(row)));
}

function row(task) {
  return [
    [
      h("span", { class: "name" }, t(`activity.${task.kind}`, { subject: task.subject })),
      task.problem && h("p", { class: "small bad" }, t(`error.${task.problem}`)),
      task.log && fold(`activity ${task.id}`, { class: "small" }, t("technical-detail"), h("pre", { class: "log" }, task.log)),
    ],
    tag(t(`activity.state.${task.state}`), ...STATES[task.state]),
    date(task.started),
    task.finished && duration(task.finished - task.started),
  ];
}
