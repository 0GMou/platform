import { draw } from "../app.js";
import { icon, line, lines, segments, tag } from "../dom.js";
import { t } from "../i18n.js";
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
  return blocks(certification, name, tally, items, filters());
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
    title,
    text: minutes && t("minutes", { count: minutes }),
    side: missing ? tag(t("exercise.state.unsupported"), "notice") : tag(t(`exercise.state.${state}`), STATES[state]),
  });
}
