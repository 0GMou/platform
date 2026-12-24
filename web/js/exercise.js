// Shows an attempt of an exercise: what it asks, how it is graded and its hints.

import { h, icon, rich, tag } from "./dom.js";
import { number, t } from "./i18n.js";
import { remembered } from "./ui.js";

export function statement(attempt) {
  return h(
    "div",
    { class: "stack" },
    attempt.introduction && h("div", { class: "message" }, rich(attempt.introduction)),
    rich(attempt.statement),
  );
}

export function score(attempt) {
  return h(
    "p",
    { class: "score" },
    h("strong", {}, number(attempt.points)),
    h("span", { class: "lead soft" }, t("test.points", { count: attempt.maximum })),
  );
}

export function objectives(attempt) {
  const items = attempt.objectives.map((objective, position) => {
    const { result, supported } = objective;
    const tone = result ? (result.achieved ? "good" : "bad") : "";
    return h(
      "li",
      { class: `choice objective ${tone}` },
      result && icon(result.achieved ? "check" : "cross"),
      h(
        "div",
        { class: "stack tight grow" },
        h(
          "div",
          { class: "row spread" },
          h("span", {}, objective.title),
          supported
            ? h("span", { class: "small soft" }, t("exercise.points", { count: objective.points }))
            : tag(t("exercise.not-checked"), "notice"),
        ),
        result?.reasons.length > 0 && reasons(result.reasons, `reasons ${attempt.id} ${position}`),
      ),
    );
  });
  return h(
    "section",
    { class: "stack" },
    h("h2", {}, t("exercise.objectives")),
    h("ul", { class: "choices" }, items),
    attempt.grading === "all-or-nothing" && h("p", { class: "small soft" }, t("exercise.all-or-nothing")),
  );
}

// Why an objective is not achieved. It can give the solution away, so it is closed at first.
function reasons(list, key) {
  const text = (value) => (value === "true" ? t("yes") : value === "false" ? t("no") : value);
  const rows = list.map(({ property, expected, found, subject }) =>
    h(
      "div",
      { class: "stack tight" },
      h("p", {}, h("strong", {}, t(`reason.${property}`)), subject && [" · ", h("code", {}, `${subject}`)]),
      expected && h("p", { class: "small" }, t("reason.expected"), " ", h("code", {}, text(expected))),
      h("p", { class: "small" }, t("reason.found"), " ", found ? h("code", {}, text(found)) : t("reason.nothing")),
    ),
  );
  return remembered(key, t("exercise.why"), h("div", { class: "stack" }, rows));
}

export function helps(attempt, ...more) {
  if (!attempt.hints.length && !attempt.solution && !more.some(Boolean)) return null;
  const total = attempt["hints-total"];
  return h(
    "section",
    { class: "stack" },
    h("h2", {}, t("exercise.helps")),
    attempt.hints.map((hint, index) =>
      h("div", { class: "message stack tight" }, h("strong", {}, t("exercise.hint", { position: index + 1, total })), rich(hint)),
    ),
    attempt.solution &&
      h("div", { class: "message stack tight" }, h("strong", {}, t("exercise.solution")), rich(attempt.solution)),
    more,
  );
}
