import { draw } from "../app.js";
import { h, segments, tag } from "../dom.js";
import { t } from "../i18n.js";
import { blocks } from "./blocks.js";

export const name = "practice";
export const available = true;

const STATES = { new: "", failed: "bad", passed: "good", changed: "notice" };

export const isPassed = ({ state }) => state === "passed" || state === "changed";
export const isPending = ({ state }) => state !== "passed";

export const tally = ({ exercises }) => [exercises.filter(isPassed).length, exercises.length];

const FILTERS = { all: () => true, pending: isPending, passed: isPassed };
let filter = "all";

export function show(certification) {
  const options = Object.keys(FILTERS).map((value) => [value, t(`exercise.filter.${value}`)]);
  const choose = (value) => {
    filter = value;
    draw();
  };
  const cards = (block) => {
    const found = block.exercises.filter(FILTERS[filter]);
    return found.length > 0 && h("ul", { class: "cards inside" }, found.map((exercise) => h("li", {}, card(certification, exercise))));
  };
  const found = blocks(certification, name, tally, cards);
  return [
    segments(t("module.practice"), options, filter, choose),
    found.length ? found : h("p", { class: "soft" }, t("exercise.filter.none")),
  ];
}

function card(certification, { id, title, minutes, state, problems }) {
  const missing = problems.length > 0 && state === "new";
  return h(
    "a",
    { class: "card", href: `/certifications/${certification.key}/exercises/${id}` },
    h("h3", {}, title),
    h(
      "div",
      { class: "row spread" },
      missing ? tag(t("exercise.state.unsupported"), "notice") : tag(t(`exercise.state.${state}`), STATES[state]),
      minutes && h("span", { class: "small soft" }, t("minutes", { count: minutes })),
    ),
  );
}
