// Results of every certification, also of those that are no longer installed.

import { get } from "../api.js";
import { card, h, table, tag } from "../dom.js";
import { date, number, percent, t } from "../i18n.js";
import { empty, origin } from "../ui.js";
import { progressOf } from "./certification.js";

export async function show() {
  const items = await get("progress");
  return {
    title: t("menu.progress"),
    text: t("progress.help"),
    live: ["library"],
    content: items.length ? items.map((item) => one(item, items)) : empty("progress", t("progress.empty")),
  };
}

function one(item, items) {
  const { attempts, total } = item;
  const title = item.removed ? item.title : h("a", { href: `/certifications/${item.key}` }, item.title);
  const side = item.removed
    ? tag(t("progress.removed"), "notice")
    : total > 0 && h("span", { class: "soft" }, t("progress.percent", { percent: percent(item.done, total) }));
  const names = [t("progress.attempt"), t("progress.result"), t("activity.started")];
  return card(
    { title, image: "library", side, flush: true },
    origin(item, items),
    h(
      "div",
      { class: "split" },
      total > 0 && h("div", { class: "inside stack" }, item.blocks.filter((block) => block.total).map(progressOf)),
      attempts.length ? table(names, attempts.map(row)) : h("p", { class: "note soft" }, t("progress.no-attempts")),
    ),
  );
}

// Some exams do not say the score.
function row({ id, title, started, finished, points, maximum, passed = points >= maximum }) {
  const score = finished && (points === null ? t("exam.handed") : t("progress.score", { points: number(points), maximum: number(maximum) }));
  return [
    h("a", { class: "whole", href: `/attempts/${id}` }, title),
    score ? tag(score, passed ? "good" : "") : tag(t("progress.open"), "notice"),
    date(started),
  ];
}
