import { h, tag } from "../dom.js";
import { t } from "../i18n.js";
import { blocks } from "./blocks.js";

export const name = "theory";
export const available = true;

export function show(certification) {
  return blocks(
    certification,
    (block) =>
      block.lessons.map((lesson) =>
        h(
          "a",
          { href: `/certifications/${certification.key}/lessons/${lesson.id}` },
          h("span", { class: "name" }, lesson.title),
          lesson.minutes && h("span", { class: "soft" }, t("minutes", { count: lesson.minutes })),
          lesson.read ? tag(t("lesson.read"), "good", "check") : tag(t("lesson.unread")),
        ),
      ),
  );
}
