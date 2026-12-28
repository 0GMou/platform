import { lamp, line, lines, said } from "../dom.js";
import { t } from "../i18n.js";
import { blocks } from "./blocks.js";

export const name = "theory";

export const tally = ({ lessons }) => [lessons.filter((lesson) => lesson.read).length, lessons.length];

export function lessonsOf(certification, block, current) {
  return lines(
    block.lessons.map((lesson) => {
      const element = line({
        href: `/certifications/${certification.key}/lessons/${lesson.id}`,
        image: lamp(lesson.read ? "good" : "", t(lesson.read ? "lesson.read" : "lesson.unread")),
        title: said(lesson.title, certification.language),
        text: lesson.minutes && t("minutes", { count: lesson.minutes }),
      });
      if (lesson.id === current) element.setAttribute("aria-current", "page");
      return element;
    }),
  );
}

export function show(certification) {
  return blocks(certification, name, tally, (block) => lessonsOf(certification, block));
}
