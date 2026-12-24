import { h, tag } from "../dom.js";
import { t } from "../i18n.js";
import { blocks } from "./blocks.js";

export const name = "practice";
export const available = true;

const STATES = {
  new: () => tag(t("exercise.state.new")),
  failed: () => tag(t("exercise.state.failed"), "bad"),
  passed: () => tag(t("exercise.state.passed"), "good", "check"),
  changed: () => tag(t("exercise.state.changed"), "notice", "notice"),
};

export function show(certification) {
  return blocks(certification, (block) =>
    block.exercises.map((exercise) =>
      h(
        "a",
        { href: `/certifications/${certification.key}/exercises/${exercise.id}` },
        h("span", { class: "name" }, exercise.title),
        exercise.minutes && h("span", { class: "soft" }, t("minutes", { count: exercise.minutes })),
        exercise.problems.length > 0 && exercise.state === "new"
          ? tag(t("exercise.state.unsupported"), "notice")
          : STATES[exercise.state](),
      ),
    ),
  );
}
