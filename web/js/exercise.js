// Shows an attempt of an exercise: what it asks, how it is graded and its hints.

import { clock } from "./clock.js";
import { button, card, h, lamp, lines, rich, ring, said, tag, toggle } from "./dom.js";
import { against, apart, date, has, percent, t, written } from "./i18n.js";
import { fold } from "./ui.js";
import { save } from "./writing.js";

// `title` and `side` tell it from others, when there are several. `more` goes after it.
export function statement(attempt, { title = t("exercise.statement"), side, more } = {}) {
  return card(
    { title, image: "theory", side, size: "wide" },
    attempt.introduction && h("div", { class: "message" }, rich(attempt.introduction, attempt.language)),
    rich(attempt.statement, attempt.language),
    limits(attempt),
    unrecorded(attempt),
    more,
  );
}

// Programs that cannot be used, or not in all the machines. In a mock exam, `of` is what they leave with
// nothing: a task or all of it.
export function limits(item) {
  const list = item["tool-limits"] ?? [];
  if (!list.length) return null;
  const one = ({ program, "max-machines": most, "on-breach": breach, of }) => {
    const text = most ? t("limit.most", { program, count: most }) : t("limit.none", { program });
    const cost = `limit.${most ? "more." : ""}${breach}${of && breach === "fail" ? `.${of}` : ""}`;
    return h("li", {}, text, " ", h("span", { class: "soft" }, t(cost)));
  };
  return h("ul", { class: "plain small" }, list.map(one));
}

// Machines whose programs nobody writes down, so what is asked about them does not count.
export function unrecorded({ unrecorded: names = [] }) {
  return names.length > 0 && h("p", { class: "small soft" }, t("exercise.unrecorded", { names: names.join(", "), count: names.length }));
}

// Why a machine does not know all the programs that were used in it. What has no words is a technical detail.
const cause = (name) => (has(`unrecorded.${name}`) ? t(`unrecorded.${name}`) : `${t("technical-detail")}: ${name}`);

// With `causes`, it is not known whether it was broken. Then an exam has no score, which is said with it.
export function breaches(list) {
  const one = ({ program, machines, causes, "max-machines": most, "on-breach": breach, of }) => {
    const names = machines.map((name) => name.split("/").pop()).join(", ");
    const text = t(causes ? "limit.unknown" : most ? "limit.broken" : "limit.used", { program, machines: names });
    const isExam = of === "exam";
    const cost = breach === "fail" && !(causes && isExam) && t(isExam ? "limit.failed.exam" : "limit.failed");
    return h("p", {}, [text, ...(causes ?? []).map(cause), cost].filter(Boolean).join(" "));
  };
  return h("div", { class: "message bad stack tight" }, list.map(one));
}

// What happens with the machines when it is checked. Where going back stops what is running, only those
// that have to be clean do it. In a cloud their disks are changed for others, twice.
export function treated({ reboot, clean = [], applies }, { "keeps-work": keepsWork = true, remote } = {}) {
  const names = { names: clean.join(", "), count: clean.length };
  const cleaned = () => (keepsWork ? t("exercise.clean", names) : t("exercise.clean-only", names));
  const applied = () => (keepsWork ? t("exercise.apply") : t("exercise.apply-only"));
  const texts = [clean.length ? cleaned() : applies && applied(), clean.length > 0 && !keepsWork && remote && t("exercise.clean-slow"), reboot && t("exercise.reboots")];
  return texts.filter(Boolean).map((text) => h("p", { class: "small soft" }, text));
}

export function recorded() {
  return h("p", { class: "small soft" }, t("exercise.recorded"));
}

// Of a graded attempt, or of a finished test, which has nothing to reach.
export function score({ points, maximum, graded, finished }) {
  return h(
    "div",
    { class: "row score" },
    ring(points, maximum, percent(points, maximum), Boolean(graded) && points < maximum),
    h(
      "div",
      { class: "stack tight grow" },
      h("strong", {}, `${against(points, maximum)} ${t("test.points", { count: maximum })}`),
      h("span", { class: "small soft" }, t("exercise.graded", { date: date(graded ?? finished) })),
    ),
  );
}

// The same place before it is graded, so that nothing is moved when the points arrive.
export function ungraded(help) {
  return h("div", { class: "row score" }, ring(0, 1, "–"), h("p", { class: "small soft grow" }, help));
}

// Another attempt with the values of this one.
export function repeating(text, repeat, name = t("test.repeat")) {
  return card({ title: t("test.once-more"), image: "tests" }, h("p", { class: "soft" }, text), button(name, repeat));
}

// What it asks and how it is graded, in one piece.
export const paper = (...parts) => h("section", { class: "card flush panel long" }, parts);

// `more` goes after them. In a trial of the author, `before` says if it was achieved before solving it.
// `write` is told what the learner has written in all of them each time that it changes. Without it, it
// can only be read.
export function objectives(attempt, { title = t("exercise.objectives"), more, write } = {}) {
  const fields = [];
  const answers = () => Object.fromEntries(fields.map(([id, field]) => [id, field.value]));
  // The page can be drawn again while it is being written, and its name keeps it.
  const field = ({ id, title: name }, position) => {
    const value = attempt.given?.[id] ?? "";
    const properties = { type: "text", class: "input", id: `ui:answer-${attempt.code}-${position}`, dir: "auto", autocomplete: "off", spellcheck: "false", placeholder: t("exercise.answer"), "aria-label": `${name}. ${t("exercise.answer")}` };
    const element = h("input", { ...properties, value, disabled: !write, oninput: write && (() => write(answers)) });
    fields.push([id, element]);
    return element;
  };
  const items = attempt.objectives.map((objective, position) => {
    const { result, supported } = objective;
    const tone = result ? (result.achieved ? "good" : "bad") : "";
    return h(
      "li",
      { class: "line objective" },
      result ? lamp(tone) : h("span", { class: "lamp" }, `${position + 1}`),
      h(
        "div",
        { class: "grow" },
        h("p", written(attempt.language), objective.title),
        objective.asks && (write || attempt.given) && field(objective, position),
        objective.accepted && !result?.achieved && h("p", { class: "small" }, t("question.accepted", { answers: objective.accepted.map(apart).join(" · ") })),
        objective.before && h("p", { class: "small soft" }, t("author.before")),
        result?.reasons.length > 0 && reasons(result.reasons, `reasons ${attempt.code} ${position}`),
        objective.advice && fold(`advice ${attempt.code} ${position}`, {}, t("exercise.advice"), rich(objective.advice, attempt.language)),
      ),
      result && tag(t(result.achieved ? "exercise.achieved" : "exercise.not-achieved"), tone),
      supported ? h("span", { class: "small soft" }, t("exercise.points", { count: objective.points })) : tag(t("exercise.not-checked"), "notice"),
    );
  });
  return card(
    { title, image: "check", flush: true, size: "wide" },
    h("ol", { class: "lines" }, items),
    attempt.grading === "all-or-nothing" && h("p", { class: "note small soft" }, t("exercise.all-or-nothing")),
    more,
  );
}

// Those that say everything on their own.
const ALONE = new Set(["locked", "reboot", "password-unknown", "unwritten"]);
// Those that say themselves how many seconds there were. What had been written until then can be nothing.
const LATE = new Set(["timeout-seconds", "apply-late"]);
// Those in which the machine says something of its own, which nobody has translated.
const TECHNICAL = new Set(["answer", "apply-answer"]);
// What is said of this one is why it is not known.
const UNRECORDED = "unrecorded";
// What is said of this one is what could not be there.
const FORBIDDEN = "not-used";
// Those of which it is known that they are not right, and not what there is.
const UNKNOWN = { password: "reason.other-password", "in-order": "reason.other-order" };

// Why an objective is not achieved. It can give the solution away, so it is closed at first.
function reasons(list, key) {
  const text = (property, value) => {
    if (["true", "false"].includes(value)) return t(value === "true" ? "yes" : "no");
    const known = `reason.${property}.${value}`;
    return property === "type" && has(known) ? t(known) : value;
  };
  const heading = (property, found) => {
    if (TECHNICAL.has(property)) return `${t("technical-detail")}:`;
    if (property === FORBIDDEN) return t("reason.used-this");
    return t(found.endsWith("…") ? "reason.found-start" : "reason.found");
  };
  const rows = list.map(({ property, expected, found, subject, machine, from }) => {
    const isLate = LATE.has(property);
    // Those of a cloud are called as it calls them.
    const isKnown = isLate || has(`reason.${property}`);
    const title = isKnown ? t(`reason.${property}`, isLate ? { count: Number(expected) } : {}) : t("reason.property", { name: property });
    return h(
      "div",
      { class: "stack tight reason" },
      h("p", {}, h("strong", {}, title), subject && [" · ", h("code", {}, `${subject}`)], machine && [" · ", t(from ? "reason.from" : "reason.machine", { machine, from })]),
      property === UNRECORDED && h("p", { class: "small" }, cause(found)),
      expected && !isLate && h("p", { class: "small" }, t(property === FORBIDDEN ? "reason.forbidden" : "reason.expected"), " ", h("code", {}, text(property, expected))),
      !ALONE.has(property) && property !== UNRECORDED && (found || !isLate) && h("p", { class: "small" }, heading(property, found), " ", found ? h("code", {}, text(property, found)) : t(UNKNOWN[property] ?? "reason.nothing")),
    );
  });
  return fold(key, {}, t("exercise.why"), rows);
}

// The hints seen, and the button for more.
export function helps(attempt, more) {
  if (!attempt.hints.length && !attempt.solution && !more) return null;
  const total = attempt["hints-total"];
  const help = (title, html) => h("div", { class: "stack tight" }, h("strong", {}, title), rich(html, attempt.language));
  return h(
    "div",
    { class: "stack last" },
    attempt.hints.map((hint, index) => help(t("exercise.hint", { position: index + 1, total }), hint)),
    attempt.solution && help(t("exercise.solution"), attempt.solution),
    more,
  );
}

// What has been marked in the works of each attempt. The screen can be drawn again before it is saved.
const marked = new Map();

// Written works. The application cannot grade them, so the learner compares them with a list, which is
// only there once what asks for them has ended.
export function works(attempt) {
  const { code, language, works: list = [] } = attempt;
  const checked = marked.get(code) ?? list.map((work) => new Set(work.checked ?? []));
  const mark = (work, point) => (event) => {
    if (event.target.checked) checked[work].add(point);
    else checked[work].delete(point);
    marked.set(code, checked);
    save(attempt, "review", () => ({ checked: checked.map((points) => [...points]) }));
  };
  return list.map((work, index) => {
    const isOpen = work.until && work.until > Date.now() / 1000;
    const points = (work.checklist ?? []).map((text, point) =>
      toggle({ title: rich(text, language), checked: checked[index].has(point), onchange: mark(index, point) }),
    );
    return card(
      { title: said(work.title, language), image: "theory", side: work.until && (isOpen ? clock({ deadline: work.until }) : tag(t("exam.work.over"))), size: "wide" },
      rich(work.instructions, language),
      points.length > 0 ? [h("p", { class: "small soft" }, t("exam.work.help")), lines(points)] : h("p", { class: "small soft" }, t("exam.work.later")),
    );
  });
}
