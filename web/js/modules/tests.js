import { post } from "../api.js";
import { go } from "../app.js";
import { button, h, tag } from "../dom.js";
import { t } from "../i18n.js";
import { attempt } from "../ui.js";
import { blocks } from "./blocks.js";

export const name = "tests";
export const available = true;

export function show(certification) {
  const start = (set) =>
    attempt(async () => {
      const { id } = await post(`certifications/${certification.key}/sets/${set.id}`);
      await go(`/attempts/${id}`);
    });
  return blocks(certification, (block) =>
    block.sets.map((set) => {
      const count = (state) => set.questions.filter((question) => question === state).length;
      const passed = count("passed") + count("changed");
      const total = set.questions.length;
      return h(
        "div",
        { class: "item" },
        h("span", { class: "name" }, set.title),
        tag(t("test.passed", { done: passed, total }), passed === total ? "good" : "", passed === total && "check"),
        count("changed") > 0 && tag(t("test.changed", { count: count("changed") }), "notice", "notice"),
        set.open && h("a", { class: "button main", href: `/attempts/${set.open.id}` }, t("test.continue")),
        button(set.open ? t("test.again") : t("test.start"), () => start(set), set.open ? "" : "main"),
      );
    }),
  );
}
