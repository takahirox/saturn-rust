// Reuse #449's independently blocked port, cancellation and actual UI tests.
import {readFileSync,writeFileSync} from "node:fs";
const code=readFileSync("experiments/issue-449/controls.mjs","utf8")
  .replaceAll('candidate','next')
  .replaceAll('rows64',process.env.NO_TICK?'rowsrotdelta64':'rowsrotdeltaring')
  .replaceAll('../../target/445/','./');
writeFileSync('target/445/probes.mjs',code);
await import('../../target/445/probes.mjs');
