// An attempt of a set of questions: one question at a time, and the result at the end. That of an
// exercise is only to review it, because it is done in its own screen.

import { get, post } from "../api.js";
import { draw, go } from "../app.js";
import { button, h, rich, sheet, tag } from "../dom.js";
import { date, number, t } from "../i18n.js";
import * as exercise from "../exercise.js";
import { control, resultOf, toneOf } from "../questions.js";
import { attempt as run, confirm } from "../ui.js";

// Question being shown, by attempt, so that going back to it does not lose the place.
const places = new Map();

export async function show({ id }) {
  const attempt = await get(`attempts/${id}`);
  return attempt.kind === "exercise" ? review(attempt) : page(attempt);
}

function page(attempt) {
  return {
    title: attempt.title,
    content: h("div", { class: "stack wide" }, head(attempt), attempt.finished ? result(attempt) : question(attempt)),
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
    title: attempt.title,
    content: h(
      "div",
      { class: "stack wide" },
      h(
        "div",
        { class: "stack" },
        h("p", {}, h("a", { href: `/certifications/${attempt.certification}/practice` }, t("exercise.all"))),
        h("h1", {}, attempt.title),
        attempt.graded && exercise.score(attempt),
        h("p", { class: "soft" }, `${date(attempt.graded ?? attempt.started)} · ${t("version", { version: attempt.version })}`),
        h("div", { class: "row" }, h("a", { class: "button main", href: `/${address}` }, t("exercise.open")), button(t("test.repeat"), repeat)),
        h("p", { class: "small soft" }, t("test.repeat.help")),
      ),
      exercise.statement(attempt),
      exercise.objectives(attempt),
      exercise.helps(attempt),
    ),
  };
}

function head(attempt) {
  return h(
    "div",
    { class: "stack" },
    h("p", {}, h("a", { href: `/certifications/${attempt.certification}/tests` }, t("test.all"))),
    h("h1", {}, attempt.title),
    attempt.introduction && h("div", { class: "message" }, rich(attempt.introduction)),
  );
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
      if (after.finished) return last(after, place);
      await draw();
    });
  };
  const finish = () => run(async () => {
    await post(`attempts/${attempt.id}/finish`);
    await draw();
  });
  return sheet(
    side(questions, place, move),
    h(
      "form",
      { class: "question", onsubmit: send },
      statement(item),
      answer.element,
      item.result && feedback(item),
      h(
        "div",
        { class: "row" },
        item.result
          ? button(t("question.next"), () => move(following), "main")
          : h("button", { type: "submit", class: "button main" }, t("question.check")),
        !item.result && next >= 0 && button(t("question.skip"), () => move(next)),
        button(t("test.finish"), finish),
      ),
    ),
  );
}

function side(questions, place, move) {
  return [
    h("h2", {}, t("question.position", { position: place + 1, total: questions.length })),
    dots(questions, place, move),
  ];
}

function last(attempt, place) {
  const item = attempt.questions[place];
  const main = document.querySelector("main");
  main.replaceChildren(
    h(
      "div",
      { class: "stack wide" },
      head(attempt),
      sheet(
        side(attempt.questions, place),
        h(
          "div",
          { class: "question" },
          statement(item),
          control(item).element,
          feedback(item),
          h("div", { class: "row" }, button(t("test.see-result"), () => draw({ moved: true }), "main")),
        ),
      ),
    ),
  );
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
        disabled: !move,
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
  return [
    h(
      "div",
      { class: "stack" },
      h(
        "p",
        { class: "score" },
        h("strong", {}, number(attempt.points)),
        h("span", { class: "lead soft" }, t("test.points", { count: attempt.maximum })),
      ),
      h("p", { class: "soft" }, `${date(attempt.finished)} · ${t("version", { version: attempt.version })}`),
      h(
        "div",
        { class: "row" },
        button(t("test.again"), start(again), "main"),
        attempt.generated && button(t("test.repeat"), start(`attempts/${attempt.id}/repeat`)),
      ),
      attempt.generated && h("p", { class: "small soft" }, t("test.repeat.help")),
    ),
    attempt.questions.map((item, index) =>
      sheet(
        h("h2", {}, t("question.position", { position: index + 1, total: attempt.questions.length })),
        h("div", { class: "question" }, statement(item), control(item).element, feedback(item)),
      ),
    ),
  ];
}
