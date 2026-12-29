// What the author of a certification sees in the one that is in a folder of this computer.

import { post } from "./api.js";
import { button, card, h, line, lines, tag } from "./dom.js";
import { objectives } from "./exercise.js";
import { date, t } from "./i18n.js";
import { attempt, confirm } from "./ui.js";

const STATES = { passed: "good", failed: "bad", unsolved: "notice" };

const errors = ({ problems }) => problems.filter((problem) => problem["is-error"]);

// While the folder has errors, what is seen is what it had before them.
export function stopped({ key, draft }) {
  if (!draft || !errors(draft).length) return null;
  return h("p", { class: "message bad" }, t("author.stopped"), " ", h("a", { href: `/certifications/${key}` }, t("author.see")));
}

// Problems that are shown at once. Its author solves these ones first.
const SHOWN = 50;

// What the standard says of some files, and in which line.
export function problemsOf(problems) {
  const one = ({ file, line: number, text, "is-error": isError = true }) =>
    line({ title: text, text: `${file}:${number}`, side: tag(t(isError ? "author.error" : "author.warning"), isError ? "bad" : "notice") });
  const rest = problems.length - SHOWN;
  return problems.length > 0 && [lines(problems.slice(0, SHOWN).map(one)), rest > 0 && h("p", { class: "note small soft" }, t("author.more", { count: rest }))];
}

// Where its folder is, and what is wrong in it.
export function folder({ draft }) {
  if (!draft) return null;
  const { problems } = draft;
  return card(
    { title: t("author.title"), image: "settings", flush: true, size: "wide" },
    h("p", { class: "note small soft" }, t(errors(draft).length ? "author.stopped" : "author.live"), " ", h("code", {}, draft.folder)),
    problemsOf(problems),
  );
}

// Tries what solves an exercise, and says what it gave the last time.
export function trial({ draft, key }, { id, language, trial: last, problems, busy, attempt: current }) {
  if (!draft || problems.length) return null;
  const start = () => post(`certifications/${key}/exercises/${id}/test`);
  const ask = () => confirm(t("author.try"), t("author.try.question"), t("author.try"), start);
  const { tested, state, "starts-done": isDone } = last ?? {};
  return [
    card(
      { title: t("author.trial"), image: "check", side: state && tag(t(`author.${state}`), STATES[state]) },
      h("p", { class: "small soft" }, last ? t("author.tested", { date: date(tested) }) : t("author.try.help")),
      isDone && h("p", { class: "message bad" }, t("author.starts-done")),
      state === "unsolved" && h("p", { class: "message" }, t("author.unsolved.help")),
      button(t("author.try"), current && !current.finished ? ask : () => attempt(start), "", { disabled: busy }),
    ),
    last && objectives({ code: "trial", language, objectives: last.objectives }, { title: t("author.objectives") }),
  ];
}
