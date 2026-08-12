import type { Shape } from "./types";
export { value } from "./reexport.js";
import(`./dynamic`);
require("./common.cjs");
require(`./template`);
require("node:path");
const computed = "./ignored";
import(computed);
require(computed);

export const shape: Shape = { size: 1 };
