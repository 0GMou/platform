// An attempt of a set of questions: one question at a time, and the result at the end. That of an
// exercise is only to review it, because it is done in its own screen.

import { get, post } from "../api.js";
import { draw, go } from "../app.js";
import { bar, button, card, h, rich, tag } from "../dom.js";
import { date, t } from "../i18n.js";
import * as exercise from "../exercise.js";
import { control, resultOf, toneOf } from "../questions.js";
import { attempt as run, confirm } from "../ui.js";

// Question being shown, by attempt, so that going back to it does not lose the place.
const places = new Map();
// Attempts whose last correction is still being seen.
const closing = new Set();

export async function show({ id }) {
  const attempt = await get(`attempts/${id}`);
  const isExercise = attempt.kind === "exercise";
  const name = isExercise ? "practice" : "tests";
  const section = `/certifications/${attempt.certification}/${name}`;
  const about = [attempt.finished && date(attempt.finished), t("version", { version: attempt.version })];
  const asks = !attempt.finished || closing.has(attempt.id);
  return {
    certification: attempt.certification,
    section,
    trail: [[t(`module.${name}`), section]],
    title: attempt.title,
    text: about.filter(Boolean).join(" · "),
    ...(isExercise ? review(attempt) : asks ? question(attempt) : result(attempt)),
  };
}

function review(attempt) {
  const address = `certifications/${attempt.certification}/exercises/${attempt.exercise}`;
  const repeat = () =>
    confirm(t("test.repeat"), t("exercise.repeat.question"), t("test.repeat"), async () => {
      await post(address, { attempt: attempt.id });
      await go(`/${address}`);
    });
  return {
    content: [exercise.statement(attempt), exercise.objectives(attempt), exercise.helps(attempt)],
    side: card(
      { title: t("progress.result"), image: "practice" },
      attempt.graded && exercise.score(attempt),
      h("a", { class: "button main", href: `/${address}` }, t("exercise.open")),
      button(t("test.repeat"), repeat),
      h("p", { class: "small soft" }, t("test.repeat.help")),
    ),
  };
}

function question(attempt) {
  const { questions } = attempt;
  const pending = questions.findIndex((item) => !item.result);
  const place = places.get(attempt.id) ?? pending;
  const move = (to) => {
    places.set(attempt.id, to);
    return draw();
  };
  const item = questions[place];
  const next = questions.findIndex((other, index) => index > place && !other.result);
  const following = next >= 0 ? next : pending;
  const answer = control(item);
  const send = (event) => {
    event.preventDefault();
    run(async () => {
      places.set(attempt.id, place);
      const after = await post(`attempts/${attempt.id}/answers`, { position: place, answer: answer.value() });
      // The last answer closes the attempt, but its correction is seen first.
      if (after.finished) closing.add(attempt.id);
      await draw();
    });
  };
  const finish = () =>
    run(async () => {
      await post(`attempts/${attempt.id}/finish`);
      await draw({ moved: true });
    });
  const see = () => {
    closing.delete(attempt.id);
    draw({ moved: true });
  };
  const main = attempt.finished
    ? button(t("test.see-result"), see, "main")
    : item.result
      ? button(t("question.next"), () => move(following), "main")
      : h("button", { type: "submit", class: "button main" }, t("question.check"));
  const answered = questions.filter((other) => other.result).length;
  return {
    content: [
      attempt.introduction && h("div", { class: "message" }, rich(attempt.introduction)),
      h(
        "form",
        { onsubmit: send },
        card(
          { title: t("question.position", { position: place + 1, total: questions.length }), image: "tests" },
          statement(item),
          answer.element,
          item.result && feedback(item),
          h("div", { class: "row" }, main, !item.result && next >= 0 && button(t("question.skip"), () => move(next))),
        ),
      ),
    ],
    side: card(
      { title: t("test.questions"), image: "progress", side: t("progress.of", { done: answered, total: questions.length }) },
      bar(answered, questions.length, t("test.questions")),
      dots(questions, place, move),
      !attempt.finished && button(t("test.finish"), finish),
    ),
  };
}

function statement(item) {
  const element = rich(item.text);
  element.classList.add("statement");
  return element;
}

function dots(questions, place, move) {
  return h(
    "nav",
    { class: "dots", "aria-label": t("test.questions") },
    questions.map((item, index) => {
      const label = t("question.position", { position: index + 1, total: questions.length });
      const state = item.result ? `. ${t(`question.${resultOf(item)}`)}` : "";
      const properties = {
        type: "button",
        class: toneOf(item),
        "aria-label": label + state,
        "aria-current": index === place ? "step" : null,
        onclick: () => move(index),
      };
      return h("button", properties, `${index + 1}`);
    }),
  );
}

function feedback(item) {
  const { right, explanation } = item.result;
  const { points, maximum } = item.result;
  const worth = maximum ? t("question.points", { points, maximum }) : t("question.no-points");
  const accepted = item.kind === "text" && resultOf(item) !== "passed";
  return h(
    "div",
    { class: `message stack tight ${toneOf(item)}`, role: "status" },
    h("div", { class: "row spread" }, h("strong", {}, tag(t(`question.${resultOf(item)}`), toneOf(item))), h("span", { class: "small" }, worth)),
    accepted && h("p", {}, t("question.accepted", { answers: right.join(", ") })),
    explanation && rich(explanation),
  );
}

function result(attempt) {
  const start = (path) => () =>
    run(async () => {
      const { id } = await post(path);
      await go(`/attempts/${id}`);
    });
  const again = `certifications/${attempt.certification}/sets/${attempt.set}`;
  const { questions } = attempt;
  return {
    content: questions.map((item, index) =>
      card(
        { title: t("question.position", { position: index + 1, total: questions.length }), image: "tests" },
        statement(item),
        control(item).element,
        feedback(item),
      ),
    ),
    side: card(
      { title: t("progress.result"), image: "progress" },
      exercise.score(attempt),
      button(t("test.again"), start(again), "main"),
      attempt.generated && button(t("test.repeat"), start(`attempts/${attempt.id}/repeat`)),
      attempt.generated && h("p", { class: "small soft" }, t("test.repeat.help")),
    ),
  };
}
