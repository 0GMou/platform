// Saves what the learner writes by itself, a moment after they stop writing.

import { post } from "./api.js";
import { quietly } from "./ui.js";

const WAIT = 300;

let unsaved = null;
let saving = Promise.resolve();

// Saves something at once. It goes one after another, so that the last one is the one that stays. `body`
// gives what is sent, as it is when it is saved.
export function save(address, body) {
  saving = saving.then(() => quietly(() => post(address, body())));
  return saving;
}

// The same a moment later, unless there is something newer.
export function keep(address, body) {
  clearTimeout(unsaved?.timer);
  const send = () => {
    unsaved = null;
    return save(address, body);
  };
  unsaved = { send, timer: setTimeout(send, WAIT) };
}

// Ends when there is nothing left to save.
export function saved() {
  clearTimeout(unsaved?.timer);
  return unsaved ? unsaved.send() : saving;
}
