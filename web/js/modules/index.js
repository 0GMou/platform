// Parts of the application that only appear when a certification uses them. The application says which
// ones it uses; each one knows how to show itself. To add one, create its file and put it here.

import * as exam from "./exam.js";
import * as practice from "./practice.js";
import * as tests from "./tests.js";
import * as theory from "./theory.js";

const MODULES = [theory, tests, practice, exam];

export function modulesOf(names) {
  return MODULES.filter((module) => names.includes(module.name));
}
