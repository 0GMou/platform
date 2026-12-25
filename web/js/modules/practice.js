import { draw } from "../app.js";
import { h, icon, line, lines, segments, tag } from "../dom.js";
import { t } from "../i18n.js";
import { blocks } from "./blocks.js";

export const name = "practice";

const STATES = { new: "", failed: "bad", passed: "good", changed: "notice" };

export const isPassed = ({ state }) => state === "passed" || state === "changed";
export const isPending = ({ state }) => state !== "passed";

export const tally = ({ exercises }) => [exercises.filter(isPassed).length, exercises.length];

const FILTERS = { all: () => true, pending: isPending, passed: isPassed };
let filter = "all";

export function filters() {
  const options = Object.keys(FILTERS).map((value) => [value, t(`exercise.filter.${value}`)]);
  const choose = (value) => {
    filter = value;
    draw();
  };
  return segments(t("module.practice"), options, filter, choose);
}

export function show(certification) {
  const found = blocks(certification, name, tally, (block) => {
    const exercises = block.exercises.filter(FILTERS[filter]);
    return exercises.length > 0 && lines(exercises.map((exercise) => one(certification, exercise)));
  });
  return found.length ? found : h("p", { class: "card soft" }, t("exercise.filter.none"));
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
