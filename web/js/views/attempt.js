// An attempt of a set of questions: one question at a time, and the result at the end. That of an
// exercise is only to review it, because it is done in its own screen.

import { get, post } from "../api.js";
import { draw, go } from "../app.js";
import { bar, button, card, facts, h, rich } from "../dom.js";
import { date, t } from "../i18n.js";
import * as exercise from "../exercise.js";
import * as practice from "../modules/practice.js";
import { answering, control, feedback, lacking, resultOf, statement, toneOf } from "../questions.js";
import { attempt as run, confirm, toast } from "../ui.js";
import * as exam from "./exam.js";

// Question being shown, by the code of its attempt, so that going back to it does not lose the place. The
// number of one that was left blank is given to the next one.
const places = new Map();
// Attempts whose last correction is still being seen.
const closing = new Set();

export async function show({ id }) {
  const attempt = await get(`attempts/${id}`);
  if (attempt.kind === "exam") return exam.of(attempt);
  for (const item of attempt.questions ?? []) item.language = attempt.language;
  const isExercise = attempt.kind === "exercise";
  const name = isExercise ? "practice" : "tests";
  const section = `/certifications/${attempt.certification}/${name}`;
  const about = [attempt.finished && date(attempt.finished), t("version", { version: attempt.version })];
  const asks = !attempt.finished || closing.has(attempt.code);
  return {
    certification: attempt.certification,
    section,
    trail: [[t(`module.${name}`), section]],
    title: attempt.title,
    language: attempt.language,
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
    content: exercise.paper(exercise.statement(attempt, { more: exercise.helps(attempt) }), exercise.objectives(attempt), exercise.works(attempt)),
    side: [
      card({ title: t("progress.result"), image: "practice" }, attempt.graded && exercise.score(attempt), h("a", { class: "button main", href: `/${address}` }, t("exercise.open"))),
      attempt.drawn.length
        ? exercise.repeating(t("practice.repeat.help"), () => practice.repeat(attempt.certification, attempt), t("practice.repeat"))
        : exercise.repeating(t("test.repeat.help"), repeat),
    ],
  };
}

// Asks something of an attempt of questions. The code says which one is seen here, because the number can
// be already of another one.
const ask = ({ id, code }, action, body) => post(`attempts/${id}/${action}`, { ...body, code });

function question(attempt) {
  const { questions } = attempt;
  const pending = questions.findIndex((item) => !item.result);
  // A copy can bring one with everything answered and still open.
  const hasPending = pending >= 0;
  const place = places.get(attempt.code) ?? (hasPending ? pending : questions.length - 1);
  const move = (to) => {
    places.set(attempt.code, to);
    // It is read from its beginning.
    return draw({ moved: true });
  };
  const item = questions[place];
  const next = questions.findIndex((other, index) => index > place && !other.result);
  const following = next >= 0 ? next : pending;
  const answer = answering(item, `${attempt.code} ${place}`);
  const send = (event) => {
    event.preventDefault();
    const given = answer.value();
    const lacks = lacking(item, given);
    if (lacks) return toast(t(`question.lacks.${lacks}`));
    run(async () => {
      places.set(attempt.code, place);
      const after = await ask(attempt, "answers", { position: place, answer: given });
      // The last answer closes the attempt, but its correction is seen first.
      if (after.finished) closing.add(attempt.code);
      await draw();
    });
  };
  const finish = () =>
    run(async () => {
      await ask(attempt, "finish");
      await draw({ moved: true });
    });
  const see = () => {
    closing.delete(attempt.code);
    draw({ moved: true });
  };
  // Each one takes the place of the one before, also for the keyboard.
  const id = "ui:go-on";
  const main = attempt.finished
    ? button(t("test.see-result"), see, "main", { id })
    : !item.result
      ? h("button", { type: "submit", class: "button main", id }, t("question.check"))
      : hasPending
        ? button(t("question.next"), () => move(following), "main", { id })
        : button(t("test.finish"), finish, "main", { id });
  return {
    content: h(
      "form",
      { class: "long", onsubmit: send },
      card(
        { title: t("question.position", { position: place + 1, total: questions.length }), image: "tests" },
        attempt.introduction && h("div", { class: "message" }, rich(attempt.introduction, attempt.language)),
        statement(item),
        answer.element,
        item.result && feedback(item),
        h("div", { class: "row last" }, main, !item.result && next >= 0 && button(t("question.skip"), () => move(next))),
      ),
    ),
    side: [
      card(
        { title: t("test.questions"), image: "tests" },
        dots(questions, place, move),
        !attempt.finished && hasPending && button(t("test.finish"), finish),
      ),
      counts(questions),
    ],
  };
}

// How many there are of each result.
function counts(questions) {
  const results = questions.filter((item) => item.result).map(resultOf);
  const count = (name) => `${results.filter((result) => result === name).length}`;
  return card(
    { title: t("menu.progress"), image: "progress", side: t("progress.of", { done: results.length, total: questions.length }) },
    bar(results.length, questions.length, t("test.questions")),
    facts([...["passed", "partial", "failed", "blank"].map((name) => [t(`question.${name}`), count(name)]), [t("question.pending"), `${questions.length - results.length}`]]),
  );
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

function result(attempt) {
  const start = (begin) => () =>
    run(async () => {
      const { id } = await begin();
      await go(`/attempts/${id}`);
    });
  const again = () => post(`certifications/${attempt.certification}/sets/${attempt.set}`);
  const { questions } = attempt;
  return {
    content: h(
      "div",
      { class: "stack long" },
      attempt.introduction && h("div", { class: "message" }, rich(attempt.introduction, attempt.language)),
      questions.map((item, index) =>
        card(
          { title: t("question.position", { position: index + 1, total: questions.length }), image: "tests" },
          statement(item),
          control(item).element,
          feedback(item),
        ),
      ),
    ),
    side: [
      card({ title: t("progress.result"), image: "progress" }, exercise.score(attempt), button(t("test.again"), start(again), "main")),
      counts(questions),
      attempt.generated && exercise.repeating(t("test.repeat.help"), start(() => ask(attempt, "repeat"))),
    ],
  };
}
