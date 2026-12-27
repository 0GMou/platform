// An exercise: what it asks at one side, and its grading and its machines always in sight at the other.

import { get, post } from "../api.js";
import { draw, go } from "../app.js";
import { stopped, trial } from "../author.js";
import { deleted, nameOf, needsPrice, price } from "../costs.js";
import { button, card, facts, h, line, lines, tag } from "../dom.js";
import { bytes, t } from "../i18n.js";
import { breaches, helps, objectives, paper, recorded, score, statement, treated, ungraded, works } from "../exercise.js";
import { lastProblem, signature, toUse, working } from "../labs.js";
import { overview } from "../modules/blocks.js";
import * as practice from "../modules/practice.js";
import { attempt as run, confirm } from "../ui.js";
import { keep, saved } from "../writing.js";
import { attemptsOf, lastAttempts } from "./progress.js";

export async function show({ key, exercise: id }) {
  const [found, certification] = await Promise.all([get(`certifications/${key}/exercises/${id}`), get(`certifications/${key}`)]);
  const item = asSeen(found, `${key} ${id}`);
  const { lab, attempt } = item;
  const section = `/certifications/${key}/practice`;
  const start = () => post(`certifications/${key}/exercises/${id}`, {});
  const accept = () => run(() => post(`certifications/${key}/exercises/${id}`, { "accepts-cost": true, attempt: item.problem.facts.attempt }));
  const cost = needsPrice(item) && card({ title: t("cost.title"), image: "notice", size: "grows" }, price(item, accept));
  return {
    certification: key,
    section,
    trail: [[item.certification, `/certifications/${key}`], [t("module.practice"), section]],
    title: item.title,
    text: item.scenario,
    marks: item.minutes && tag(t("minutes", { count: item.minutes })),
    actions: item.busy && working(item),
    notice: (cost ? attempt && cost : !item.busy && lastProblem(item)) || stopped(certification),
    live: certification.draft ? ["labs", "library"] : ["labs"],
    watch: lab && {
      value: signature([lab]),
      read: async () => signature((await get("labs")).labs.filter((other) => other.id === lab.id)),
    },
    ...(attempt ? doing(item, key, start, certification) : await before(item, key, start, certification, cost)),
  };
}

// The exercise that was seen last, if it had an attempt.
let last = {};

// Whether another practice is being made. What there was is not of it.
let isAnother = false;
export const expectAnother = () => (isAnother = true);

// While it starts again there is no attempt. The one that was seen stays until the new one arrives.
function asSeen(item, address) {
  isAnother &&= item.busy;
  if (isAnother) return { ...item, attempt: null, lab: null, next: null, practice: null, plan: null };
  const isAgain = item.busy && !item.attempt && last.address === address;
  if (!isAgain) last = item.attempt ? { address, item } : {};
  const { attempt, lab, next, practice: drawn } = last.item ?? {};
  return isAgain ? { ...item, attempt, lab: item.lab ?? lab, next, practice: item.practice ?? drawn } : item;
}

// Without a lab there are no values yet, so the statement cannot be shown.
async function before(item, key, start, certification, cost) {
  if (item.problems.length) {
    const reasons = item.problems.map((reason) => h("li", {}, t(`unsupported.${reason}`)));
    return { content: h("div", { class: "card message notice stack tight long" }, h("strong", {}, t("unsupported")), h("ul", { class: "plain" }, reasons), item.problems.includes("own-image") && h("a", { class: "button main", href: "/systems" }, t("own.choose")), item.problems.includes("learner-data") && h("a", { class: "button main", href: "/connections" }, t("data.write"))) };
  }
  const { needs, plan, lab } = item;
  const amount = (name) => bytes(needs[name] * 1024 * 1024);
  const costs = [
    item.environment && [t("connections.where"), h("a", { href: "/connections" }, nameOf(item.environment))],
    item.account && item.account !== item.environment && [t("account"), h("a", { href: "/connections" }, nameOf(item.account))],
    needs["memory-mib"] > 0 && [t("lab.memory"), t("exercise.at-least", { amount: amount("memory-mib") })],
    needs["disk-mib"] > 0 && [t("lab.disk"), t("exercise.up-to", { amount: amount("disk-mib") })],
    needs["download-mib"] > 0 && [t("install.download"), t("exercise.once", { amount: amount("download-mib") })],
  ];
  const warnings = [
    plan?.apply.length > 0 && t("exercise.applies", { names: plan.apply.join(", ") }),
    plan?.abandons && t("exercise.abandons", { name: plan.abandons }),
    plan?.again && t("exercise.starts-over"),
    plan?.leaves && t("practice.leaves"),
  ].filter(Boolean);
  const loses = plan?.abandons || plan?.again;
  const ask = () => confirm(t("exercise.start"), lab?.space ? deleted(lab, warnings.join(" ")) : warnings.join(" "), t("exercise.start"), start);
  const attempts = (await attemptsOf(certification.key)).filter(({ exercise }) => exercise === item.id);
  const block = certification.blocks.find(({ exercises }) => exercises.some((other) => other.id === item.id));
  return {
    content: [
      cost || card(
        { title: t("lab.title"), image: "labs" },
        h("p", {}, t(lab?.complete ? "exercise.uses-lab" : "exercise.makes-lab")),
        !lab?.complete && facts(costs),
        warnings.map((text) => h("p", { class: "message" }, text)),
        button(t("exercise.start"), loses ? ask : () => run(start), "main", { disabled: item.busy }),
      ),
      trial(certification, item),
      course(item, key),
      card({ title: block.title, image: "practice", flush: true, size: "grows" }, practice.exercisesOf(certification, block.exercises, item.id)),
      overview(certification, practice, []),
      lastAttempts(attempts, "grows"),
    ],
  };
}

function doing(item, key, start, certification) {
  const { attempt, lab } = item;
  const write = (answer) => keep(`attempts/${attempt.id}/answers`, () => ({ answer: answer() }));
  return {
    content: paper(statement(attempt, { more: helps(attempt, hint(attempt, item.busy)) }), objectives(attempt, { more: notes(attempt), write: !attempt.finished && write }), works(attempt)),
    side: [own(item, key, start), course(item, key), toUse(lab), trial(certification, item)],
  };
}

const COURSE = { passed: ["exercise.state.passed", "good"], solved: ["practice.state.solved", ""], current: ["activity.state.running", "notice"], new: ["exercise.state.new", ""] };

// The practice of which it is part, with another one and this one again.
function course({ id, practice: drawn, attempt, busy }, key) {
  if (!drawn) return null;
  const { scenario, exercises } = drawn;
  const isOver = exercises.every(({ state }) => state === "passed" || state === "solved");
  const one = (exercise, index) => {
    const [text, tone] = COURSE[exercise.state];
    const element = line({ href: `/certifications/${key}/exercises/${exercise.id}`, image: h("span", { class: "lamp" }, `${index + 1}`), title: exercise.title, side: tag(t(text), tone) });
    if (exercise.id === id) element.setAttribute("aria-current", "page");
    return element;
  };
  return card(
    { title: t("practice.this"), image: "practice", flush: true },
    lines(exercises.map(one)),
    h(
      "div",
      { class: "note row" },
      button(t("practice.another"), () => practice.start(key, scenario, !isOver), isOver ? "main" : "", { disabled: busy }),
      attempt && button(t("practice.repeat"), () => practice.repeat(key, attempt), "", { disabled: busy }),
    ),
  );
}

// How the attempt goes, and what can be done with it.
function own({ attempt, lab, next, busy }, key, start) {
  const extra = { disabled: busy };
  const grade = () =>
    run(async () => {
      await saved();
      await post(`labs/${lab.id}/grade`);
    });
  const loses = t("exercise.restart.question");
  const again = () => confirm(t("exercise.restart"), lab.space ? deleted(lab, loses) : loses, t("exercise.restart"), start);
  // The lab goes on as it is, so the next one starts at once.
  const open = () =>
    run(async () => {
      await post(`certifications/${key}/exercises/${next.id}`, {});
      go(`/certifications/${key}/exercises/${next.id}`);
    });
  const { finished, graded, points, maximum } = attempt;
  // It is also over when it is left to start again.
  const isPassed = finished && maximum > 0 && points >= maximum;
  return card(
    { title: t("exercise.attempt"), image: "practice", side: isPassed ? tag(t("exercise.state.passed"), "good") : tag(t("activity.state.running")) },
    graded ? score(attempt) : ungraded(t(helpOf(lab))),
    attempt.breaches?.length > 0 && breaches(attempt.breaches),
    !finished && button(t("exercise.check"), grade, "main", extra),
    next && isPassed && button(t("exercise.next", { name: next.title }), open, "main", extra),
    button(t("exercise.restart"), again, "", extra),
  );
}

function helpOf({ space, machines }) {
  if (space && machines.length) return "exercise.help.both";
  return space ? "exercise.help.account" : "exercise.help";
}

function notes(attempt) {
  const parts = [attempt.records && recorded(), ...(attempt.finished ? [] : treated(attempt))].filter(Boolean);
  return parts.length > 0 && h("div", { class: "note stack last" }, parts);
}

function hint(attempt, disabled) {
  const seen = attempt.hints.length;
  const total = attempt["hints-total"];
  const left = seen < total ? "exercise.hint.show" : attempt["has-solution"] && !attempt.solution && "exercise.solution.show";
  if (!left) return null;
  const more = () =>
    run(async () => {
      await post(`attempts/${attempt.id}/hint`);
      await draw();
    });
  return h("div", {}, button(t(left), more, "", { disabled }));
}
