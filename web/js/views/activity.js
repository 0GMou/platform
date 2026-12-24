// Record of what the application does in the background.

import { get } from "../api.js";
import { h, tag } from "../dom.js";
import { date, t } from "../i18n.js";
import { empty } from "../ui.js";

const STATES = { running: ["", "running"], done: ["good", "check"], failed: ["bad", "cross"] };

// Details that are open, to keep them open when the record changes.
const open = new Set();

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
  const remember = (event) => (event.target.open ? open.add(task.id) : open.delete(task.id));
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
    task.log &&
      h(
        "details",
        { open: open.has(task.id), ontoggle: remember },
        h("summary", { class: "small soft" }, t("technical-detail")),
        h("pre", { class: "log" }, task.log),
      ),
  );
}
