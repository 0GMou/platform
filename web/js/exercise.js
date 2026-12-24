// Shows an attempt of an exercise: what it asks, how it is graded and its hints.

import { card, h, lamp, rich, ring, section, tag } from "./dom.js";
import { date, number, percent, t } from "./i18n.js";
import { fold } from "./ui.js";

export function statement(attempt) {
  return section(
    t("exercise.statement"),
    null,
    attempt.introduction && h("div", { class: "message" }, rich(attempt.introduction)),
    rich(attempt.statement),
    limits(attempt),
  );
}

// Programs that cannot be used, or not in all the machines.
export function limits(item) {
  const list = item["tool-limits"] ?? [];
  if (!list.length) return null;
  const one = ({ program, "max-machines": most, "on-breach": breach }) => {
    const text = most ? t("limit.most", { program, count: most }) : t("limit.none", { program });
    return h("li", {}, text, " ", h("span", { class: "soft" }, t(`limit.${breach}`)));
  };
  return h("ul", { class: "plain small" }, list.map(one));
}

export function breaches(list) {
  const one = ({ program, machines, "on-breach": breach }) =>
    h("p", {}, t("limit.broken", { program, machines: machines.map((name) => name.split("/").pop()).join(", ") }), breach === "fail" && [" ", t("limit.failed")]);
  return h("div", { class: "message bad stack tight" }, list.map(one));
}

export function recorded() {
  return h("p", { class: "message small" }, t("exercise.recorded"));
}

// Of a graded attempt, or of a finished test.
export function score({ points, maximum, graded, finished }) {
  return h(
    "div",
    { class: "row score" },
    ring(points, maximum, percent(points, maximum)),
    h(
      "div",
      { class: "stack tight grow" },
      h("strong", {}, `${number(points)} ${t("test.points", { count: maximum })}`),
      h("span", { class: "small soft" }, t("exercise.graded", { date: date(graded ?? finished) })),
    ),
  );
}

export function objectives(attempt) {
  const items = attempt.objectives.map((objective, position) => {
    const { result, supported } = objective;
    const tone = result ? (result.achieved ? "good" : "bad") : "";
    return h(
      "li",
      { class: `card objective ${tone}` },
      result ? lamp(tone) : h("span", { class: "lamp" }, `${position + 1}`),
      h(
        "div",
        { class: "stack tight grow" },
        h("p", {}, objective.title),
        h(
          "div",
          { class: "row" },
          result && tag(t(result.achieved ? "exercise.achieved" : "exercise.not-achieved"), tone),
          supported ? tag(t("exercise.points", { count: objective.points })) : tag(t("exercise.not-checked"), "notice"),
        ),
        result?.reasons.length > 0 && reasons(result.reasons, `reasons ${attempt.id} ${position}`),
      ),
    );
  });
  return section(
    t("exercise.objectives"),
    null,
    h("ol", { class: "objectives" }, items),
    attempt.grading === "all-or-nothing" && h("p", { class: "small soft" }, t("exercise.all-or-nothing")),
  );
}

// Why an objective is not achieved. It can give the solution away, so it is closed at first.
function reasons(list, key) {
  const text = (value) => (value === "true" ? t("yes") : value === "false" ? t("no") : value);
  const rows = list.map(({ property, expected, found, subject }) =>
    h(
      "div",
      { class: "stack tight reason" },
      h("p", {}, h("strong", {}, t(`reason.${property}`)), subject && [" · ", h("code", {}, `${subject}`)]),
      expected && h("p", { class: "small" }, t("reason.expected"), " ", h("code", {}, text(expected))),
      h("p", { class: "small" }, t("reason.found"), " ", found ? h("code", {}, text(found)) : t("reason.nothing")),
    ),
  );
  return fold(key, {}, t("exercise.why"), rows);
}

export function helps(attempt, more) {
  if (!attempt.hints.length && !attempt.solution && !more) return null;
  const total = attempt["hints-total"];
  const help = (title, html) => h("div", { class: "stack tight" }, h("strong", {}, title), rich(html));
  return card(
    { title: t("exercise.helps"), image: "help" },
    attempt.hints.map((hint, index) => help(t("exercise.hint", { position: index + 1, total }), hint)),
    attempt.solution && help(t("exercise.solution"), attempt.solution),
    more,
  );
}
