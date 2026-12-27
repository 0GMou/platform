// Record of what the application does in the background.

import { get } from "../api.js";
import { card, h, icon, lamp, line, lines, table, tag } from "../dom.js";
import { date, duration, t } from "../i18n.js";
import { OPERATIONS } from "../labs.js";
import { empty, fold, isCancelled } from "../ui.js";

const STATES = { running: ["", "running"], done: ["good"], failed: ["bad"], cancelled: [""] };

// What the learner has cancelled has not gone wrong.
const stateOf = ({ state, problem }) => (isCancelled(problem) ? "cancelled" : state);

export async function show() {
  const tasks = await get("activity");
  return {
    title: t("menu.activity"),
    text: t("activity.help"),
    live: ["activity"],
    content: tasks.length ? card({ flush: true, size: "long" }, record(tasks)) : empty("activity", t("activity.empty")),
  };
}

function record(tasks) {
  const names = [t("activity.what"), t("labs.state"), t("activity.started"), t("activity.duration")];
  return table(names, tasks.map(row));
}

// The last operations, in one piece of another screen.
export function lately(tasks, most = 8) {
  if (!tasks.length) return null;
  const one = (task) => {
    const { kind, subject, started } = task;
    const state = stateOf(task);
    return line({ image: state === "running" ? icon("running") : lamp(STATES[state][0], t(`activity.state.${state}`)), title: t(`activity.${kind}`, { subject }), text: date(started) });
  };
  return card(
    { title: t("menu.activity"), image: "activity", side: h("a", { href: "/activity" }, t("see-all")), flush: true, size: "grows" },
    lines(tasks.slice(0, most).map(one), "brief some"),
  );
}

export const latelyInLabs = (tasks) => lately(tasks.filter(({ kind }) => OPERATIONS.includes(kind)));

function row(task) {
  const state = stateOf(task);
  return [
    [
      h("span", { class: "name" }, t(`activity.${task.kind}`, { subject: task.subject })),
      task.problem && h("p", { class: `small ${state === "failed" ? "bad" : "soft"}` }, t(`error.${task.problem}`)),
      task.log && fold(`activity ${task.id}`, { class: "small" }, t("technical-detail"), h("pre", { class: "log" }, task.log)),
    ],
    tag(t(`activity.state.${state}`), ...STATES[state]),
    date(task.started),
    task.finished && duration(task.finished - task.started),
  ];
}
