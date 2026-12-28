// A mock exam: what it asks for before beginning, the exam itself with its clock always in sight, and
// its result, with as much as the real one says.

import { get, post, remove } from "../api.js";
import { draw, go, state } from "../app.js";
import { clock, time } from "../clock.js";
import { nameOf } from "../costs.js";
import { bar, button, card, facts, h, icon, line, lines, meter, rich, ring, said, tag, toggle } from "../dom.js";
import { breaches, limits, objectives, paper, recorded, repeating, statement as task, treated, unrecorded, works } from "../exercise.js";
import { against, apart, date, lasting, number, percent, percentage, t } from "../i18n.js";
import { lastProblem, room, signature, toUse, working } from "../labs.js";
import { pointName } from "../modules/blocks.js";
import { passMark } from "../modules/exam.js";
import { control, feedback, penalty, statement } from "../questions.js";
import { attempt as run, confirm, fold, missing, quietly, source } from "../ui.js";
import { keep, saved } from "../writing.js";

const LIVE = ["exam", "labs"];

const address = ({ certification, exam }) => `certifications/${certification}/exams/${exam}`;

// Before.

export async function show({ key, exam: id }) {
  const item = await get(`certifications/${key}/exams/${id}`);
  const section = `/certifications/${key}/exam`;
  const { rules, language } = item;
  return {
    certification: key,
    section,
    trail: [[said(item.certification, language), `/certifications/${key}`], [t("module.exam"), section]],
    title: rules.title,
    language,
    text: summary(rules),
    actions: item.busy && preparing(item),
    live: LIVE,
    notice: !item.busy && lastProblem(item),
    content: [
      card(
        { title: t(rules.instructions ? "exam.instructions" : "exam.parts"), image: "exam", size: "grows" },
        rules.instructions && rich(rules.instructions, language),
        facts(item.sections.map((part) => [said(part.title, language), about(part)])),
        item.records && recorded(),
      ),
      material(rules, language),
      card(
        { title: t("exam.rules"), image: "about", size: "wide" },
        facts(conditions({ ...rules, internet: offline(item) }), "twice"),
        limits(rules),
        unrecorded(item),
        item.floats && h("p", { class: "small soft" }, t("exam.floating")),
      ),
    ],
    side: [begin(item, key), past(item)],
  };
}

// The whole computer is only left without internet if the learner accepts it when they begin.
function offline({ rules, "can-cut": canCut }) {
  const { internet, machines } = rules;
  if (internet !== "computer-offline") return internet;
  if (canCut) return machines ? "choice" : "choice.alone";
  return machines ? "lab-offline" : "not-cut";
}

// What a part has, and what it asks for.
function about({ items, most, minutes, minimum, "break-minutes": rest }) {
  return [
    most > items ? t("exam.items.between", { least: items, most }) : t("exam.items", { count: items }),
    minutes && lasting(minutes),
    minimum && t("exam.part.minimum", { minimum: number(minimum, 10) }),
    rest && t("exam.part.break", { time: lasting(rest) }),
  ]
    .filter(Boolean)
    .join(" · ");
}

const summary = (rules) => `${lasting(rules["duration-minutes"])} · ${passMark(rules.pass)}`;

// Once it begins to open its first exercise, there is nothing to cancel.
function preparing(item) {
  return working(item, item.stage?.name !== "restore");
}

function conditions(rules) {
  const most = rules["max-restores"];
  const { machines } = rules;
  return [
    [t("exam.navigation"), t(`exam.navigation.${rules.navigation}`)],
    [t("exam.internet"), t(`exam.internet.${rules.internet}`)],
    [t("exam.feedback"), t(`exam.feedback.${rules.feedback}`)],
    rules.pass.minimum !== 0 && [t("exam.scale"), t("exam.scale.range", rules.pass)],
    rules.penalty != null && [t("exam.penalty"), rules.penalty ? penalty(rules) : t("exam.penalty.no")],
    [t("exam.pause"), t(rules.pausable ? "exam.pause.yes" : "exam.pause.no")],
    machines && rules["shared-machines"] && [t("exam.shared"), t("exam.shared.yes")],
    machines && rules.reboot && [t("exam.reboot"), t("exam.reboot.yes")],
    machines && most != null && [t("exam.restores"), t("exam.restores.most", { count: most })],
    rules.sources.length > 0 && [t("about.sources"), rules.sources.map(source)],
  ];
}

function begin(item, key) {
  const { needs, problems, busy, open, own } = item;
  const box = { title: t("exam.begin"), image: "exam" };
  if (problems.length) {
    return card(box, h("p", {}, t("exam.unsupported")), missing(problems));
  }
  if (open && !own) {
    return card(box, h("p", {}, t("error.exam-open")), h("a", { class: "button main", href: `/attempts/${open}` }, t("exam.go-on")));
  }
  if (open) return card({ ...box, side: busy ? tag(t("activity.state.running"), "", "running") : tag(t("exam.ready"), "good") }, ready(item));
  const wanted = state.settings.environment;
  const isElsewhere = needs && wanted && !needs.environments.includes(wanted);
  const prepare = () =>
    run(async () => {
      await post(`certifications/${key}/exams/${item.id}`, {});
      await draw();
    });
  return card(
    box,
    h("p", { class: "soft" }, t(needs ? "exam.prepare.labs" : "exam.prepare.help")),
    needs &&
      facts([
        [t("connections.where"), needs.environments.map((name) => (name ? nameOf(name) : t("connections.here"))).join(", ")],
        ...room(needs),
      ]),
    isElsewhere && h("p", { class: "message" }, t("exam.elsewhere", { name: nameOf(wanted) })),
    button(t("exam.prepare"), prepare, "main big", { disabled: busy }),
  );
}

// Everything is made. The clock begins when the learner says so.
function ready({ open, rules, busy, "can-cut": canCut }) {
  const asks = rules.internet === "computer-offline";
  const without = t(rules.machines ? "exam.cut.machines" : "exam.cut.nothing");
  const whole = toggle({ id: "whole-computer", "data-kept": "", title: t("exam.cut"), text: `${t("exam.cut.help")} ${without}` });
  const cuts = () => asks && canCut && whole.control.checked;
  const extras = [0, 25, 50, 100].map((extra) => h("option", { value: `${extra}` }, extra ? t("exam.extra.more", { extra }) : t("exam.extra.none")));
  const extra = h("select", { id: "extra-time", "data-kept": "" }, extras);
  const begin = async () => {
    await post(`attempts/${open}/start`, { "whole-computer": cuts(), extra: Number(extra.value) });
    await go(`/attempts/${open}`);
  };
  // Windows may not ask anything, depending on its settings.
  const start = () =>
    cuts() ? confirm(t("exam.cut"), t("exam.cut.question"), t("exam.cut.start"), begin, "danger") : run(begin);
  const discard = () =>
    confirm(t("exam.discard"), t("exam.discard.question"), t("exam.discard"), async () => {
      await remove(`attempts/${open}`);
      await draw();
    }, "danger");
  return [
    h("p", {}, t("exam.ready.help", { time: lasting(rules["duration-minutes"]) })),
    asks &&
      (canCut
        ? h("div", { class: "lines" }, whole)
        : h("p", { class: "message" }, t(rules.machines ? "exam.cut.impossible" : "exam.cut.impossible.alone"))),
    lines([line({ title: h("label", { for: "extra-time" }, t("exam.extra")), text: t("exam.extra.help"), side: extra })]),
    button(t("exam.start"), start, "main big", { disabled: busy }),
    button(t("exam.discard"), discard, "", { disabled: busy }),
  ];
}

function past({ attempts }) {
  if (!attempts.length) return null;
  const one = ({ id, finished, points, maximum, mark, passed }) =>
    line({
      href: `/attempts/${id}`,
      title: date(finished),
      side: points === null ? tag(t("exam.handed")) : tag(t("progress.score", { points: against(points, mark), maximum }), passed ? "good" : "bad"),
    });
  return card({ title: t("exam.past"), image: "progress", flush: true }, lines(attempts.map(one)));
}

function material(rules, language) {
  const list = rules["allowed-material"];
  if (!list.length) return null;
  const one = ({ kind, title, url, html }) => {
    const link = url && h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, url);
    if (html) return fold(`material ${title}`, {}, said(title, language), rich(html, language));
    return h("div", { class: "stack tight" }, h("span", { class: "name" }, said(title, language)), link ?? h("span", { class: "small soft" }, t(`exam.material.${kind}`)));
  };
  return card({ title: t("exam.material"), image: "theory", size: "grows" }, list.map(one));
}

// An attempt, in any of its moments.

export function of(attempt) {
  const { phase, certification, exam } = attempt;
  if (["preparing", "ready"].includes(phase)) return show({ key: certification, exam });
  const section = `/certifications/${certification}/exam`;
  const views = { running, paused, resting, grading, done };
  // Only with them there is something that takes time, and it is told at the same height as this text.
  const hasLabs = attempt.items?.some(({ kind }) => kind === "exercise");
  const { language, item, result } = attempt;
  for (const own of [item, ...(result?.items ?? [])]) if (own) own.language = language;
  return {
    certification,
    section,
    trail: [[t("module.exam"), section]],
    title: attempt.title,
    language,
    text: attempt.finished ? `${date(attempt.handed)} · ${t("version", { version: attempt.version })}` : hasLabs && summary(attempt.rules),
    actions: attempt.busy && working(attempt, false),
    live: LIVE,
    ...views[phase](attempt),
  };
}

// The last answer written. The page can be drawn again before it is saved.
let last = {};

function write(attempt, answer) {
  const { id, code, position } = attempt;
  last = { code, position, answer };
  keep(`attempts/${id}/answers`, () => ({ position, answer: answer.value() }));
}

// How each place is, for those who cannot see its colour.
function spoken(item, index, total) {
  const name = item.title ?? t("question.position", { position: index + 1, total });
  const known = item.answered ? t("exam.answered") : item.visited ? t("exam.visited") : t("exam.not-visited");
  return [name, known, item.marked && t("exam.marked")].filter(Boolean).join(". ");
}

// Draws again only the place of an answer. Everything would take the learner away from what they are
// writing.
function place(attempt, answer) {
  const isAnswered = !isBlank(answer);
  attempt.items[attempt.position].answered = isAnswered;
  const dot = document.querySelector(".dots [aria-current]");
  dot?.classList.toggle("good", isAnswered);
  dot?.classList.toggle("notice", !isAnswered);
  dot?.setAttribute("aria-label", spoken(attempt.items[attempt.position], attempt.position, attempt.total));
}

function running(attempt) {
  const { id, position, total, item, lab, rules, busy } = attempt;
  const act = (path, body) => async () => {
    await saved();
    await post(`attempts/${id}/${path}`, body);
    await draw({ moved: path === "visit" });
  };
  const { section } = attempt;
  // What is left without answering or to look at again, in what is about to end.
  const pending = (items) => {
    const blank = items.filter((other) => other.asks && !other.answered).length;
    const marked = items.filter((other) => other.marked).length;
    return [blank > 0 && t("exam.finish.blank", { count: blank }), marked > 0 && t("exam.finish.marked", { count: marked })];
  };
  const ask = (action, question, items, work) => async () => {
    await saved();
    confirm(action, [question, ...pending(items)].filter(Boolean).join(" "), action, work);
  };
  const cross = ask(t("exam.part.end"), t("exam.part.end.question"), attempt.items.filter((other) => !other.apart), act("visit", { position: section.next }));
  const visit = (to) => (attempt.items[to]?.apart ? cross : () => run(act("visit", { position: to })));
  const free = rules.navigation !== "forward-only";
  const isLast = position === total - 1;
  const finish = ask(t("exam.finish"), t("exam.finish.question"), attempt.items, act("finish"));
  const isMarked = attempt.items[position].marked;
  const endsPart = section.next === position + 1;
  const isTask = item.kind === "exercise";
  const isOpen = isTask && lab && attempt.task === item.id;
  const ways = [
    free && attempt.items[position - 1]?.open && button(t("exam.previous"), visit(position - 1), "", { disabled: busy }),
    !isLast && button(t(endsPart ? "exam.part.end" : "question.next"), visit(position + 1), "main", { disabled: busy }),
    free && button(t(isMarked ? "exam.unmark" : "exam.mark"), () => run(act("marks", { position, marked: !isMarked })), "", { id: "mark", disabled: attempt.held }),
    isOpen && restore(attempt, act),
  ].filter(Boolean);
  const steps = ways.length > 0 && h("div", { class: "row last" }, ways);
  // Its lab could not be opened.
  const isLost = isTask && !busy && attempt.task !== item.id;
  return {
    watch: lab && {
      value: signature([lab]),
      read: async () => signature((await get("labs")).labs.filter((other) => other.id === lab.id)),
    },
    notice: [!busy && lastProblem(attempt), !busy && leaving(attempt.problem, act), isLost && h("div", {}, button(t("exam.open-again"), visit(position), "main"))],
    content: (attempt.held ? waiting : isTask ? inExercise : inQuestion)(attempt, steps),
    side: [
      card(
        { title: t(section.timed ? "exam.time.part" : "exam.time"), image: "exam", side: rules.pausable && button(t("exam.pause.now"), () => run(act("pause")), "small", { disabled: busy }) },
        clock(attempt),
        internet(attempt),
        places(attempt, !busy, visit),
        button(t("exam.finish"), finish, isLast ? "main" : ""),
      ),
      isOpen && toUse(lab),
      material(rules, attempt.language),
      (limits(rules) || !(isOpen || material(rules))) && card({ title: t("exam.rules"), image: "about" }, facts(conditions(rules)), limits(rules)),
    ],
  };
}

// A machine with a password of the learner cannot be graded. They can still take it away, or go on.
function leaving(problem, act) {
  if (problem?.error !== "locked" || problem.facts?.position == null) return null;
  const { position } = problem.facts;
  return h("div", { class: "message notice stack tight" }, h("p", {}, t("exam.locked.help")), h("div", {}, button(t("exam.locked.go"), () => run(act("visit", { position, insists: true })))));
}

function internet({ id, cut, rules }) {
  if (rules.internet === "allowed") return null;
  if (!cut.accepted || cut.on) return facts([[t("exam.internet"), t(`exam.internet.${rules.internet}`)]]);
  const again = () =>
    run(async () => {
      await post(`attempts/${id}/cut`);
      await draw();
    });
  return h("div", { class: "message notice stack tight" }, t("exam.cut.lost"), h("div", {}, button(t("exam.cut.again"), again, "small")));
}

function places({ items, position, total, rules }, canGo, visit) {
  const forward = rules.navigation === "forward-only";
  const seen = items.filter((item) => item.visited).length;
  const one = (item, index) => {
    return h(
      "button",
      {
        type: "button",
        class: `${item.answered ? "good" : item.visited ? "notice" : ""} ${item.marked ? "marked" : ""}`,
        title: item.title ?? t("question.position", { position: index + 1, total }),
        "aria-label": spoken(item, index, total),
        "aria-current": index === position ? "step" : null,
        disabled: !canGo || !item.open || (forward && index !== position),
        onclick: visit(index),
      },
      `${index + 1}`,
    );
  };
  const label = t("progress.of", { done: seen, total });
  return h("div", { class: "stack" }, bar(seen, total, label), h("nav", { class: "dots", "aria-label": t("exam.parts") }, items.map(one)));
}

const isBlank = (value) => value === null || value === "" || (typeof value === "object" && Object.values(value).every(isBlank));

function inQuestion(attempt, steps) {
  const { item, position, total } = attempt;
  if (last.code === attempt.code && last.position === position) {
    item.given = last.answer.value();
    attempt.items[position].answered = !isBlank(item.given);
  }
  const answer = control(item);
  const oninput = () => {
    write(attempt, answer);
    place(attempt, answer.value());
  };
  return h(
    "form",
    { class: "long", onsubmit: (event) => event.preventDefault(), oninput },
    card(
      { title: t("question.position", { position: position + 1, total }), image: "tests", side: said(item.section, item.language) },
      item.introduction && h("div", { class: "message" }, rich(item.introduction, item.language)),
      statement(item),
      answer.element,
      steps,
    ),
  );
}

// The clock is stopped, so there is nothing to read yet.
function waiting({ item }, steps) {
  return card({ title: said(item.title, item.language), image: "theory", side: said(item.section, item.language), size: "wide" }, h("p", { class: "soft" }, t("exam.waiting")), steps);
}

function inExercise(attempt, steps) {
  const { item, position, total } = attempt;
  const oninput = (value) => {
    write(attempt, { value });
    place(attempt, value());
  };
  const end = [...treated(item), steps].filter(Boolean);
  return paper(
    task(item, { title: said(item.title, item.language), side: `${apart(item.section)} · ${t("progress.of", { done: position + 1, total })}` }),
    objectives({ ...item, id: `${attempt.id}-${position}` }, { more: end.length > 0 && h("div", { class: "note stack last" }, end), write: oninput }),
  );
}

// Only some exams limit how many times.
function restore({ restores, rules, busy }, act) {
  const most = rules["max-restores"];
  const left = most == null ? null : most - restores;
  if (left === 0) return null;
  const back = () => confirm(t("exam.restore"), t(rules["shared-machines"] ? "exam.restore.shared" : "exam.restore.question"), t("exam.restore"), act("restore"));
  return h(
    "div",
    { class: "row grow away" },
    left !== null && h("span", { class: "small soft" }, t("exam.restores.left", { count: left })),
    button(t("exam.restore"), back, "", { disabled: busy }),
  );
}

// In a break, the time that is seen is what was left of it.
function paused(attempt) {
  const { id, left, rest, rules, busy } = attempt;
  const act = (path) => async () => {
    await post(`attempts/${id}/${path}`);
    await draw();
  };
  const finish = () => confirm(t("exam.finish"), t("exam.finish.question"), t("exam.finish"), act("finish"));
  return {
    notice: !busy && lastProblem(attempt),
    content: card(
      { title: [rest != null && t("exam.resting"), t("exam.paused")].filter(Boolean).join(" · "), image: "exam" },
      h("span", { class: "clock" }, time(rest ?? left)),
      h("p", { class: "soft" }, t(rules.machines ? "exam.paused.machines" : "exam.paused.help")),
      button(t("exam.resume"), () => run(act("resume")), "main", { disabled: busy }),
      button(t("exam.finish"), finish, "", { disabled: busy }),
    ),
  };
}

// Between two parts. The next one begins by itself when the rest ends.
function resting(attempt) {
  const { id, rested, next, rules, busy } = attempt;
  const act = (path, moved) => () =>
    run(async () => {
      await post(`attempts/${id}/${path}`);
      await draw({ moved });
    });
  return {
    notice: !busy && lastProblem(attempt),
    content: card(
      { title: t("exam.resting"), image: "exam" },
      clock({ deadline: rested }),
      h("p", { class: "soft" }, t("exam.resting.help", { next })),
      button(t("exam.resting.go-on"), act("go-on", true), "main", { disabled: busy }),
      rules.pausable && button(t("exam.pause.now"), act("pause"), "", { disabled: busy }),
    ),
  };
}

function grading(attempt) {
  const again = () =>
    run(async () => {
      await post(`attempts/${attempt.id}/finish`);
      await draw();
    });
  // It can be impossible forever, such as without its machines.
  const hasFailed = !attempt.busy && lastProblem(attempt);
  const giveUp = () =>
    confirm(t("exam.give-up"), t("exam.give-up.question"), t("exam.give-up"), async () => {
      await post(`attempts/${attempt.id}/give-up`);
      await draw({ moved: true });
    });
  return {
    notice: hasFailed,
    content: card(
      { title: t("exam.handed"), image: "exam" },
      h("p", {}, t("exam.grading")),
      h("div", { class: "buttons" }, button(t("exam.grade-again"), again, "main", { disabled: attempt.busy }), hasFailed && button(t("exam.give-up"), giveUp)),
    ),
  };
}

// After.

function done(attempt) {
  const { rules, result, language } = attempt;
  const again = () =>
    run(async () => {
      await post(address(attempt), { attempt: attempt.id });
      await go(`/${address(attempt)}`);
    });
  const { items = [], blocks = [], sections = [], syllabus = [] } = result;
  const asked = card({ title: t("exam.rules"), image: "about", size: "wide" }, facts([...conditions(rules), attempt.extra > 0 && [t("exam.extra"), t("exam.extra.more", { extra: attempt.extra })]], "twice"));
  const parts = ({ title, share, minimum }) => meter(said(title, language), t("exam.section.score", { share: percent(share, 1, minimum), minimum: percentage(minimum) }), share, 1);
  const byMinimum = sections.length > 0 && card({ title: t("exam.sections"), image: "progress", size: "wide" }, sections.map(parts));
  const corrections = [...works({ id: attempt.id, language, works: result.works }), ...items.map((item, index) => corrected(item, index, items, attempt))];
  const byParts = blocks.length > 0 && card({ title: t("progress.blocks"), image: "progress", size: "wide" }, blocks.map(({ title, share }) => meter(said(title, language), percent(share, 1), share, 1)));
  const byPoints = syllabus.length > 0 && card({ title: t("syllabus"), image: "points", size: "wide" }, syllabus.map(({ share, ...point }) => meter(pointName(point), percent(share, 1), share, 1)));
  const isLong = corrections.length > 1;
  return {
    notice: [result.breaches.length > 0 && breaches(result.breaches), result.locked.map(({ title, machines }) => h("p", { class: "message notice" }, machines.length > 0 ? t("exam.locked.machines", { title, machines: machines.join(", ") }) : t("exam.locked", { title })))],
    content: isLong ? h("div", { class: "stack long" }, corrections) : [corrections, byMinimum, byParts, byPoints, asked],
    side: [
      card(
        { title: t("progress.result"), image: "exam", side: result.score !== undefined && tag(t(result.passed ? "exam.passed" : "exam.failed"), result.passed ? "good" : "bad") },
        result.score === undefined ? h("p", {}, t(result.partial ? "exam.partial" : "exam.no-score")) : score(rules.pass, result.score, result.passed),
        result.below?.map(({ title, minimum }) => h("p", { class: "message" }, t("exam.below", { title, minimum: percentage(minimum) }))),
        h("a", { class: "button main", href: `/${address(attempt)}` }, t("exam.another")),
      ),
      repeating(t("exam.repeat.help"), again),
      isLong && [byMinimum, byParts, byPoints],
    ],
  };
}

// The scale does not always begin at zero, and then nothing right is not zero either.
function score(pass, value, passed) {
  const { minimum, maximum } = pass;
  const points = against(value, pass.score);
  return h(
    "div",
    { class: "row score" },
    ring(value - minimum, maximum - minimum, points, !passed),
    h(
      "div",
      { class: "stack tight grow" },
      h("strong", {}, t("progress.score", { points, maximum })),
      h("span", { class: "small soft" }, passMark(pass)),
      minimum !== 0 && h("span", { class: "small soft" }, t("exam.scale.range", pass)),
    ),
  );
}

function corrected(item, index, items, attempt) {
  const total = items.length;
  // Several questions in a row can share it.
  const isFirst = item.introduction && item.introduction !== items[index - 1]?.introduction;
  if (item.kind !== "exercise") {
    return card(
      { title: t("question.position", { position: index + 1, total }), image: "tests", side: said(item.section, item.language), size: "wide" },
      isFirst && h("div", { class: "message" }, rich(item.introduction, item.language)),
      statement(item),
      control(item).element,
      feedback(item),
    );
  }
  const { points, maximum } = item;
  const worth = item.ungraded ? t("exam.ungraded") : maximum ? t("question.points", { points: against(points, maximum), maximum }) : t("question.no-points");
  return fold(
    `corrected ${attempt.id} ${index}`,
    { class: "card flush wide", open: points < maximum },
    [icon("practice"), h("h2", {}, said(item.title, item.language)), h("div", { class: "row end" }, tag(worth, item.ungraded ? "notice" : points >= maximum ? "good" : "bad"))],
    h(
      "div",
      { class: "inside stack" },
      item.blank && h("p", { class: "message" }, t("exam.blank")),
      item.breaches?.length > 0 && breaches(item.breaches),
      task(item),
      objectives({ ...item, id: `${attempt.id} ${index}` }),
      item.solution && fold(`solution ${attempt.id} ${index}`, {}, t("exercise.solution"), rich(item.solution, item.language)),
    ),
  );
}
