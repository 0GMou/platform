// A mock exam: what it asks for before beginning, the exam itself with its clock always in sight, and
// its result, with as much as the real one says.

import { get, post, remove } from "../api.js";
import { draw, go } from "../app.js";
import { clock, time } from "../clock.js";
import { bar, button, card, facts, h, icon, line, lines, meter, rich, ring, tag, toggle } from "../dom.js";
import { breaches, limits, objectives, paper, recorded, repeating, statement as task } from "../exercise.js";
import { bytes, date, number, percent, t } from "../i18n.js";
import { lastProblem, signature, toUse, working } from "../labs.js";
import { passMark } from "../modules/exam.js";
import { control, feedback, statement } from "../questions.js";
import { attempt as run, confirm, fold, quietly } from "../ui.js";

const LIVE = ["exam", "labs"];

const address = ({ certification, exam }) => `certifications/${certification}/exams/${exam}`;

// Before.

export async function show({ key, exam: id }) {
  const item = await get(`certifications/${key}/exams/${id}`);
  const section = `/certifications/${key}/exam`;
  const { rules } = item;
  return {
    certification: key,
    section,
    trail: [[item.certification, `/certifications/${key}`], [t("module.exam"), section]],
    title: rules.title,
    text: about(rules),
    actions: item.busy && preparing(item),
    live: LIVE,
    notice: !item.busy && lastProblem(item),
    content: [
      card(
        { title: t(rules.instructions ? "exam.instructions" : "exam.parts"), image: "exam", size: "grows" },
        rules.instructions && rich(rules.instructions),
        facts(item.sections.map(({ title, items }) => [title, t("exam.items", { count: items })])),
        item.records && recorded(),
      ),
      material(rules),
      card(
        { title: t("exam.rules"), image: "about", size: "wide" },
        facts(conditions(rules), "twice"),
        limits(rules),
        item.floats && h("p", { class: "small soft" }, t("exam.floating")),
      ),
    ],
    side: [begin(item, key), past(item)],
  };
}

const about = (rules) => `${t("minutes", { count: rules["duration-minutes"] })} · ${passMark(rules.pass)}`;

// Once it begins to open its first exercise, there is nothing to cancel.
function preparing(item) {
  return working(item, item.stage?.name !== "restore");
}

function conditions(rules) {
  const most = rules["max-restores"];
  const yes = (name) => rules[name] && t("yes");
  return [
    [t("exam.navigation"), t(`exam.navigation.${rules.navigation}`)],
    [t("exam.internet"), t(`exam.internet.${rules.internet}`)],
    [t("exam.feedback"), t(`exam.feedback.${rules.feedback}`)],
    [t("exam.pause"), t(rules.pausable ? "exam.pause.yes" : "exam.pause.no")],
    yes("shared-machines") && [t("exam.shared"), t("exam.shared.yes")],
    yes("reboot") && [t("exam.reboot"), t("exam.reboot.yes")],
    most != null && [t("exam.restores"), t("exam.restores.most", { count: most })],
  ];
}

function begin(item, key) {
  const { needs, problems, busy, open, own } = item;
  const box = { title: t("exam.begin"), image: "exam" };
  if (problems.length) {
    const reasons = problems.map((reason) => h("li", {}, t(`unsupported.${reason}`)));
    return card(box, h("p", {}, t("exam.unsupported")), h("ul", { class: "plain" }, reasons));
  }
  if (open && !own) {
    return card(box, h("p", {}, t("error.exam-open")), h("a", { class: "button main", href: `/attempts/${open}` }, t("exam.go-on")));
  }
  if (open) return card({ ...box, side: tag(t("exam.ready"), "good") }, ready(item));
  const amount = (name) => bytes(needs[name] * 1024 * 1024);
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
        [t("lab.memory"), t("exercise.at-least", { amount: amount("memory-mib") })],
        [t("lab.disk"), t("exercise.up-to", { amount: amount("disk-mib") })],
        needs["download-mib"] > 0 && [t("install.download"), t("exercise.once", { amount: amount("download-mib") })],
      ]),
    button(t("exam.prepare"), prepare, "main big", { disabled: busy }),
  );
}

// Everything is made. The clock begins when the learner says so.
function ready({ open, rules, busy, "can-cut": canCut }) {
  const asks = rules.internet === "computer-offline";
  const whole = toggle({ id: "whole-computer", title: t("exam.cut"), text: t("exam.cut.help") });
  const cuts = () => asks && canCut && whole.control.checked;
  const begin = async () => {
    await post(`attempts/${open}/start`, { "whole-computer": cuts() });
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
    h("p", {}, t("exam.ready.help", { count: rules["duration-minutes"] })),
    asks &&
      (canCut
        ? h("div", { class: "lines" }, whole)
        : h("p", { class: "message" }, t("exam.cut.impossible"))),
    button(t("exam.start"), start, "main big", { disabled: busy }),
    button(t("exam.discard"), discard, "", { disabled: busy }),
  ];
}

function past({ attempts }) {
  if (!attempts.length) return null;
  const one = ({ id, finished, points, maximum, passed }) =>
    line({
      href: `/attempts/${id}`,
      title: date(finished),
      side: points === null ? tag(t("exam.handed")) : tag(t("progress.score", { points: number(points), maximum: number(maximum) }), passed ? "good" : "bad"),
    });
  return card({ title: t("exam.past"), image: "progress", flush: true }, lines(attempts.map(one)));
}

function material(rules) {
  const list = rules["allowed-material"];
  if (!list.length) return null;
  const one = ({ kind, title, url, html }) => {
    const link = url && h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, url);
    if (html) return fold(`material ${title}`, {}, title, rich(html));
    return h("div", { class: "stack tight" }, h("span", { class: "name" }, title), link ?? h("span", { class: "small soft" }, t(`exam.material.${kind}`)));
  };
  return card({ title: t("exam.material"), image: "theory", size: "grows" }, list.map(one));
}

// An attempt, in any of its moments.

export function of(attempt) {
  const { phase, certification, exam } = attempt;
  if (["preparing", "ready"].includes(phase)) return show({ key: certification, exam });
  const section = `/certifications/${certification}/exam`;
  const views = { running, paused, grading, done };
  // Only with them there is something that takes time, and it is told at the same height as this text.
  const hasLabs = attempt.items?.some(({ kind }) => kind === "exercise");
  return {
    certification,
    section,
    trail: [[t("module.exam"), section]],
    title: attempt.title,
    text: attempt.finished ? `${date(attempt.handed)} · ${t("version", { version: attempt.version })}` : hasLabs && about(attempt.rules),
    actions: attempt.busy && working(attempt, false),
    live: LIVE,
    ...views[phase](attempt),
  };
}

// What has been written and is not saved yet, by attempt.
let unsaved = null;
// The last answer written. The page can be drawn again before it is saved.
let last = {};
let saving = Promise.resolve();
const WAIT = 300;

function write(attempt, answer) {
  clearTimeout(unsaved?.timer);
  const { id, position } = attempt;
  last = { id, position, answer };
  const send = () => {
    unsaved = null;
    // One after another, so that the last one is the one that stays.
    saving = saving.then(() => quietly(() => post(`attempts/${id}/answers`, { position, answer: answer.value() })));
    return saving;
  };
  unsaved = { send, timer: setTimeout(send, WAIT) };
}

function save() {
  clearTimeout(unsaved?.timer);
  return unsaved ? unsaved.send() : saving;
}

function running(attempt) {
  const { id, position, total, item, lab, rules, busy } = attempt;
  const act = (path, body) => async () => {
    await save();
    await post(`attempts/${id}/${path}`, body);
    await draw({ moved: path === "visit" });
  };
  const visit = (to) => () => run(act("visit", { position: to }));
  const free = rules.navigation !== "forward-only";
  const isLast = position === total - 1;
  const blank = attempt.items.filter((other) => other.kind === "question" && !other.answered).length;
  const warnings = [t("exam.finish.question"), blank > 0 && t("exam.finish.blank", { count: blank })];
  const finish = async () => {
    await save();
    confirm(t("exam.finish"), warnings.filter(Boolean).join(" "), t("exam.finish"), act("finish"));
  };
  const isTask = item.kind === "exercise";
  const isOpen = isTask && lab && attempt.task === item.id;
  const ways = [
    free && position > 0 && button(t("exam.previous"), visit(position - 1), "", { disabled: busy }),
    !isLast && button(t("question.next"), visit(position + 1), "main", { disabled: busy }),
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
    notice: [!busy && lastProblem(attempt), isLost && h("div", {}, button(t("exam.open-again"), visit(position), "main"))],
    content: (attempt.held ? waiting : isTask ? inExercise : inQuestion)(attempt, steps),
    side: [
      card(
        { title: t("exam.time"), image: "exam", side: rules.pausable && button(t("exam.pause.now"), () => run(act("pause")), "small", { disabled: busy }) },
        clock(attempt),
        internet(attempt),
        places(attempt, free && !busy, visit),
        button(t("exam.finish"), finish, isLast ? "main" : ""),
      ),
      isOpen && toUse(lab),
      material(rules),
      (limits(rules) || !(isOpen || material(rules))) && card({ title: t("exam.rules"), image: "about" }, facts(conditions(rules)), limits(rules)),
    ],
  };
}

function internet({ id, cut, rules }) {
  if (rules.internet === "allowed") return null;
  if (!cut.accepted || cut.on) {
    return facts([[t("exam.internet"), t(cut.accepted ? "exam.internet.computer-offline" : "exam.internet.lab-offline")]]);
  }
  const again = () =>
    run(async () => {
      await post(`attempts/${id}/cut`);
      await draw();
    });
  return h("div", { class: "message notice stack tight" }, t("exam.cut.lost"), h("div", {}, button(t("exam.cut.again"), again, "small")));
}

function places({ items, position, total }, canGo, visit) {
  const seen = items.filter((item) => item.visited).length;
  const one = (item, index) => {
    const name = item.title ?? t("question.position", { position: index + 1, total });
    const state = item.kind === "question" && item.answered ? t("exam.answered") : item.visited ? t("exam.visited") : t("exam.not-visited");
    return h(
      "button",
      {
        type: "button",
        class: item.answered ? "good" : item.visited ? "notice" : "",
        title: name,
        "aria-label": `${name}. ${state}`,
        "aria-current": index === position ? "step" : null,
        disabled: !canGo,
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
  if (last.id === attempt.id && last.position === position) {
    item.given = last.answer.value();
    attempt.items[position].answered = !isBlank(item.given);
  }
  const answer = control(item);
  const oninput = () => {
    write(attempt, answer);
    // Drawing everything again would take the learner away from what they are writing.
    const isAnswered = !isBlank(answer.value());
    attempt.items[position].answered = isAnswered;
    const place = document.querySelector(".dots [aria-current]");
    place?.classList.toggle("good", isAnswered);
    place?.classList.toggle("notice", !isAnswered);
  };
  return h(
    "form",
    { class: "long", onsubmit: (event) => event.preventDefault(), oninput },
    card(
      { title: t("question.position", { position: position + 1, total }), image: "tests", side: item.section },
      item.introduction && h("div", { class: "message" }, rich(item.introduction)),
      statement(item),
      answer.element,
      steps,
    ),
  );
}

// The clock is stopped, so there is nothing to read yet.
function waiting({ item }, steps) {
  return card({ title: item.title, image: "theory", side: item.section, size: "wide" }, h("p", { class: "soft" }, t("exam.waiting")), steps);
}

function inExercise({ item, position, total }, steps) {
  const end = [item.reboot && h("p", { class: "small soft" }, t("exercise.reboots")), steps].filter(Boolean);
  return paper(
    task(item, { title: item.title, side: `${item.section} · ${t("progress.of", { done: position + 1, total })}` }),
    objectives(item, end.length > 0 && h("div", { class: "note stack last" }, end)),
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

function paused(attempt) {
  const { id, left, busy } = attempt;
  const act = (path) => async () => {
    await post(`attempts/${id}/${path}`);
    await draw();
  };
  const finish = () => confirm(t("exam.finish"), t("exam.finish.question"), t("exam.finish"), act("finish"));
  return {
    notice: !busy && lastProblem(attempt),
    content: card(
      { title: t("exam.paused"), image: "exam" },
      h("span", { class: "clock" }, time(left)),
      h("p", { class: "soft" }, t("exam.paused.help")),
      button(t("exam.resume"), () => run(act("resume")), "main", { disabled: busy }),
      button(t("exam.finish"), finish, "", { disabled: busy }),
    ),
  };
}

function grading(attempt) {
  const again = () =>
    run(async () => {
      await post(`attempts/${attempt.id}/finish`);
      await draw();
    });
  return {
    notice: !attempt.busy && lastProblem(attempt),
    content: card({ title: t("exam.handed"), image: "exam" }, h("p", {}, t("exam.grading")), button(t("exam.grade-again"), again, "main", { disabled: attempt.busy })),
  };
}

// After.

function done(attempt) {
  const { rules, result } = attempt;
  const again = () =>
    run(async () => {
      await post(address(attempt), { attempt: attempt.id });
      await go(`/${address(attempt)}`);
    });
  const { items = [], blocks = [] } = result;
  const asked = card({ title: t("exam.rules"), image: "about", size: "wide" }, facts(conditions(rules), "twice"));
  const corrections = [...works(attempt), ...items.map((item, index) => corrected(item, index, items.length, attempt))];
  const byParts = blocks.length > 0 && card({ title: t("progress.blocks"), image: "progress", size: "wide" }, blocks.map(({ title, share }) => meter(title, percent(share, 1), share, 1)));
  const isLong = corrections.length > 1;
  return {
    notice: result.breaches.length > 0 && breaches(result.breaches),
    content: isLong ? h("div", { class: "stack long" }, corrections) : [corrections, byParts, asked],
    side: [
      card(
        { title: t("progress.result"), image: "exam", side: result.score !== undefined && tag(t(result.passed ? "exam.passed" : "exam.failed"), result.passed ? "good" : "bad") },
        result.score === undefined ? h("p", {}, t("exam.no-score")) : score(rules.pass, result.score, result.passed),
        h("a", { class: "button main", href: `/${address(attempt)}` }, t("exam.another")),
      ),
      repeating(t("exam.repeat.help"), again),
      isLong && byParts,
    ],
  };
}

function score(pass, value, passed) {
  return h(
    "div",
    { class: "row score" },
    ring(value, pass.maximum, number(value), !passed),
    h("div", { class: "stack tight grow" }, h("strong", {}, t("progress.score", { points: number(value), maximum: number(pass.maximum) })), h("span", { class: "small soft" }, passMark(pass))),
  );
}

function corrected(item, index, total, attempt) {
  if (item.kind !== "exercise") {
    return card(
      { title: t("question.position", { position: index + 1, total }), image: "tests", side: item.section, size: "wide" },
      statement(item),
      control(item).element,
      feedback(item),
    );
  }
  const { points, maximum } = item;
  const worth = maximum ? t("question.points", { points, maximum }) : t("question.no-points");
  return fold(
    `corrected ${attempt.id} ${index}`,
    { class: "card flush wide", open: points < maximum },
    [icon("practice"), h("h2", {}, item.title), h("div", { class: "row end" }, tag(worth, points >= maximum ? "good" : "bad"))],
    h(
      "div",
      { class: "inside stack" },
      item.blank && h("p", { class: "message" }, t("exam.blank")),
      item.breaches?.length > 0 && breaches(item.breaches),
      task(item),
      objectives({ ...item, id: `${attempt.id} ${index}` }),
      item.solution && fold(`solution ${attempt.id} ${index}`, {}, t("exercise.solution"), rich(item.solution)),
    ),
  );
}

// Written works. The application cannot grade them, so the learner compares them with a list.
function works({ id, result }) {
  const checked = result.works.map((work) => new Set(work.checked ?? []));
  const mark = (work, point) => (event) => {
    if (event.target.checked) checked[work].add(point);
    else checked[work].delete(point);
    quietly(() => post(`attempts/${id}/review`, { checked: checked.map((points) => [...points]) }));
  };
  return result.works.map((work, index) => {
    const isOpen = work.until && work.until > Date.now() / 1000;
    const points = (work.checklist ?? []).map((text, point) =>
      toggle({ title: text, checked: checked[index].has(point), onchange: mark(index, point) }),
    );
    return card(
      { title: work.title, image: "theory", side: work.until && (isOpen ? clock({ deadline: work.until }) : tag(t("exam.work.over"))), size: "wide" },
      rich(work.instructions),
      points.length > 0 && [h("p", { class: "small soft" }, t("exam.work.help")), lines(points)],
    );
  });
}
