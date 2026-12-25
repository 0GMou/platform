// What the learner was doing, and what is happening in this computer.

import { get } from "../api.js";
import { card, h, line, lines } from "../dom.js";
import { t } from "../i18n.js";
import { summary } from "../labs.js";
import { following, hero, stepsOf } from "../next.js";
import { currentOf } from "../shell.js";
import { empty } from "../ui.js";
import { lately } from "./activity.js";
import { shelf } from "./library.js";

// Certifications and labs that fit here. All of them have their own screen.
const SHELF = 3;
const LABS = 4;

export async function show() {
  const [items, { labs }, tasks] = await Promise.all([get("certifications"), get("labs"), get("activity")]);
  const current = currentOf(items);
  const certification = current && (await get(`certifications/${current.key}`));
  const steps = certification && stepsOf(certification, labs);
  return {
    title: t("menu.home"),
    live: ["library", "labs", "activity"],
    content: items.length
      ? [certification && goOn(certification, steps), machines(labs), shelf(items.slice(0, SHELF)), certification && following(steps), lately(tasks)]
      : empty("library", t("library.empty"), h("a", { class: "button main", href: "/catalog" }, t("library.open-catalog"))),
  };
}

function goOn(certification, steps) {
  const title = h("h2", {}, h("a", { href: `/certifications/${certification.key}` }, t("home.go-on", { name: certification.title })));
  return hero(certification, steps, title);
}

function machines(labs) {
  const shown = labs.slice(0, LABS).map((lab) => line({ href: `/labs/${lab.id}`, ...summary(lab) }));
  return card(
    { title: t("menu.labs"), image: "labs", side: labs.length > 0 && h("a", { href: "/labs" }, t("see-all")), flush: true },
    shown.length ? lines(shown, "brief") : h("p", { class: "note soft" }, t("labs.empty")),
  );
}
