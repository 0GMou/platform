import { post } from "../api.js";
import { draw, go } from "../app.js";
import { button, card, h, icon, line, lines, said, segments, tag } from "../dom.js";
import { t } from "../i18n.js";
import { attempt, confirm } from "../ui.js";
import { expectAnother } from "../views/exercise.js";
import { blocks } from "./blocks.js";

export const name = "practice";

// How its attempts are told from the others.
export const kind = "exercise";

const STATES = { new: "", failed: "bad", passed: "good", changed: "notice" };

export const isPassed = ({ state }) => state === "passed" || state === "changed";
export const isPending = ({ state }) => state !== "passed";

export const tally = ({ exercises }) => [exercises.filter(isPassed).length, exercises.length];

const FILTERS = { all: () => true, pending: isPending, passed: isPassed };
let filter = "all";

function filters() {
  const options = Object.keys(FILTERS).map((value) => [value, t(`exercise.filter.${value}`)]);
  const choose = (value) => {
    filter = value;
    draw();
  };
  return segments(t("module.practice"), options, filter, choose);
}

export function show(certification) {
  const items = (block) => {
    const exercises = block.exercises.filter(FILTERS[filter]);
    return exercises.length > 0 && exercisesOf(certification, exercises);
  };
  return [practices(certification), blocks(certification, name, tally, items, filters())];
}

// Whether a practice is halfway.
export const isOpen = ({ open }) => open && open.done < open.total;

// Those that are drawn each time from the exercises of a scenario.
function practices({ key, language, practices: all }) {
  if (!all.length) return null;
  const one = (practice) => {
    const { id, title, amount, problems, busy, open } = practice;
    const again = isOpen(practice);
    return line({
      title: said(title, language),
      text: again ? t("progress.of", { done: open.done, total: open.total }) : t("practice.amount", { count: amount }),
      image: icon(name),
      side: problems.length
        ? tag(t("exercise.state.unsupported"), "notice")
        : [
            button(t("practice.new"), () => start(key, id, again), again ? "" : "main", { disabled: busy }),
            again && h("a", { class: "button main", href: `/certifications/${key}/exercises/${open.exercise}` }, t("test.continue")),
          ],
    });
  };
  return card({ title: t("practice.drawn"), image: name, flush: true, size: "long" }, lines(all.map(one)));
}

// Draws another practice and goes to its first exercise. `loses` says that there is one halfway.
export function start(key, scenario, loses) {
  const open = async () => {
    const { exercise } = await post(`certifications/${key}/scenarios/${scenario}`);
    expectAnother();
    await go(`/certifications/${key}/exercises/${exercise}`);
  };
  return loses ? confirm(t("practice.new"), t("practice.new.question"), t("practice.new"), open) : attempt(open);
}

// The same exercises with the same values as an attempt of one of them.
export function repeat(key, { id, drawn: [first] }) {
  const open = async () => {
    await post(`certifications/${key}/exercises/${first}`, { attempt: id });
    expectAnother();
    await go(`/certifications/${key}/exercises/${first}`);
  };
  return confirm(t("practice.repeat"), t("exercise.repeat.question"), t("practice.repeat"), open);
}

export function exercisesOf(certification, exercises, current) {
  return lines(
    exercises.map((exercise) => {
      const element = one(certification, exercise);
      if (exercise.id === current) element.setAttribute("aria-current", "page");
      return element;
    }),
  );
}

function one(certification, { id, title, minutes, state, problems }) {
  const missing = problems.length > 0 && state === "new";
  return line({
    href: `/certifications/${certification.key}/exercises/${id}`,
    image: icon(name),
    title: said(title, certification.language),
    text: minutes && t("minutes", { count: minutes }),
    side: missing ? tag(t("exercise.state.unsupported"), "notice") : tag(t(`exercise.state.${state}`), STATES[state]),
  });
}
