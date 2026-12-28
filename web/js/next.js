// What the learner can go on with in a certification: first what is started, and then what is new.

import { bar, button, h, icon, line, lines, picture, said, tag } from "./dom.js";
import { percent, t } from "./i18n.js";
import { isOpen, isPending, start } from "./modules/practice.js";
import * as tests from "./modules/tests.js";

// Each step says to which module it belongs.
export function stepsOf(certification, labs) {
  const address = `/certifications/${certification.key}`;
  const all = (name) => certification.blocks.flatMap((block) => block[name]);
  const lab = labs.find((lab) => lab.certification === certification.key && !lab.exam && lab.current && !lab.current.done);
  const lesson = all("lessons").find((lesson) => !lesson.read);
  const set = all("sets").find((set) => !set.open && set.questions.some((state) => state === "new" || state === "failed"));
  const exercise = all("exercises").find((item) => isPending(item) && !item.problems.length && item.id !== lab?.current.exercise);
  // One that is drawn is done with others, and not alone.
  const practice = exercise && certification.practices.find(({ exercises }) => exercises.includes(exercise.id));
  const open = certification.practices.filter((one) => isOpen(one) && one.open.exercise !== lab?.current.exercise);
  const { language } = certification;
  const step = (module, href, title, text, started = false) => ({ module, href, title, language, text, started });
  const exam = certification.exams.find((exam) => exam.open);
  // Until it ends, nothing else can be practised.
  if (exam) return [step("exam", `/attempts/${exam.open}`, exam.title, t("next.exam"), true)];
  return [
    lab && step("practice", `${address}/exercises/${lab.current.exercise}`, lab.current.title, t("next.exercise"), true),
    ...open.map((one) => step("practice", `${address}/exercises/${one.open.exercise}`, one.title, t("next.practice"), true)),
    ...all("sets").filter((set) => set.open).map((set) => step("tests", `/attempts/${set.open.id}`, set.title, t("next.test"), true)),
    lesson && step("theory", `${address}/lessons/${lesson.id}`, lesson.title, t("next.lesson")),
    set && { ...step("tests", `${address}/tests`, set.title, t("next.test")), begin: () => tests.start(certification.key, set.id) },
    practice && !isOpen(practice) && { ...step("practice", `${address}/practice`, practice.title, t("next.practice")), begin: () => start(certification.key, practice.id), name: "practice.new" },
    exercise && !practice && step("practice", `${address}/exercises/${exercise.id}`, exercise.title, t("next.exercise")),
  ].filter(Boolean);
}

// Steps that are told after the first one.
const MORE = 3;

function stepLine({ module, href, title, language, text, started }) {
  return line({ href, image: icon(module), title: said(title, language), text, side: started && tag(t("progress.open"), "notice") });
}

// One step, with the button to do it. `begin` does it when there is nothing to open yet, with the `name` of its button.
export function lead({ module, href, title, language, text, started, begin, name = started ? "test.continue" : "test.start" }) {
  return h(
    "div",
    { class: "row lead" },
    h("span", { class: "sign" }, icon(module)),
    h("div", { class: "grow" }, h("p", { class: "small soft" }, text), h("p", { class: "name" }, said(title, language))),
    begin ? button(t(name), begin, "main") : h("a", { class: "button main", href }, t(name)),
  );
}

// A certification with its first step, and those that come after it. `about` says what it is.
export function hero(certification, [first, ...others], about) {
  const { image, done, total } = certification;
  const text = t("progress.percent", { percent: percent(done, total) });
  return h(
    "section",
    { class: "card hero wide" },
    image && picture(image),
    h(
      "div",
      { class: "stack" },
      about,
      total > 0 && h("div", { class: "stack tight" }, h("span", { class: "small soft" }, text), bar(done, total, t("menu.progress"))),
      first ? lead(first) : h("p", { class: "soft" }, t("next.none")),
      others.length > 0 && lines(others.slice(0, MORE).map(stepLine), "brief"),
    ),
  );
}
