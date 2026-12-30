// Images of the systems from which the labs are made.

import { get, put, remove } from "../api.js";
import { button, card, facts, h, rich, said, tag } from "../dom.js";
import { chooseDisk } from "../files.js";
import { bytes, t } from "../i18n.js";
import { lastProblem, usage, working } from "../labs.js";
import { confirm, empty } from "../ui.js";
import { latelyInLabs } from "./activity.js";
import { provider } from "./catalog.js";

export async function show() {
  const [all, own, tasks] = await Promise.all([get("labs"), get("own-images"), get("activity")]);
  const { images } = all;
  const nothing = !images.length && !own.length;
  return {
    title: t("menu.systems"),
    text: t("systems.help"),
    live: ["labs", "library"],
    content: nothing ? empty("systems", t("systems.empty")) : [own.map(source), images.map(one), images.length > 0 && usage(all, "grows"), latelyInLabs(tasks)],
  };
}

function one(image) {
  const question = image["is-lab"] ? "systems.lab.question" : image["is-own"] ? "systems.own.question" : "systems.delete.question";
  const ask = () =>
    confirm(t("systems.delete"), t(question, { name: image.title }), t("systems.delete"), () => remove(`images/${image.id}`), "danger");
  return card(
    { title: said(image.title), image: "systems", side: tag(t(image.used ? "systems.used" : "systems.unused"), image.used ? "good" : "") },
    image["is-lab"] && h("p", { class: "soft" }, t("systems.lab")),
    image.size !== null && facts([[t("systems.size"), bytes(image.size)]]),
    !image.used && button(t("systems.delete"), ask),
  );
}

const DISKS = { linux: "own.kinds", windows: "own.windows-disk", other: "own.other-disk" };

const isInstaller = ({ format }) => format === "iso";

// One of the files that can be given for an image: where it is, what to do with it and where it serves.
function option(one, language) {
  const { format, providers, url, instructions, admitted } = one;
  return h(
    "div",
    { class: "way stack tight" },
    h("p", {}, h("strong", {}, t(isInstaller(one) ? "own.installer" : "own.installed", { format })), " · ", providers.map(provider).join(", ")),
    rich(instructions, language),
    url && h("p", {}, h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, t("own.official"))),
    admitted.length > 0 && h("p", { class: "soft" }, t("own.admitted", { names: admitted.join(", ") })),
  );
}

// What an image of a certification is made from: a download, or a disk of the learner.
function source(image) {
  const { own, needed, options, installs, os, plain, language } = image;
  const address = `own-images/${image.certification}/${image.id}`;
  const help = h(
    "div",
    { class: "stack tight small" },
    options.length > 1 && h("p", {}, t("own.any")),
    options.map((one) => option(one, language)),
    h("p", { class: "soft" }, os === "windows" && options.length > 0 && options.every(isInstaller) ? t("own.windows") : [t(plain ? "own.plain-disk" : DISKS[os]), " ", t(installs ? "own.iso" : "own.no-iso")]),
  );
  const choose = () => chooseDisk(t("own.choose"), help, (path) => put(address, { path }));
  const leave = () => confirm(t("own.leave"), t(needed ? "own.leave.needed" : "own.leave.question"), t("own.leave"), () => remove(address));
  const state = own ? (own.admitted ? ["own.yours", "good"] : ["own.old", "bad"]) : needed && ["own.needed", "notice"];
  return card(
    { title: said(image.title, language), image: "systems", side: image.busy ? tag(t("activity.state.running"), "", "running") : state && tag(t(state[0]), state[1]) },
    facts([[t("own.for"), said(image["certification-title"], language)], own ? [t("own.file"), own.path] : !needed && [t("own.disk"), t(image.ready ? "own.ready" : "own.downloaded")], own && [t("systems.size"), bytes(own.size)]]),
    needed && !own && help,
    lastProblem(image),
    image.busy
      ? working(image)
      : h("div", { class: "buttons last" }, button(t(own ? "own.change" : "own.choose"), choose, needed && !own ? "main" : ""), own && button(t("own.leave"), leave)),
  );
}
