// A lab: its machines and networks, and at the side everything that can be done with it.

import { get } from "../api.js";
import { button, card, facts, h, table } from "../dom.js";
import { bytes, date, t } from "../i18n.js";
import { askDelete, current, lastProblem, machines, memoryOf, points, powers, signature, stateOf, working } from "../labs.js";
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
    watch: { value: signature([lab]), read: async () => signature(await find()) },
    content: [
      lab.busy ? working(lab) : lastProblem(lab),
      isWhole && card({ title: t("lab.machines"), image: "labs" }, machines(lab), h("div", { class: "row" }, powers(lab))),
      lab.networks.length > 0 && card({ title: t("labs.networks"), image: "network", flush: true }, networks(lab)),
    ],
    side: isWhole && [
      lab.exam
        ? card({ title: t("labs.of-exam"), image: "exam" }, current(lab))
        : [lab.current && card({ title: t("labs.exercise"), image: "practice" }, h("p", {}, lab.current.title), current(lab)), points(lab)],
      card(
        { title: t("module.about"), image: "about" },
        facts([
          [t("lab.memory"), bytes(memoryOf(lab))],
          [t("lab.disk"), bytes(lab.size)],
          [t("labs.created"), date(lab.created)],
        ]),
        !lab.exam && button(t("labs.delete"), () => askDelete(lab), "danger", { disabled: lab.busy }),
      ),
    ],
  };
}

function networks(lab) {
  const inside = (network) => lab.machines.filter((machine) => machine.addresses[network.id]).map((machine) => machine.id);
  const rows = lab.networks.map((network) => [h("span", { class: "name" }, network.id), h("code", {}, network.cidr), inside(network).join(", ")]);
  return table([t("labs.network-name"), t("labs.range"), t("lab.machines")], rows);
}
