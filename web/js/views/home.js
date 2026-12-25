// What the learner was doing, and what is happening in this computer.

import { get } from "../api.js";
import { card, h, line, lines, section } from "../dom.js";
import { t } from "../i18n.js";
import { summary } from "../labs.js";
import { hero, stepLine, stepsOf } from "../next.js";
import { currentOf } from "../shell.js";
import { empty } from "../ui.js";
import { record } from "./activity.js";
import { shelf } from "./library.js";

// Operations of the record, and steps after the first one, that fit here.
const LAST = 5;
const STEPS = 3;

export async function show() {
  const [items, { labs }, tasks] = await Promise.all([get("certifications"), get("labs"), get("activity")]);
  const current = currentOf(items);
  const certification = current && (await get(`certifications/${current.key}`));
  const all = (href) => h("a", { href }, t("see-all"));
  const systems = card(
    { title: t("menu.labs"), image: "labs", side: all("/labs"), flush: true },
    labs.length ? lines(labs.map((lab) => line({ href: `/labs/${lab.id}`, ...summary(lab) }))) : h("p", { class: "note soft" }, t("labs.empty")),
  );
  return {
    title: t("menu.home"),
    live: ["library", "labs", "activity"],
    content: [
      !items.length && empty("library", t("library.empty"), h("a", { class: "button main", href: "/catalog" }, t("library.open-catalog"))),
      certification ? h("div", { class: "main-and-more" }, goOn(certification, labs), systems) : labs.length > 0 && systems,
      items.length > 0 && section(t("menu.library"), all("/certifications"), shelf(items)),
      tasks.length > 0 && section(t("menu.activity"), all("/activity"), record(tasks.slice(0, LAST))),
    ],
  };
}

function goOn(certification, labs) {
  const steps = stepsOf(certification, labs);
  const title = h("h2", {}, h("a", { href: `/certifications/${certification.key}` }, t("home.go-on", { name: certification.title })));
  const more = steps.slice(1, 1 + STEPS);
  return h("div", { class: "stack" }, hero(certification, steps, title), more.length > 0 && card({ flush: true }, lines(more.map(stepLine))));
}
