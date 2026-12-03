import assert from "node:assert/strict";

// Samples are indexed by completed field, including the warmup boundary.
export function checkProjectionWindow(samples, startField, endField) {
  let minimum = Infinity;
  for (let field = startField; field <= endField; field++) {
    const sample = samples[field];
    assert(sample?.status === "ready" && sample.timeouts === 0,
      `SH-2 transport at field ${field}: ${JSON.stringify(sample)}`);
    if (field === startField) continue;
    const applied = sample.applied - samples[field - 1].applied;
    assert(applied > 0, `No SH-2 projections applied at field ${field}`);
    minimum = Math.min(minimum, applied);
  }
  return {
    applied: samples[endField].applied - samples[startField].applied,
    minAppliedPerField: minimum,
  };
}
