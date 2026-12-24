import { card, line, lines } from "../dom.js";
import { t } from "../i18n.js";
import { unavailable } from "./blocks.js";

export const name = "exam";
export const available = false;

export function show(certification) {
  const items = certification.exams.map((exam) => {
    const { score, maximum, official } = exam.pass;
    const pass = t(official ? "exam.pass" : "exam.pass-estimated", { score, maximum });
    return line({ title: exam.title, text: `${t("minutes", { count: exam.minutes })} · ${pass}` });
  });
  return [unavailable(t("exam.unavailable")), card({ flush: true }, lines(items))];
}
