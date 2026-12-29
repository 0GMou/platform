// Chooses a disk or a folder of this computer. A page cannot know where a file is, so the application looks for it.

import { post } from "./api.js";
import { h, icon, lines } from "./dom.js";
import { bytes, t } from "./i18n.js";
import { askFor } from "./ui.js";

// `use` receives the path. What it says when it fails stays in the dialog.
export const chooseDisk = (title, help, use) => choose({ title, help, use, texts: ["files.path", "files.none", "files.use"] });

// The folder with some files, which are shown to know that it is the right one. `kind` says which ones.
export const chooseFolder = (kind, title, help, use) => choose({ title, help, use, kind, texts: ["files.folder", "files.folder.none", "files.folder.use"] });

function choose({ title, help, use, kind, texts }) {
  const [path, none, accept] = texts;
  const input = h("input", { class: "input", id: "ui:disk-path", type: "text", autocomplete: "off", spellcheck: "false" });
  const list = h("div", { class: "files" });
  const pick = (file) => () => {
    input.value = file.path;
    input.focus();
  };
  const entry = (image, name, side, onclick) => h("button", { type: "button", class: "line", onclick }, icon(image), h("span", { class: "grow name" }, name), side);
  const content = (tried) => {
    // A folder of another computer can answer after one that was opened later, which is the one to show.
    let last;
    const open = (folder) =>
      tried(async () => {
        const asked = (last = post("files", { folder, for: kind }));
        const found = await asked.catch((failure) => {
          if (asked === last) throw failure;
        });
        if (asked === last) show(found);
      });
    const show = (found) => {
      if (kind) input.value = found.folder;
      list.replaceChildren(
        h("p", { class: "small soft address" }, found.folder),
        lines([
          ...(found.parent === null ? [] : [entry("up", t("files.up"), null, () => open(found.parent))]),
          ...found.folders.map((one) => entry("folder", one.name, icon("go"), () => open(one.path))),
          ...found.files.map((one) => entry("systems", one.name, h("span", { class: "small soft" }, bytes(one.size)), kind ? null : pick(one))),
        ]),
        found.files.length ? "" : h("p", { class: "small soft" }, t(none)),
      );
      list.scrollTop = 0;
    };
    open(null);
    return [help, h("label", { for: input.id }, t(path)), input, list];
  };
  askFor(title, t(accept), content, () => use(input.value));
}
