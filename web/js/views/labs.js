// Labs that exist in this computer, and the systems from which they are made.

import { get, remove } from "../api.js";
import { button, h, sheet } from "../dom.js";
import { bytes, t } from "../i18n.js";
import { lastProblem, machines, signature, working } from "../labs.js";
import { confirm, empty } from "../ui.js";

export async function show() {
  const { labs, images } = await get("labs");
  return {
    title: t("menu.labs"),
    live: ["labs"],
    watch: { value: signature(labs), read: async () => signature((await get("labs")).labs) },
    content: h(
      "div",
      { class: "stack wide" },
      h("h1", {}, t("menu.labs")),
      labs.length ? labs.map(section) : empty(t("labs.empty"), h("a", { class: "button main", href: "/" }, t("menu.library"))),
      images.length > 0 && systems(images),
    ),
  };
}

function section(lab) {
  const { current } = lab;
  const address = current && `/certifications/${lab.certification}/exercises/${current.exercise}`;
  return h(
    "section",
    { class: "plate" },
    h(
      "div",
      { class: "strip row spread" },
      h(
        "div",
        { class: "stack tight grow" },
        h("h2", {}, lab.title),
        h("p", { class: "small soft" }, `${lab["certification-title"]} · ${t("version", { version: lab.version })} · ${bytes(lab.size)}`),
      ),
      current && h("a", { class: "button", href: address }, t(current.done ? "labs.see" : "labs.continue", { name: current.title })),
    ),
    h(
      "div",
      { class: "inside stack" },
      lab.busy ? working(lab) : lastProblem(lab),
      // One that is not complete is being made or deleted.
      (lab.complete || !lab.busy) && machines(lab),
    ),
  );
}

function systems(images) {
  const ask = (image) =>
    confirm(t("systems.delete"), t("systems.delete.question", { name: image.title }), t("systems.delete"), () => remove(`images/${image.id}`), "danger");
  const rows = images.map((image) =>
    h(
      "li",
      {},
      h(
        "div",
        { class: "item" },
        h("span", { class: "name" }, image.title),
        h("span", { class: "soft" }, bytes(image.size)),
        image.used ? h("span", { class: "small soft" }, t("systems.used")) : button(t("systems.delete"), () => ask(image)),
      ),
    ),
  );
  return sheet(
    [h("h2", {}, t("systems.title")), h("p", { class: "soft" }, t("systems.help"))],
    h("ul", { class: "items" }, rows),
  );
}
