// An exercise: what it needs before starting, and then its statement, its machine and its grading.

import { get, post } from "../api.js";
import { draw, go } from "../app.js";
import { button, h } from "../dom.js";
import { bytes, date, t } from "../i18n.js";
import { helps, objectives, score, statement } from "../exercise.js";
import { lastProblem, machines, signature, working } from "../labs.js";
import { attempt as run, confirm } from "../ui.js";

export async function show({ key, exercise: id }) {
  const item = await get(`certifications/${key}/exercises/${id}`);
  const lab = item.lab;
  const start = () => post(`certifications/${key}/exercises/${id}`, {});
  // While the lab is being made there is nothing else to show.
  const content = item.attempt ? doing(item, key, start) : !item.busy && before(item, start);
  return {
    title: item.title,
    live: ["labs"],
    watch: lab && {
      value: signature([lab]),
      read: async () => signature((await get("labs")).labs.filter((other) => other.id === lab.id)),
    },
    content: h("div", { class: "stack wide" }, head(item, key), item.busy ? working(item) : lastProblem(item), content),
  };
}

function head(item, key) {
  const facts = [item.scenario, item.minutes && t("minutes", { count: item.minutes })];
  return h(
    "div",
    { class: "stack" },
    h("p", {}, h("a", { href: `/certifications/${key}/practice` }, t("exercise.all"))),
    h("h1", {}, item.title),
    h("p", { class: "soft" }, facts.filter(Boolean).join(" · ")),
  );
}

// Without a lab there are no values yet, so the statement cannot be shown.
function before(item, start) {
  if (item.problems.length) {
    const reasons = item.problems.map((reason) => h("li", {}, t(`unsupported.${reason}`)));
    return h("div", { class: "message notice stack tight" }, h("strong", {}, t("unsupported")), h("ul", { class: "plain" }, reasons));
  }
  const { needs, plan } = item;
  const amount = (name) => bytes(needs[name] * 1024 * 1024);
  const facts = [
    [t("lab.memory"), t("exercise.at-least", { amount: amount("memory-mib") })],
    [t("exercise.disk"), t("exercise.up-to", { amount: amount("disk-mib") })],
    needs["download-mib"] > 0 && [t("install.download"), t("exercise.once", { amount: amount("download-mib") })],
  ].filter(Boolean);
  const warnings = [
    plan?.apply.length > 0 && t("exercise.applies", { names: plan.apply.join(", ") }),
    plan?.abandons && t("exercise.abandons", { name: plan.abandons }),
    plan?.again && t("exercise.starts-over"),
  ].filter(Boolean);
  const loses = plan?.abandons || plan?.again;
  const ask = () => confirm(t("exercise.start"), warnings.join(" "), t("exercise.start"), start);
  return h(
    "div",
    { class: "stack" },
    h("p", { class: "lead" }, t(item.lab ? "exercise.uses-lab" : "exercise.makes-lab")),
    !item.lab && h("dl", { class: "facts" }, facts.map(([name, value]) => [h("dt", {}, name), h("dd", {}, value)])),
    warnings.map((text) => h("p", { class: "message" }, text)),
    h("div", {}, button(t("exercise.start"), loses ? ask : () => run(start), "main")),
  );
}

function doing(item, key, start) {
  const { attempt, lab } = item;
  const disabled = item.busy;
  const again = () => confirm(t("exercise.restart"), t("exercise.restart.question"), t("exercise.restart"), start);
  const grade = () => run(() => post(`labs/${lab.id}/grade`));
  return [
    attempt.finished && passed(item, key),
    h("div", { class: "beside" }, [
      h(
        "div",
        { class: "stack wide" },
        statement(attempt),
        objectives(attempt),
        !attempt.finished && attempt.reboot && h("p", { class: "message" }, t("exercise.reboots")),
        h(
          "div",
          { class: "row" },
          !attempt.finished && button(t("exercise.check"), grade, "main", { disabled }),
          button(t("exercise.restart"), again, "", { disabled }),
          attempt.graded && h("span", { class: "small soft" }, graded(attempt)),
        ),
        helps(attempt, hint(attempt)),
      ),
      h("section", { class: "panel stack" }, h("h2", {}, t(lab.machines.length > 1 ? "lab.machines" : "exercise.machine")), machines(lab)),
    ]),
  ];
}

// The lab goes on as it is, so the next one starts at once.
function passed({ attempt, next, busy }, key) {
  const open = () =>
    run(async () => {
      await post(`certifications/${key}/exercises/${next.id}`, {});
      go(`/certifications/${key}/exercises/${next.id}`);
    });
  return h(
    "div",
    { class: "message good stack", role: "status" },
    h("h2", {}, t("exercise.passed")),
    score(attempt),
    next && h("div", {}, button(t("exercise.next", { name: next.title }), open, "main", { disabled: busy })),
  );
}

function graded({ graded: when, points, maximum }) {
  return t("exercise.graded", { date: date(when), points, maximum });
}

function hint(attempt) {
  const seen = attempt.hints.length;
  const total = attempt["hints-total"];
  const left = seen < total ? "exercise.hint.show" : attempt["has-solution"] && !attempt.solution && "exercise.solution.show";
  if (!left) return null;
  const more = () =>
    run(async () => {
      await post(`attempts/${attempt.id}/hint`);
      await draw();
    });
  return h("div", {}, button(t(left), more));
}
