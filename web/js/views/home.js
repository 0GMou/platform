// What the learner was doing, and what is happening in this computer.

import { get } from "../api.js";
import { state } from "../app.js";
import { card, h, line, lines } from "../dom.js";
import { t } from "../i18n.js";
import { summary } from "../labs.js";
import { hero, stepsOf } from "../next.js";
import { currentOf } from "../shell.js";
import { empty } from "../ui.js";
import { lately } from "./activity.js";
import { shelf } from "./library.js";

// Other certifications and labs that are seen here. All of them have their own screen.
const SHELF = 4;
const LABS = 8;

export async function show() {
  const [items, { labs }, tasks] = await Promise.all([get("certifications"), get("labs"), get("activity")]);
  const current = currentOf(items);
  const certification = current && (await get(`certifications/${current.key}`));
  const others = items.filter((item) => item !== current);
  return {
    title: t("menu.home"),
    live: ["library", "labs", "activity", "settings"],
    notice: newer(),
    content: items.length
      ? [certification && goOn(certification, stepsOf(certification, labs)), machines(labs), lately(tasks), shelf(others.slice(0, SHELF))]
      : empty("library", t("library.empty"), h("a", { class: "button main", href: "/catalog" }, t("library.open-catalog"))),
  };
}

// Nobody else tells whoever has not installed it from a store.
function newer() {
  const version = state["newer-version"];
  if (!version) return null;
  const page = h("a", { href: `${state.repository}/releases/latest`, target: "_blank", rel: "noopener noreferrer" }, t("newer.see"));
  return h("p", { class: "message row spread" }, t("newer", { name: state.brand.name, version }), page);
}

function goOn(certification, steps) {
  const title = h("h2", {}, h("a", { href: `/certifications/${certification.key}` }, t("home.go-on", { name: certification.title })));
  return hero(certification, steps, title);
}

function machines(labs) {
  if (!labs.length) return null;
  const shown = labs.slice(0, LABS).map((lab) => line({ href: `/labs/${lab.id}`, ...summary(lab) }));
  return card(
    { title: t("menu.labs"), image: "labs", side: h("a", { href: "/labs" }, t("see-all")), flush: true },
    lines(shown, "brief some"),
  );
}
