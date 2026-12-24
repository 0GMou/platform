// What the learner can go on with in a certification: first what is started, and then what is new.

import { card, h, icon, line, lines, tag } from "./dom.js";
import { t } from "./i18n.js";
import { isPending } from "./modules/practice.js";

export function next(certification, labs, title) {
  const address = `/certifications/${certification.key}`;
  const all = (name) => certification.blocks.flatMap((block) => block[name]);
  const lab = labs.find((lab) => lab.certification === certification.key && lab.current && !lab.current.done);
  const lesson = all("lessons").find((lesson) => !lesson.read);
  const set = all("sets").find((set) => !set.open && set.questions.some((state) => state === "new" || state === "failed"));
  const exercise = all("exercises").find((item) => isPending(item) && !item.problems.length && item.id !== lab?.current.exercise);
  const step = (image, href, title, text, started) => line({ href, image: icon(image), title, text, side: started && tag(t("progress.open"), "notice") });
  const exam = certification.exams.find((exam) => exam.open);
  const steps = [
    exam && step("exam", `/attempts/${exam.open}`, exam.title, t("next.exam"), true),
    lab && step("practice", `${address}/exercises/${lab.current.exercise}`, lab.current.title, t("next.exercise"), true),
    ...all("sets").filter((set) => set.open).map((set) => step("tests", `/attempts/${set.open.id}`, set.title, t("next.test"), true)),
    lesson && step("theory", `${address}/lessons/${lesson.id}`, lesson.title, t("next.lesson")),
    set && step("tests", `${address}/tests`, set.title, t("next.test")),
    exercise && step("practice", `${address}/exercises/${exercise.id}`, exercise.title, t("next.exercise")),
  ].filter(Boolean);
  return card(
    { title, image: "next", flush: true },
    steps.length ? lines(steps) : h("p", { class: "note soft" }, t("next.none")),
  );
}
