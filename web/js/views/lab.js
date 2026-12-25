// A lab: its machines and networks, and everything that can be done with it.

import { get } from "../api.js";
import { button, card, facts, h, table } from "../dom.js";
import { bytes, date, t } from "../i18n.js";
import { askDelete, current, eachMachine, howToEnter, lastProblem, memoryOf, points, powers, signature, stateOf, working } from "../labs.js";
import { empty } from "../ui.js";

export async function show({ id }) {
  const find = async () => (await get("labs")).labs.filter((lab) => lab.id === id);
  const [lab] = await find();
  const place = { section: "/labs", trail: [[t("menu.labs"), "/labs"]], live: ["labs"] };
  if (!lab) {
    const back = h("a", { class: "button", href: "/labs" }, t("menu.labs"));
    return { ...place, title: t("labs.gone"), content: empty("labs", t("labs.gone.help"), back) };
  }
  // One that is not complete is being made or deleted.
  const isWhole = lab.complete || !lab.busy;
  return {
    ...place,
    title: lab.title,
    text: `${lab["certification-title"]} · ${t("version", { version: lab.version })}`,
    marks: isWhole && stateOf(lab),
    actions: isWhole && powers(lab),
    watch: { value: signature([lab]), read: async () => signature(await find()) },
    content: [
      lab.busy ? working(lab) : lastProblem(lab),
      isWhole && [
        howToEnter(lab),
        h(
          "div",
          { class: "tiles mixed" },
          eachMachine(lab).map((content) => h("section", { class: "card machine" }, content)),
          !lab.exam && points(lab),
          lab.networks.length > 0 && card({ title: t("labs.networks"), image: "network", flush: true }, networks(lab)),
          about(lab),
        ),
      ],
    ],
  };
}

function about(lab) {
  return card(
    { title: t("module.about"), image: "about" },
    facts([
      [t("lab.memory"), bytes(memoryOf(lab))],
      [t("lab.disk"), bytes(lab.size)],
      [t("labs.created"), date(lab.created)],
      lab.current && [t("next.exercise"), lab.current.title],
    ]),
    (lab.exam || lab.current) && current(lab),
    !lab.exam && button(t("labs.delete"), () => askDelete(lab), "danger", { disabled: lab.busy }),
  );
}

function networks(lab) {
  const inside = (network) => lab.machines.filter((machine) => machine.addresses[network.id]).map((machine) => machine.id);
  const rows = lab.networks.map((network) => [h("span", { class: "name" }, network.id), h("code", {}, network.cidr), inside(network).join(", ")]);
  return table([t("labs.network-name"), t("labs.range"), t("lab.machines")], rows);
}
