// A lab: its machines and networks, and everything that can be done with it.

import { get } from "../api.js";
import { costs, nameOf } from "../costs.js";
import { button, card, facts, h, said } from "../dom.js";
import { apart, bytes, date, t } from "../i18n.js";
import { address, askDelete, current, inAccount, lastProblem, leftovers, memoryOf, points, powers, signature, stateOf, titleOf, whole, working } from "../labs.js";
import { empty } from "../ui.js";

export async function show({ id }) {
  const find = async () => (await get("labs")).labs.filter((lab) => lab.id === id);
  const { labs, unreturned } = await get("labs");
  const lab = labs.find((lab) => lab.id === id);
  const place = { section: "/labs", trail: [[t("menu.labs"), "/labs"]], live: ["labs"] };
  if (!lab) {
    const back = h("a", { class: "button", href: "/labs" }, t("menu.labs"));
    const own = unreturned.find(({ facts }) => facts.lab === id);
    return { ...place, title: t("labs.gone"), notice: own && lastProblem({ problem: own }), content: empty("labs", t("labs.gone.help"), back) };
  }
  // One that is not complete is being made or deleted.
  const isWhole = lab.complete || !lab.busy;
  return {
    ...place,
    title: titleOf(lab),
    language: lab.title && lab.language,
    text: lab.version && `${apart(lab["certification-title"])} · ${t("version", { version: lab.version })}`,
    marks: isWhole && stateOf(lab),
    actions: lab.busy ? working(lab) : lab.complete ? powers(lab) : leftovers(lab),
    watch: { value: signature([lab]), read: async () => signature(await find()) },
    ...(lab.simulator && { text: t("lab.simulator") }),
    notice: !lab.busy && lastProblem(lab),
    content: isWhole && [
      lab.space && inAccount(lab, "wide"),
      (lab.version || lab.simulator) && lab.machines.map((machine) => whole(machine, lab)),
      !lab.exam && !lab.space && !lab.simulator && lab.complete && points(lab, "grows"),
      lab.machines.length > 1 && networks(lab),
      about(lab),
    ],
  };
}

function about(lab) {
  return card(
    { title: t("module.about"), image: "about" },
    facts([
      lab.remote && [t("connections.where"), nameOf(lab.environment)],
      lab.account && lab.machines.length > 0 && [t("account"), nameOf(lab.account)],
      lab.machines.length > 0 && [t("lab.memory"), bytes(memoryOf(lab))],
      lab.size != null && [t("lab.disk"), bytes(lab.size)],
      [t("labs.created"), date(lab.created)],
      lab.expires && [t("labs.expires"), lab.expires * 1000 > Date.now() ? date(lab.expires) : t(lab["turns-off"] ? "labs.expired.windows" : "labs.expired")],
      lab.current && [t("next.exercise"), said(lab.current.title, lab.language)],
    ]),
    costs(lab),
    current(lab),
    !lab.exam && lab.complete && button(t("labs.delete"), () => askDelete(lab), "danger", { disabled: lab.busy }),
  );
}

// Each network, with the machines that it joins hanging from it.
function networks(lab) {
  const node = (machine, { id }) => h("li", {}, h("span", { class: "name" }, machine.id), address(machine, id, true));
  const one = (network) =>
    h(
      "div",
      { class: "network" },
      h("p", { class: "row spread" }, h("span", { class: "name" }, network.id), h("code", { class: "soft" }, network.cidr)),
      h("ul", {}, lab.machines.filter((machine) => network.id in machine.addresses).map((machine) => node(machine, network))),
    );
  return card({ title: t("labs.networks"), image: "network", size: "grows" }, h("div", { class: "networks" }, lab.networks.map(one)));
}
