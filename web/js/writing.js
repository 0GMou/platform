// Saves what the learner writes by itself, a moment after they stop writing.

import { ask, leave } from "./api.js";
import { t } from "./i18n.js";
import { quietly, warn } from "./ui.js";

// Milliseconds without writing until it is saved.
const WAIT = 300;
// Milliseconds without an answer until the learner is told that it is not saved.
const PATIENCE = 10_000;

let unsaved = null;
let saving = Promise.resolve();

// Saves something of an attempt at once. It goes one after another, so that the last one is the one that
// stays. `body` gives what is sent, as it is when it is saved, and `done` is called if it has been.
export function save(attempt, action, body, done) {
  saving = saving.then(() => quietly(() => told(ask(attempt, action, body()).then(done))));
  return saving;
}

// Tells while it is not saved. It is not sent again, because an old answer could arrive after a newer one.
async function told(answer) {
  let notice;
  const late = setTimeout(() => (notice = warn(t("ui.unsaved"))), PATIENCE);
  try {
    return await answer;
  } finally {
    clearTimeout(late);
    notice?.remove();
  }
}

// The same a moment later, unless there is something newer.
export function keep(attempt, action, body) {
  clearTimeout(unsaved?.timer);
  const written = { leave: () => leave(attempt, action, body()) };
  // Until it is saved it can still be lost with the page: waiting for the one before, or on its way.
  const done = () => {
    if (unsaved === written) unsaved = null;
  };
  written.send = () => (written.sent ??= save(attempt, action, body, done));
  written.timer = setTimeout(written.send, WAIT);
  unsaved = written;
}

// Closing the page or loading it again does not wait for anything.
addEventListener("pagehide", () => {
  if (unsaved) quietly(unsaved.leave);
});

// Ends when there is nothing left to save.
export function saved() {
  clearTimeout(unsaved?.timer);
  return unsaved ? unsaved.send() : saving;
}
