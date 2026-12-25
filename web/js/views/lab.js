// A lab: its machines and networks, and everything that can be done with it.

import { get } from "../api.js";
import { button, card, facts, h } from "../dom.js";
import { bytes, date, t } from "../i18n.js";
import { askDelete, current, lastProblem, memoryOf, points, powers, signature, stateOf, whole, working } from "../labs.js";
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
    actions: lab.busy ? working(lab) : powers(lab),
    watch: { value: signature([lab]), read: async () => signature(await find()) },
    notice: !lab.busy && lastProblem(lab),
    content: isWhole && [
      lab.machines.map((machine) => whole(machine, lab)),
      !lab.exam && points(lab, "grows"),
      lab.machines.length > 1 && networks(lab),
      about(lab),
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
    current(lab),
    !lab.exam && button(t("labs.delete"), () => askDelete(lab), "danger", { disabled: lab.busy }),
  );
}

// Each network, with the machines that it joins hanging from it.
function networks(lab) {
  const node = (machine, { id }) => h("li", {}, h("span", { class: "name" }, machine.id), h("code", {}, machine.addresses[id]));
  const one = (network) =>
    h(
      "div",
      { class: "network" },
      h("p", { class: "row spread" }, h("span", { class: "name" }, network.id), h("code", { class: "soft" }, network.cidr)),
      h("ul", {}, lab.machines.filter((machine) => machine.addresses[network.id]).map((machine) => node(machine, network))),
    );
  return card({ title: t("labs.networks"), image: "network", size: "grows" }, h("div", { class: "networks" }, lab.networks.map(one)));
}
