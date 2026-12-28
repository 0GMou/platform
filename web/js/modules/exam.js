import { card, line, lines, said, tag } from "../dom.js";
import { number, t } from "../i18n.js";

export const name = "exam";

export function passMark({ score, maximum, official }) {
  return t(official ? "exam.pass" : "exam.pass-estimated", { score: number(score, 10), maximum });
}

export function show(certification) {
  const one = ({ id, title, minutes, pass, open, passed, attempts }) =>
    line({
      href: `/certifications/${certification.key}/exams/${id}`,
      title: said(title, certification.language),
      text: `${t("minutes", { count: minutes })} · ${passMark(pass)}`,
      side: [
        open && tag(t("progress.open"), "notice"),
        passed ? tag(t("exam.passed"), "good") : attempts > 0 && tag(t("exam.attempts", { count: attempts })),
      ],
    });
  return card({ flush: true, size: "long" }, lines(certification.exams.map(one)));
}
