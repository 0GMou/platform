// Results of every certification, also of those that are no longer installed.

import { get } from "../api.js";
import { card, h, line, lines, said, table, tag } from "../dom.js";
import { against, date, t } from "../i18n.js";
import { empty, origin } from "../ui.js";
import { wholeOf } from "./certification.js";

export async function show() {
  const items = await get("progress");
  return {
    title: t("menu.progress"),
    text: t("progress.help"),
    live: ["library"],
    content: items.length ? [items.map((item) => one(item, items)), all(items)] : empty("progress", t("progress.empty")),
  };
}

function one(item, items) {
  const { total } = item;
  const name = said(item.title, item.language);
  const title = item.removed ? name : h("a", { href: `/certifications/${item.key}` }, name);
  const side = item.removed && tag(t("progress.removed"), "notice");
  return card(
    { title, image: "library", side },
    origin(item, items),
    total > 0 ? wholeOf(item) : h("p", { class: "soft" }, t("progress.nothing")),
  );
}

// Every attempt, the last ones first.
function all(items) {
  const attempts = items.flatMap((item) => item.attempts.map((attempt) => ({ ...attempt, certification: said(item.title, item.language) }))).sort((one, other) => other.started - one.started);
  const names = [t("progress.attempt"), t("progress.certification"), t("progress.result"), t("activity.started")];
  return card(
    { title: t("progress.attempts"), image: "activity", flush: true, size: "grows" },
    attempts.length ? table(names, attempts.map(row)) : h("p", { class: "note soft" }, t("progress.no-attempts")),
  );
}

// Some exams do not say the score.
function scoreOf({ finished, points, maximum, mark = maximum, passed = points >= maximum }) {
  if (!finished) return tag(t("progress.open"), "notice");
  if (points === null) return tag(t("exam.handed"));
  return tag(t("progress.score", { points: against(points, mark), maximum }), passed ? "good" : "");
}

function row(attempt) {
  const { id, title, language, started, certification } = attempt;
  return [h("a", { class: "whole", href: `/attempts/${id}` }, said(title, language)), certification, scoreOf(attempt), date(started)];
}

export async function attemptsOf(key) {
  return (await get("progress")).find((item) => item.key === key)?.attempts ?? [];
}

// The last attempts, in one piece of another screen.
export function lastAttempts(attempts, size, most = 8) {
  if (!attempts.length) return null;
  const rows = attempts.slice(0, most).map((attempt) => line({ href: `/attempts/${attempt.id}`, title: said(attempt.title, attempt.language), text: date(attempt.started), side: scoreOf(attempt) }));
  return card(
    { title: t("exam.past"), image: "activity", side: h("a", { href: "/progress" }, t("see-all")), flush: true, size },
    lines(rows, "brief some"),
  );
}
