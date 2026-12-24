import { h } from "../dom.js";
import { t } from "../i18n.js";
import { blocks, unavailable } from "./blocks.js";

export const name = "practice";
export const available = false;

export function show(certification) {
  const items = blocks(certification, (block) =>
    block.exercises.map((exercise) =>
      h(
        "div",
        { class: "item" },
        h("span", { class: "name" }, exercise.title),
        exercise.minutes && h("span", { class: "soft" }, t("minutes", { count: exercise.minutes })),
      ),
    ),
  );
  return [unavailable(t("practice.unavailable")), ...items];
}
