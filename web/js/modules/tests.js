import { post } from "../api.js";
import { go } from "../app.js";
import { bar, button, h, line, lines, said, tag } from "../dom.js";
import { t } from "../i18n.js";
import { attempt } from "../ui.js";
import { blocks, sum } from "./blocks.js";

export const name = "tests";

// How its attempts are told from the others.
export const kind = "practice";

const isPassed = (question) => ["passed", "changed"].includes(question);
const questionsOf = ({ questions }) => [questions.filter(isPassed).length, questions.length];

export const tally = ({ sets }) => sum(sets.map(questionsOf));

// Begins a set and goes to it.
export function start(key, set) {
  return attempt(async () => {
    const { id } = await post(`certifications/${key}/sets/${set}`);
    await go(`/attempts/${id}`);
  });
}

export function show(certification) {
  const one = (set) => {
    const [done, total] = questionsOf(set);
    const count = set.questions.filter((question) => question === "changed").length;
    const text = t("test.passed", { done, total });
    return line({
      title: said(set.title, certification.language),
      text: [set.count ? `${text} · ${t("test.drawn", { count: set.count })}` : text, bar(done, total, text)],
      side: [
        count > 0 && tag(t("test.changed", { count }), "notice"),
        button(set.open ? t("test.again") : t("test.start"), () => start(certification.key, set.id), set.open ? "" : "main"),
        set.open && h("a", { class: "button main", href: `/attempts/${set.open.id}` }, t("test.continue")),
      ],
    });
  };
  return blocks(certification, name, tally, (block) => lines(block.sets.map(one)));
}
