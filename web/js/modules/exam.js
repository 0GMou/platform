import { h } from "../dom.js";
import { t } from "../i18n.js";
import { unavailable } from "./blocks.js";

export const name = "exam";
export const available = false;

export function show(certification) {
  const items = certification.exams.map((exam) => {
    const { score, maximum, official } = exam.pass;
    const pass = t(official ? "exam.pass" : "exam.pass-estimated", { score, maximum });
    return h(
      "li",
      {},
      h(
        "div",
        { class: "item" },
        h("span", { class: "name" }, exam.title),
        h("span", { class: "soft" }, t("minutes", { count: exam.minutes })),
        h("span", { class: "soft" }, pass),
      ),
    );
  });
  return [unavailable(t("exam.unavailable")), h("ul", { class: "items" }, items)];
}
