// SH-2 dynamic recompiler for relaxed playback. The module factory lives in
// the same scope as wasm-bindgen. The compiler worker receives copied words,
// timing metadata and fixed structure offsets. It never receives guest RAM.
// Every entry rechecks the instruction cache. Code generation stops at an
// unsupported instruction, but execution may continue on a linked block.
// No guest word is used as a linear memory pointer or a host function index.
// An expression is emitted once, on first use. Dead register versions never reach Wasm.
const U = (v) => (v >>> 7 ? [(v & 127) | 128, ...U(v >>> 7)] : [v & 127]);
const S = (v) => (v >= -64 && v < 64 ? [v & 127] : [(v & 127) | 128, ...S(v >> 7)]);
const seg = (a) => [...U(a.length), ...a],
  sec = (id, a) => [id, ...seg(a)];
const get = (n) => [32, ...U(n)],
  set = (n) => [33, ...U(n)],
  i = (v) => [65, ...S(v | 0)];
const add = 106,
  sub = 107,
  and = 113,
  or = 114,
  xor = 115,
  shl = 116,
  sar = 117,
  shr = 118;
const fn = {
  106: (a, b) => a + b,
  107: (a, b) => a - b,
  113: (a, b) => a & b,
  114: (a, b) => a | b,
  115: (a, b) => a ^ b,
  116: (a, b) => a << b,
  117: (a, b) => a >> b,
  118: (a, b) => a >>> b,
  70: (a, b) => +(a === b),
  71: (a, b) => +(a !== b),
  74: (a, b) => +(a > b),
  75: (a, b) => +(a >>> 0 > b >>> 0),
  78: (a, b) => +(a >= b),
  79: (a, b) => +(a >>> 0 >= b >>> 0),
  192: (a) => (a << 24) >> 24,
  193: (a) => (a << 16) >> 16,
  69: (a) => +!a,
};
const C = (k) => ({ k: k | 0 });
function scalar(w) {
  return stageScalar(w, R, D, W, P);
}
// Builder shorthand. G/V get and set Wasm locals, W/P read and publish
// Port words, R/D read and write CPU registers. i encodes i32.const.
const I = 127,
  Q = 126,
  G = get,
  CX = G(0),
  L32 = (b, o = 0) => [...b, 40, 2, ...U(o)],
  S32 = (b, o, v) => [...b, ...v, 54, 2, ...U(o)];
// Port slots cached in locals start at local 50. Ordinary Rust helpers
// read only the explicitly flushed slots. Registers are flushed at exits.
const loc = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 19, 20, 27];
const W = (k) => (loc.includes(k) ? G(k + 50) : L32(CX, 4 * k)),
  P = (k, v) => (loc.includes(k) ? [...v, ...set(k + 50)] : S32(CX, 4 * k, v));
const flush = (keys) => keys.flatMap((k) => S32(CX, 4 * k, G(50 + k)));
const load = (keys) => keys.flatMap((k) => V(50 + k, L32(CX, 4 * k)));
const R = (k) => L32(G(1), 4 * k),
  D = (k, v) => S32(G(1), 4 * k, v);
const A = (x, y) => [...x, ...y, add],
  M = (x, y) => [...x, ...i(y), and],
  V = (k, v) => [...v, ...set(k)];
const If = (c, t, e) => [...c, 4, 64, ...t, ...(e ? [5, ...e] : []), 11],
  stop = (c) => If(c, [15]);
const inc = (k, x = i(1)) => P(k, A(W(k), x));
const call = (n, ...a) => [...CX, ...a.flat(), 16, n];
const choose = (c, x, y) => [...x, ...y, ...c, 27];
const bo = (x, op, y) => [...x, ...y, op],
  lo = (x, n) => bo(x, shl, i(n)),
  hi = (x, n) => bo(x, shr, i(n));
const gt = (x, y) => bo(x, 75, y),
  eq = (x, y) => bo(x, 70, y),
  ne = (x, y) => bo(x, 71, y);

const region = (a, b, m, w) => eq(M(a, m | (w - 1)), i(b));
const plain = (a, w, write) => {
  const [, , , high, highMask, low, lowMask, biosMask] = parts;
  return bo(
    bo(region(a, high, highMask, w), or, region(a, low, lowMask, w)),
    or,
    write ? i(0) : region(a, 0, biosMask, w),
  );
};
const not = (x) => [...x, 69];
const slot = ne(W(7), i(1));
// Combine issue and delay except for a delayedTransfer branch. The latter
// needs the intervening idle test before it can drain the bus clocks.
const delayedTransfer = ne(G(18), i(1));
const flags = (kind) => A(kind, choose(delayedTransfer, i(0), lo(G(7), 8)));
const action = (a, w, v = i(0), st = 0, fused = false) => [
  ...flush([8, 10]),
  ...call(0, a, i(w), v, fused ? flags(i(st)) : i(st)),
  // access() just reborrowed the cache. Reload the new pointers without
  // consuming the returned value on the Wasm operand stack.
  ...load([19, 20]),
];
function address(w, pc, kind) {
  const n = (w >> 8) & 15,
    m = (w >> 4) & 15,
    x = w & 15,
    top = w >>> 12;
  let a,
    b,
    size = 1 << (w & 3),
    dest = n,
    post = false,
    pre = -1;
  if (kind === 6) return [R(n), 4, 17, n, -1];
  if (kind === 3) {
    a = R(n);
    b = R(m);
    if ((w & 0xf0ff) === 0x4022) return [A(a, i(-4)), 4, W(3), -1, n];
    switch (top) {
      case 0:
        a = A(a, R(0));
        break;
      case 1:
        a = A(a, i(4 * x));
        size = 4;
        break;
      case 2:
        if (w & 4) {
          a = A(a, i(-size));
          pre = n;
        }
        break;
      case 8:
        size = 1 << (n & 1);
        a = A(R(m), i(size * x));
        b = R(0);
        break;
      case 12:
        size = 1 << (n & 3);
        a = A(W(4), i(size * (w & 255)));
        b = R(0);
        break;
      default:
        throw Error("store");
    }
    return [a, size, b, -1, pre];
  }
  switch (top) {
    case 6:
      a = R(m);
      post = !!(x & 4) && m !== n;
      break;
    case 0:
      a = A(R(m), R(0));
      break;
    case 5:
      size = 4;
      a = A(R(m), i(4 * x));
      break;
    case 8:
      size = 1 << (n & 1);
      dest = 0;
      a = A(R(m), i(size * x));
      break;
    case 12:
      size = 1 << (n & 3);
      dest = 0;
      a = A(W(4), i(size * (w & 255)));
      break;
    case 9:
    case 13:
      size = top === 9 ? 2 : 4;
      a = i(((pc + 4) & -size) + size * (w & 255));
      break;
    default:
      throw Error("load");
  }
  return [a, size, dest, post ? m : -1, -1];
}
function simd(b, o, t) {
  return [...b, 253, 0, 2, ...U(o), ...t, 253, 17, 253, 55, 253, 164, 1, 104];
}
function matchWay(b, o, tag, way) {
  return [...V(way, simd(b, o, tag)), ...If(eq(G(way), i(32)), [...P(23, i(1)), 15])];
}
let parts;
// Aligned high Work RAM with a native-width bus and no peer monitor.
// The hardware sees the unfurled address. Mirror only for the RAM array.
// A full tag match can name multiple ways, including software-built aliases.
function writeThrough(addr, width, data, slow) {
  const [stride, tags, offset] = parts;
  // A Rust store proves the row, width, owner, monitors and DMA state.
  // All other external operations clear the witness. A delay-slot store
  // needs the usual observer before draining its bus clocks.
  const ok = bo(not(delayedTransfer), and, eq(M(addr, 0xdffffc00), W(31)));
  const store = (base, off) => [...base, ...G(32), width === 4 ? 54 : width === 2 ? 59 : 58, 0, ...U(off)];
  const swap = (v) =>
    width === 1
      ? v
      : width === 2
        ? bo(lo(v, 8), or, M(hi(v, 8), 255))
        : bo(bo(lo(v, 24), or, M(lo(v, 8), 0xff0000)), or, bo(M(hi(v, 8), 0xff00), or, hi(v, 24)));
  const setPtr = A(W(19), bo(G(28), 108, i(stride)));
  const tag = bo(M(addr, 0x1ffffc00), or, i(4));
  const ways = [...setPtr, 253, 0, 2, ...U(tags), ...tag, 253, 17, 253, 55, 253, 164, 1];
  const each = [
    3,
    64,
    ...V(30, [...G(29), 104]),
    ...store(A(A(setPtr, lo(G(30), 4)), M(addr, 15)), offset),
    ...lru(A(W(20), G(28)), G(30)),
    ...V(29, bo(G(29), and, A(G(29), i(-1)))),
    ...G(29),
    13,
    0,
    11,
  ];
  const cache = [
    ...V(28, M(hi(addr, 4), 63)),
    ...V(29, ways),
    ...If(G(29), [...S32(W(30), 0, i(0)), ...each]),
  ];
  const fast = [
    ...V(33, data),
    ...V(32, swap(G(33))),
    ...store(A(W(29), M(addr, 0xfffff)), 0),
    ...If(not(M(addr, 0x20000000)), cache),
    ...V(34, choose(gt(W(32), W(8)), W(32), W(8))),
    ...P(32, A(A(G(34), i(1)), W(34))),
    ...inc(28),
    ...inc(24),
    ...P(25, A(A(G(7), i(1)), bo(G(34), sub, W(8)))),
  ];
  return If(ok, fast, slow);
}

function readHit(a, w, fused = false) {
  const [stride, tags, data] = parts;
  const lookup = simd(G(29), tags, bo(M(a, 0x1ffffc00), or, i(4)));
  const byte = (j) => [...G(29), 45, 0, ...U(data + j)];
  let value = byte(0);
  for (let j = 1; j < w; j++) value.push(...i(8), shl, ...byte(j), or);
  if (w < 4) value.push(w === 1 ? 192 : 193);
  return [
    ...V(28, M(hi(a, 4), 63)),
    ...V(29, A(W(19), bo(G(28), 108, i(stride)))),
    ...V(30, lookup),
    ...bo(eq(G(30), i(32)), or, M(a, 0x20000000)),
    4,
    I,
    ...V(31, i(1)),
    ...action(a, w, i(0), 0, fused),
    5,
    ...lru(A(W(20), G(28)), G(30)),
    ...V(29, A(A(G(29), lo(G(30), 4)), M(a, 15))),
    ...value,
    11,
  ];
}
function lru(ptr, way) {
  const shift = lo(way, 3);
  return [
    ...ptr,
    ...ptr,
    45,
    0,
    0,
    ...i(0xf4ead9c7),
    ...shift,
    shr,
    and,
    ...i(0x0b142000),
    ...shift,
    shr,
    or,
    58,
    0,
    0,
  ];
}
function wide(v, sign = true) {
  return [...v, sign ? 172 : 173];
}
function acc(value) {
  return [...value, ...set(80), ...P(6, [...G(80), 167]), ...P(5, [...G(80), 66, 32, 136, 167])];
}
const oldAcc = [...wide(W(5), false), 66, 32, 134, ...wide(W(6), false), 132];
// Single-instruction fallback for interior entry, a short remaining
// budget or a branch delay slot. Validate operands before any issue.
function step(pc, packed, lower, upper, word2, touch) {
  const w = packed & 65535,
    kind = packed >>> 16,
    n = (w >> 8) & 15,
    m = (w >> 4) & 15;
  const b = BigInt(lower) | (BigInt(upper) << 32n),
    uses = Number(b & 131071n),
    forward = Number((b >> 17n) & 131071n);
  const target = (upper >>> 2) & 31,
    mask = target < 17 ? (1 << target) | (upper & 128 ? 0x80000000 : 0) : 0;
  const st = (upper >> 8) & 15,
    other = (upper >> 12) & 15;
  const hazard = uses === forward ? M(W(12), uses) : choose(hi(W(12), 31), M(W(12), forward), M(W(12), uses));
  const issued = st === other ? i(st) : choose(M(W(2), 1), i(other), i(st));
  const check = [],
    run = [];
  let mem = false,
    bus = false,
    inhibit = 0,
    branch = false,
    delayed = false,
    jump = null,
    cond = null;
  if (kind === 1) {
    const ops = scalar(w);
    if (!ops) return [15];
    run.push(...ops);
  } else if (kind === 4) {
    branch = true;
    check.push(...stop(slot));
    if ([137, 139, 141, 143].includes(w >>> 8)) {
      cond = eq(M(W(2), 1), i(w & 512 ? 0 : 1));
      jump = i(pc + 4 + ((w << 24) >> 24) * 2);
      delayed = !!(w & 1024);
      if (delayed) inhibit = 768;
    } else {
      delayed = true;
      inhibit = 512;
      if (w === 11) jump = W(3);
      else if (w >>> 12 === 10 || w >>> 12 === 11) jump = i(pc + 4 + ((w << 20) >> 20) * 2);
      else jump = w & 0x4000 ? R(n) : A(R(n), i(pc + 4));
      if (w !== 11 && (w >>> 12 === 11 || ((w >>> 12 === 0 || w >>> 12 === 4) && !(w & 32))))
        run.push(...P(3, i(pc + 4)));
    }
    check.push(...V(23, cond ? choose(cond, jump, i(1)) : jump));
    if (!cond) check.push(...stop(M(G(23), 1)));
    // Remember the most recent JSR address for the next sample.
    if ((w & 0xf0ff) === 0x400b) run.push(...G(23), 36, 0); // global.set 0
  } else if (kind === 2 || kind === 3 || kind === 6) {
    const [addr, width, d, post, pre] = address(w, pc, kind);
    if (width > 4) return [15];
    if ([9, 13].includes(w >>> 12)) check.push(...stop(slot));
    mem = bus = true;
    check.push(...V(9, addr), ...stop(not(plain(G(9), width, kind === 3))));
    if (kind === 3) {
      run.push(...inc(33), ...writeThrough(G(9), width, d, [...action(G(9), width, d, 1, true), 26]));
      if (pre >= 0) run.push(...D(pre, G(9)));
      if ((w & 0xf0ff) === 0x4022) inhibit = 256;
    } else {
      run.push(...V(10, readHit(G(9), width, true)), ...(d === 17 ? P(3, G(10)) : D(d, G(10))));
      if (post >= 0) run.push(...D(post, A(G(9), i(width))));
      if (kind === 6) inhibit = 256;
    }
  } else if (kind === 5) {
    const mac = (w & 15) === 15 && w >>> 12 !== 2,
      word = (w & 0xf000) === 0x2000,
      long = !mac && !word && [5, 7, 13].includes(w & 15);
    const tail = word || (mac && w & 0x4000) ? 2 : long || mac ? 4 : 0;
    const end = A(bo(W(11), sub, W(13)), A(G(8), i(mac || long ? 3 : 2)));
    run.push(
      ...V(20, end),
      ...V(21, choose(gt(W(14), G(20)), W(14), G(20))),
      ...V(7, A(G(7), bo(G(21), sub, G(20)))),
    );
    if (tail) run.push(...P(14, A(G(21), i(tail))));
    if (mac) {
      const width = w & 0x4000 ? 2 : 4;
      bus = true;
      check.push(
        ...stop(M(W(2), 2)),
        ...V(9, R(n)),
        ...V(10, A(R(m), i(n === m ? width : 0))),
        ...stop(not(bo(plain(G(9), width, false), and, plain(G(10), width, false)))),
      );
      run.push(
        ...acc([...oldAcc, ...wide(readHit(G(9), width)), ...wide(readHit(G(10), width)), 126, 124]),
        ...D(n, A(G(9), i(width))),
        ...D(m, A(G(10), i(width))),
      );
    } else if (w === 40) run.push(...P(5, i(0)), ...P(6, i(0)));
    else if ((w & 15) === 10) {
      run.push(...D(n, W(w & 16 ? 6 : 5)));
      inhibit = 256;
    } else if (word) {
      const val = (v) => (w & 1 ? [...v, 193] : M(v, 65535));
      run.push(...P(6, bo(val(R(n)), 108, val(R(m)))));
    } else if ((w & 15) === 7) run.push(...P(6, bo(R(n), 108, R(m))));
    else run.push(...acc([...wide(R(n), !!(w & 8)), ...wide(R(m), !!(w & 8)), 126]));
  } else if ((w & 0xf0ff) === 0x002a || (w & 0xf0ff) === 0x0012 || (w & 0xf0ff) === 0x0002) {
    run.push(...D(n, W(w & 8 ? 3 : w & 16 ? 4 : 2)));
    inhibit = 256;
  } else if ((w & 0xf0ff) === 0x402a) {
    run.push(...P(3, R(n)));
    inhibit = 256;
  } else return [15];
  if (bus) check.push(...V(31, i(kind === 3 ? 1 : 0)));
  const seq = pc + 2;
  const out = [...check, ...V(8, uses || forward ? not(not(hazard)) : i(0)), ...V(7, A(issued, G(8)))];
  if (pc & 2) out.push(...If(W(16), stop(ne(W(16), i(w + 1))), touch));
  else out.push(...touch);
  out.push(
    ...V(18, W(7)),
    ...run,
    ...P(15, bo(A(G(7), i(inhibit | (mem ? 2048 : 0))), or, lo(W(13), 10))),
    ...P(13, mem ? W(13) : i(0)),
    ...P(12, i(mask)),
    ...inc(11, G(7)),
    ...inc(10),
    ...P(27, W(8)),
  );
  if (branch) {
    out.push(
      ...P(7, delayed ? G(23) : i(1)),
      ...P(1, delayed ? i(seq) : choose(ne(G(23), i(1)), G(23), i(seq))),
      ...If(ne(G(23), i(1)), [...P(17, i(1)), ...P(16, i(0))], P(16, i(pc & 2 ? 0 : word2 + 1))),
    );
  } else {
    out.push(
      ...P(7, i(1)),
      ...P(1, choose(ne(G(18), i(1)), G(18), i(seq))),
      ...P(16, pc & 2 ? i(0) : choose(eq(G(18), i(1)), i(word2 + 1), i(0))),
    );
  }
  // A sequential instruction cannot close an idle loop unless it is
  // the delay slot. A non-delayed conditional has a constant target.
  const inspect = [...flush([1, 2, 3, 5, 6]), ...stop(call(1, i(0)))];
  if (!branch) {
    const close = bo(bo(i(pc), sub, G(18)), 73, i(65));
    out.push(...If(bo(close, and, bo(ne(i(pc), G(18)), and, ne(i(1), G(18)))), inspect));
  } else if (!delayed) {
    const back = pc + 4 + ((w << 24) >> 24) * 2;
    if (back < pc && pc - back <= 64) out.push(...If(ne(G(23), i(1)), inspect));
  }
  out.push(
    ...inc(
      8,
      bus
        ? [
            ...G(31),
            4,
            I,
            ...(mem ? [...delayedTransfer, 4, I, ...call(1, G(7)), 5, ...W(25), 11] : call(1, G(7))),
            5,
            ...G(7),
            11,
          ]
        : G(7),
    ),
    ...stop(bo(W(8), 79, W(9))),
  );

  if (bus) {
    // Writes only update cache data on hits. Revalidate on a possibly
    // matching set, cache fills or unknown side effects.
    let invalidate = G(31);
    if (kind === 3) invalidate = eq(M(G(9), 0x3f0), i(pc & 0x3f0));
    if (kind === 2 || kind === 6) invalidate = bo(G(31), and, not(M(G(9), 0x20000000)));
    out.push(...invalidate, 13, 7 - ((pc & 15) >>> 1));
  }
  if (!branch) out.push(...ne(G(18), i(1)), 13, 7 - ((pc & 15) >>> 1));
  else if (!delayed) out.push(...ne(G(23), i(1)), 13, 7 - ((pc & 15) >>> 1));
  return out;
}
// Compile a straight-line group at its leader. Retain precise single-instruction
// paths for interior entry, pending branches and short budgets.
function unit(base, j, ops, touch) {
  const pc = base + 2 * j;
  const fallback = step(pc, ops[3 * j], ops[3 * j + 1], ops[3 * j + 2], (ops[3 * j + 3] ?? 0) & 65535, touch);
  const body = [];
  let elapsed = 0,
    prev = 0,
    n = 0,
    last = 0,
    hazard;
  for (let z = j; z < 8; z++) {
    const [packed, lower, upper] = ops.slice(3 * z, 3 * z + 3);
    if (packed >>> 16 !== 1) break;
    const run = scalar(packed & 65535);
    if (!run) break;
    const b = BigInt(lower) | (BigInt(upper) << 32n),
      uses = Number(b & 131071n),
      forward = Number((b >> 17n) & 131071n);
    const dst = (upper >>> 2) & 31,
      clocks = (upper >>> 8) & 15;
    if (!clocks || clocks !== ((upper >>> 12) & 15)) break;
    if (!n)
      hazard =
        uses || forward
          ? not(
              not(
                uses === forward ? M(W(12), uses) : choose(hi(W(12), 31), M(W(12), forward), M(W(12), uses)),
              ),
            )
          : i(0);
    last = clocks + Number(Boolean(prev & (prev < 0 ? forward : uses)));
    elapsed += last;
    prev = dst < 17 ? (1 << dst) | (upper & 128 ? 0x80000000 : 0) : 0;
    body.push(...run);
    n++;
  }
  if (n < 2 || (j > 0 && ops[3 * j - 3] >>> 16 === 1 && n < 5)) return fallback;
  const seq = pc + 2 * n;
  const keep = seq & 2 ? (ops[(j + n) * 3] & 65535) + 1 : 0;
  const guard =
    pc & 2 ? bo(slot, or, bo(ne(W(16), i(0)), and, ne(W(16), i((ops[j * 3] & 65535) + 1)))) : slot;
  const fits = bo(A(W(8), i(elapsed)), 73, W(9));
  return [
    ...If(bo(not(guard), and, fits), [
      ...V(6, A(i(elapsed), hazard)),
      ...touch,
      ...body,
      ...P(1, i(seq)),
      ...inc(10, i(n)),
      ...inc(11, G(6)),
      ...P(15, i(last)),
      ...P(13, i(0)),
      ...P(12, i(prev)),
      ...P(16, i(keep)),
      ...inc(8, G(6)),
      ...P(27, bo(W(8), sub, i(last))),
      ...stop(bo(W(8), 79, W(9))),
      12,
      n,
    ]),
    ...fallback,
  ];
}

function stageScalar(w, R, D, W, P) {
  const n = (w >> 8) & 15,
    m = (w >> 4) & 15;
  let next = 32;
  const code = [],
    dirty = new Set();
  const reg = Array.from({ length: 17 }, (_, n) => ({
    get src() {
      return n === 16 ? W(2) : R(n);
    },
  }));
  const put = (n, v) => {
    reg[n] = v;
    dirty.add(n);
  };
  function op(id, a, b) {
    if (a.k !== undefined && (!b || b.k !== undefined)) {
      return C(fn[id](a.k, b?.k));
    }
    if (b?.k === 0 && [106, 107, 114, 115, 116, 117, 118].includes(id)) return a;
    if (id === 113 && b?.k === -1) return a;
    if (a === b && (id === 107 || id === 115)) return C(0);
    return { id, a, b };
  }
  const plus = (a, b) => op(add, a, b),
    mask = (a, k) => op(and, a, C(k)),
    t = (v) => put(16, op(or, mask(reg[16], -2), v));

  const emit = (v) => {
    if (v.k !== undefined) return i(v.k);
    if (v.j !== undefined) return get(v.j);
    const part = v.src ?? [...emit(v.a), ...(v.b ? emit(v.b) : []), v.id];
    v.j = next++;
    code.push(...part, ...set(v.j));
    return get(v.j);
  };
  function alu(w, n, m) {
    const a = reg[n],
      b = reg[m],
      imm = C((w << 24) >> 24),
      lo = w & 255;
    if (w === 9) return true;
    if (w === 8 || w === 24) {
      t(C(w >> 4));
      return true;
    }
    if (w === 25) {
      put(16, mask(reg[16], ~769));
      return true;
    }
    if (w >> 12 === 14) {
      put(n, imm);
      return true;
    }
    if (w >> 12 === 7) {
      put(n, plus(a, imm));
      return true;
    }
    if (w >> 8 === 136) {
      t(op(70, reg[0], imm));
      return true;
    }
    if (w >> 8 >= 200 && w >> 8 <= 203) {
      const f = (w >> 8) & 3,
        v = op([and, and, xor, or][f], reg[0], C(lo));
      if (f === 0) t(op(69, v));
      else put(0, v);
      return true;
    }
    if ((w & 0xf0ff) === 0x29) {
      put(n, mask(reg[16], 1));
      return true;
    }
    if (w >> 12 === 4) {
      if (lo === 16) {
        put(n, plus(a, C(-1)));
        t(op(69, reg[n]));
        return true;
      }
      if (lo === 17 || lo === 21) {
        t(op(lo === 17 ? 78 : 74, a, C(0)));
        return true;
      }
      if ([8, 9, 24, 25, 40, 41].includes(lo)) {
        put(n, op(lo & 1 ? shr : shl, a, C([2, 8, 16][lo >> 4])));
        return true;
      }
      if ([0, 1, 32, 33, 4, 5, 36, 37].includes(lo)) {
        const right = lo & 1,
          out = right ? mask(a, 1) : op(shr, a, C(31));
        const incoming = lo & 4 ? (lo & 32 ? mask(reg[16], 1) : out) : C(0);
        put(
          n,
          right
            ? op(or, op(lo === 33 ? sar : shr, a, C(1)), op(shl, incoming, C(31)))
            : op(or, op(shl, a, C(1)), incoming),
        );
        t(out);
        return true;
      }
    }
    switch (w & 0xf00f) {
      case 0x6003:
        put(n, b);
        break;
      case 0x600c:
        put(n, mask(b, 255));
        break;
      case 0x600d:
        put(n, mask(b, 65535));
        break;
      case 0x600e:
        put(n, op(192, b));
        break;
      case 0x600f:
        put(n, op(193, b));
        break;
      case 0x6007:
        put(n, op(xor, b, C(-1)));
        break;
      case 0x600b:
        put(n, op(sub, C(0), b));
        break;
      case 0x6008:
        put(n, op(or, mask(b, -65536), op(or, op(shl, mask(b, 255), C(8)), mask(op(shr, b, C(8)), 255))));
        break;
      case 0x6009:
        put(n, op(or, op(shl, b, C(16)), op(shr, b, C(16))));
        break;
      case 0x200d:
        put(n, op(or, op(shr, a, C(16)), op(shl, b, C(16))));
        break;
      case 0x300c:
        put(n, plus(a, b));
        break;
      case 0x3008:
        put(n, op(sub, a, b));
        break;
      case 0x3000:
        t(op(70, a, b));
        break;
      case 0x3002:
        t(op(79, a, b));
        break;
      case 0x3003:
        t(op(78, a, b));
        break;
      case 0x3006:
        t(op(75, a, b));
        break;
      case 0x3007:
        t(op(74, a, b));
        break;
      case 0x2008:
        t(op(69, op(and, a, b)));
        break;
      case 0x2009:
        put(n, op(and, a, b));
        break;
      case 0x200a:
        put(n, op(xor, a, b));
        break;
      case 0x200b:
        put(n, op(or, a, b));
        break;
      default:
        return false;
    }
    return true;
  }

  if (!alu(w, n, m)) return null;
  const vals = Array.from(dirty).map((k) => [k, emit(reg[k])]);
  for (const [k, v] of vals) code.push(...(k === 16 ? P(2, v) : D(k, v)));
  if (next > 80) throw Error("scalar locals");
  return code;
}
// One translated loop body, from the target to the delayed jump, with a
// single deadline test and no memory accesses or intervening event points.
let compiledLines = new Map();
function kernel(base, ops, touch) {
  const out = [];
  for (let j = 0; j < 8; j++) {
    const start = base + j * 2;
    const body = [],
      checks = [],
      effects = [],
      lines = new Map(),
      dirty = new Set();
    const delta = Array(16).fill(0);
    let current;
    const written = (k, v) => {
      if (k < 16) delta[k] += current >>> 12 === 7 ? (current << 24) >> 24 : NaN;
      dirty.add(k);
      return V(81 + k, v);
    };
    const put = (k, v) => {
      if (k !== 2) throw Error("bad scalar destination");
      return written(16, v);
    };
    let ticks = 0,
      n = 0,
      last = 0,
      edge = false,
      done = false;
    for (let pc = start; ; pc += 2) {
      const addr = pc & -16,
        r = compiledLines.get(addr);
      if (!r) break;
      const at = 3 * ((pc >> 1) & 7),
        w = r[at] & 65535,
        k = r[at] >>> 16,
        z = r[at + 2];
      const st = (z >>> 8) & 15;
      if (!st || st !== ((z >>> 12) & 15) || ((z >>> 2) & 31) < 17) break;
      const delayed = edge;
      if (k === 1) {
        current = w;
        const code = stageScalar(
          w,
          (a) => G(81 + a),
          written,
          (a) => G(97),
          put,
        );
        if (!code) break;
        body.push(...code);
      } else if (!edge && k === 4 && w >>> 12 === 10 && pc + 4 + ((w << 20) >> 20) * 2 === start) edge = true;
      else break;
      lines.set(addr, r);
      ticks += st;
      last = st;
      n++;
      if (delayed) {
        done = true;
        break;
      }
    }
    if (!done || n < 3 || ticks > 128) continue;
    const [stride, tags, data] = parts;
    let way = 98;
    for (const [addr, r] of lines) {
      const idx = (addr >>> 4) & 63;
      if (addr !== base) {
        const code = [];
        for (let i = 0; i < 8; i++) {
          const w = r[3 * i];
          code.push((w >>> 8) & 255, w & 255);
        }
        const v = new DataView(Uint8Array.from(code).buffer);
        const mismatch = (j) => bo(L32(G(12), data + 4 * j), xor, i(v.getInt32(j * 4, true)));
        const guard = (c) => [...c, 13, 0];
        checks.push(
          ...V(12, A(W(19), i(idx * stride))),
          ...V(way, simd(G(12), tags, i((addr & 0x1ffffc00) | 4))),
          ...guard(eq(G(way), i(32))),
          ...V(12, A(G(12), lo(G(way), 4))),
          ...guard(bo(bo(mismatch(0), or, mismatch(1)), or, bo(mismatch(2), or, mismatch(3)))),
        );
        effects.push(...lru(A(W(20), i(idx)), G(way++)));
      } else effects.push(...touch);
    }
    if (way > 116) continue;
    const commit = [...dirty].flatMap((k) => (k === 16 ? P(2, G(97)) : D(k, G(81 + k))));
    const fits = not(gt(A(W(8), i(ticks)), W(9)));
    const idle = 2 * (n - 1) <= 64;
    // A nonzero constant induction delta cannot wrap around to its
    // starting value within a relaxed slice (256 clocks). No intermediate branch
    // head could match. Publish the initial and final heads only.
    const injective = delta.some((x) => Number.isFinite(x) && x !== 0);
    const observe = [...commit, ...flush([1, 2, 3, 5, 6]), ...If(call(1, i(0)), [...P(8, W(27)), 15])];
    const check = injective
      ? If(bo(G(116), or, gt(A(W(8), i(2 * ticks)), W(9))), [...V(116, i(0)), ...observe])
      : observe;
    const read = Array.from({ length: 17 }, (_, k) => V(81 + k, k === 16 ? W(2) : R(k))).flat();
    // The LRU update for each instruction line is idempotent. No data access
    // or intervening device boundary can change any way during the loop.
    out.push(
      2,
      64,
      ...ne(W(1), i(start)),
      13,
      0,
      ...slot,
      13,
      0,
      ...W(12),
      13,
      0,
      ...W(16),
      13,
      0,
      ...not(fits),
      13,
      0,
      ...checks,
      ...effects,
      ...read,
      ...V(116, i(1)),
      ...P(13, i(0)),
      ...P(15, i(last)),
      ...P(17, i(1)),
      3,
      64,
      ...body,
      ...inc(10, i(n)),
      ...inc(11, i(ticks)),
      ...P(27, A(W(8), i(ticks - last))),
      ...(idle ? check : []),
      ...inc(8, i(ticks)),
      ...fits,
      13,
      0,
      11,
      ...(idle ? [] : commit),
      ...stop(bo(W(8), 79, W(9))),
      11,
    );
  }
  return out;
}

// Form a hot path from each code line, following statically known branches.
// A checkpoint describes the next architectural boundary. Only publish it
// for a side exit, callbacks needing an issue time, or a transfer to the dispatcher.
function plan(start, hot) {
  const ops = [],
    seen = new Set();
  let pc = start,
    pending = null,
    resume = null;
  while (!seen.has(pc)) {
    const base = pc & -16,
      line = compiledLines.get(base);
    if (!line || ops.length >= 48) break; // bound code generation, never guest execution
    const j = ((pc & 15) * 3) / 2,
      x = line[j],
      w = x & 65535,
      k = x >>> 16,
      z = line[j + 2];
    const bits = BigInt(line[j + 1]) | (BigInt(z) << 32n);
    const dst = (z >>> 2) & 31;
    const d = {
      pc,
      base,
      line,
      w,
      k,
      uses: Number(bits & 131071n),
      forward: Number((bits >> 17n) & 131071n),
      mask: dst < 17 ? (1 << dst) | (z & 128 ? 0x80000000 : 0) : 0,
      st: (z >>> 8) & 15,
      other: (z >>> 12) & 15,
      slot: pending,
      keep: pc & 2 ? 0 : 1 + (line[j + 3] & 65535),
    };
    seen.add(pc);
    let next = pc + 2;
    if (k === 1) {
      if (!scalar(w)) break;
    } else if (k === 2 || k === 3 || k === 6) {
      if (pending !== null && [9, 13].includes(w >>> 12)) break;
      d.mem = address(w, pc, k);
      if (d.mem[1] > 4) break;
    } else if (k === 4) {
      if (pending !== null) break;
      if (w >>> 12 === 10 || w >>> 12 === 11) {
        pending = pc + 4 + ((w << 20) >> 20) * 2;
        d.delay = pending;
        if (hot && w >>> 12 === 11) resume = pc + 4;
      } else if (hot && [141, 143].includes(w >>> 8)) {
        // Follow a not-taken BT/S or BF/S. A taken branch exits at
        // the slot with the target saved and interrupts inhibited.
        d.delayedCondition = true;
        d.cond = eq(M(W(2), 1), i(w & 512 ? 0 : 1));
        d.target = pc + 4 + ((w << 24) >> 24) * 2;
        d.predict = false;
      } else if (hot?.prediction && (w & 0xf0ff) === 0x400b && compiledLines.has(hot.prediction & -16)) {
        d.external = R((w >> 8) & 15);
        d.delay = pending = hot.prediction;
        resume = pc + 4;
      } else if (w === 11 && resume !== null) {
        // Predict one local return only. Nested calls and writes to PR
        // can always fall back to a checked single step.
        d.external = W(3);
        d.delay = pending = resume;
        resume = null;
      } else if ([137, 139].includes(w >>> 8)) {
        d.cond = eq(M(W(2), 1), i(w & 512 ? 0 : 1));
        d.target = pc + 4 + ((w << 24) >> 24) * 2;
        d.predict = d.target <= pc;
        if (d.predict) next = d.target;
      } else break;
    } else if (k === 5) {
      if ((w & 15) === 15 && w >>> 12 !== 2) break;
      d.mul = true;
    } else break;
    if (d.slot !== null) {
      next = d.slot;
      pending = null;
    }
    ops.push(d);
    pc = next;
  }
  return ops;
}
function regionCode(start, initialTouch, hot) {
  const trace = plan(start, hot);
  if (trace.length < 5) return [];
  const [stride, tags, data] = parts;
  const code = [2, 64, ...ne(W(1), i(start)), 13, 0, ...slot, 13, 0, ...W(16), 13, 0];
  let prev = null,
    cur = start & -16,
    touch = initialTouch,
    touched = false;
  const issue = G(7),
    delay = G(6),
    pcLocal = G(23);
  const exit = (c) => [...c, 13, 0];
  const append = (...xs) => {
    for (const x of xs) code.push(...x);
  };
  const checkpoint = (d, next, retained, extra = 0) => [
    ...P(1, next),
    ...P(16, retained),
    ...P(12, i(d.mask)),
    ...P(7, d.delayedCondition ? pcLocal : i(d.delay ?? 1)),
    ...P(15, bo(A(issue, i(extra)), or, lo(W(13), 10))),
    ...(d.mem ? [] : P(13, i(0))),
  ];
  const deadline = bo(W(8), 79, W(9));
  const idle = [...flush([1, 2, 3, 5, 6]), ...stop(call(1, i(0)))];
  for (const d of trace) {
    const { pc, w, k, mask, uses, forward, base, line, st, other } = d,
      n = (w >> 8) & 15,
      m = (w >> 4) & 15;
    if (cur !== base) {
      const idx = (base >>> 4) & 63;
      const bytes = Array.from(line)
        .filter((_, j) => j % 3 === 0)
        .flatMap((v) => [(v >>> 8) & 255, v & 255]);
      const v = new DataView(Uint8Array.from(bytes).buffer);
      const diff = (j) => bo(L32(G(12), data + 4 * j), xor, i(v.getInt32(4 * j, true)));
      append(
        V(12, A(W(19), i(idx * stride))),
        V(15, simd(G(12), tags, i((base & 0x1ffffc00) | 4))),
        exit(eq(G(15), i(32))),
        V(12, A(G(12), lo(G(15), 4))),
        exit(bo(bo(diff(0), or, diff(1)), or, bo(diff(2), or, diff(3)))),
      );
      cur = base;
      touch = lru(A(W(20), i(idx)), G(15));
      touched = false;
    }
    const hazard = prev
      ? i(+!!(prev.mask & (prev.mask < 0 ? forward : uses)))
      : not(
          not(uses === forward ? M(W(12), uses) : choose(hi(W(12), 31), M(W(12), forward), M(W(12), uses))),
        );
    const states = st === other ? i(st) : choose(M(W(2), 1), i(other), i(st));
    let flags = d.delayedCondition ? 768 : d.delay === undefined ? 0 : 512,
      alias = null;
    // Check the live target before any instruction effects, even LRU.
    if (d.external) append(exit(ne(d.external, i(d.delay))));
    const retain = d.slot !== null || d.delay !== undefined ? i(0) : i(d.keep);
    const next = d.slot ?? pc + 2;
    if (d.mem) {
      const [addr, width, dest, post, pre] = d.mem;
      append(V(9, addr), exit(not(plain(G(9), width, k === 3))));
    }
    const retained =
      prev && pc & 2 && prev.pc + 2 === pc && prev.slot === null && prev.delay === undefined && !prev.predict;
    if (!touched && !retained) {
      append(touch);
      touched = true;
    }
    append(V(8, hazard), V(7, A(states, G(8))));
    if (k === 1) append(scalar(w));
    if (k === 4) {
      if (w >>> 12 === 11 || (w & 0xf0ff) === 0x400b) append(P(3, i(pc + 4)));
      if (d.cond)
        append(V(23, choose(d.cond, i(d.target), i(d.delayedCondition ? 1 : next))), If(d.cond, P(17, i(1))));
      else append(P(17, i(1)));
    }
    if (d.mul) {
      const word = (w & 0xf000) === 0x2000,
        long = !word && [5, 7, 13].includes(w & 15);
      const tail = word ? 2 : long ? 4 : 0;
      append(
        V(20, A(bo(W(11), sub, W(13)), A(G(8), i(long ? 3 : 2)))),
        V(21, choose(gt(W(14), G(20)), W(14), G(20))),
        V(7, A(issue, bo(G(21), sub, G(20)))),
      );
      if (tail) append(P(14, A(G(21), i(tail))));
      if (w === 40) append(P(5, i(0)), P(6, i(0)));
      else if ((w & 15) === 10) {
        append(D(n, W(w & 16 ? 6 : 5)));
        flags = 256;
      } else if (word) {
        const val = (v) => (w & 1 ? [...v, 193] : M(v, 65535));
        append(P(6, bo(val(R(n)), 108, val(R(m)))));
      } else if ((w & 15) === 7) append(P(6, bo(R(n), 108, R(m))));
      else append(acc([...wide(R(n), !!(w & 8)), ...wide(R(m), !!(w & 8)), 126]));
    }
    if (d.mem) {
      const [addr, width, dest, post, pre] = d.mem;
      flags = 2048 | ((w & 0xf0ff) === 0x4022 || k === 6 ? 256 : 0);
      append(V(18, i(d.slot ?? 1)), V(31, i(k === 3 ? 1 : 0)));
      if (k === 3) {
        append(inc(33), writeThrough(G(9), width, dest, [...action(G(9), width, dest, 1, true), 26]));
        if (pre >= 0) append(D(pre, G(9)));
        alias = eq(M(G(9), 0x3f0), i(pc & 0x3f0));
      } else {
        append(V(10, readHit(G(9), width, true)), dest === 17 ? P(3, G(10)) : D(dest, G(10)));
        if (post >= 0) append(D(post, A(G(9), i(width))));
        alias = G(31);
      }
      touched = false;
    }
    const nxt = d.cond && !d.delayedCondition ? pcLocal : i(next);
    append(
      P(27, W(8)),
      inc(10),
      inc(11, issue),
      checkpoint(d, nxt, d.cond ? choose(d.cond, i(0), retain) : retain, flags),
    );
    if (d.slot !== null && next < pc && pc - next <= 64) append(idle);
    if (!d.delayedCondition && d.cond && d.target < pc && pc - d.target <= 64) append(If(d.cond, idle));
    const realDelay = d.mem
      ? [...G(31), 4, I, ...(d.slot === null ? W(25) : call(1, issue)), 5, ...issue, 11]
      : issue;
    append(inc(8, realDelay), stop(deadline));
    if (d.cond) append(exit(d.predict ? not(d.cond) : d.cond));
    if (alias) append(exit(alias));
    prev = d;
  }
  code.push(11);
  return code;
}

function makeLine(base, ops, layout, labels, hot) {
  const [stride, tags, data] = layout;
  parts = layout;
  const setID = (base >>> 4) & 63,
    tag = (base & 0x1ffffc00) | 4;
  const touch = lru(A(W(20), i(setID)), G(15));
  const bytes = [];
  for (let j = 0; j < 8; j++) {
    const w = ops[j * 3] & 65535;
    bytes.push(w >>> 8, w & 255);
  }
  const view = new DataView(Uint8Array.from(bytes).buffer);
  const code = [
    3,
    64,
    ...V(12, A(W(19), i(setID * stride))),
    ...matchWay(G(12), tags, i(tag), 15),
    ...V(12, A(G(12), lo(G(15), 4))),
  ];
  const diff = (j) => bo(L32(G(12), data + 4 * j), xor, i(view.getInt32(4 * j, true)));
  code.push(...If(bo(bo(diff(0), or, diff(1)), or, bo(diff(2), or, diff(3))), [...P(26, i(1)), 15]));
  code.push(...kernel(base, ops, touch));
  code.push(2, 64);
  const callee = hot?.prediction;
  const entries = callee && (callee & -16) === base && callee !== base ? [callee, base] : [base];
  for (const pc of entries) {
    const region = regionCode(pc, touch, hot);
    if (region.length) code.push(...V(113, W(10)), ...region, ...ne(W(10), G(113)), 13, 0);
  }

  for (let j = 0; j < 9; j++) code.push(2, 64);
  code.push(...hi(M(W(1), 14), 1), 14, 8, 0, 1, 2, 3, 4, 5, 6, 7, 8);
  for (let j = 0; j < 8; j++) {
    code.push(11, ...unit(base, j, ops, touch));
  }
  code.push(11, 11, ...V(2, M(W(1), -16)), ...eq(G(2), i(base)), 13, 0, 11);
  const successors = new Set([base + 16]);
  for (let k = 0; k < 8; k++) {
    const w = ops[k * 3] & 65535;
    if (ops[k * 3] >>> 16 !== 4) continue;
    if ([137, 139, 141, 143].includes(w >>> 8))
      successors.add((base + 2 * k + 4 + ((w << 24) >> 24) * 2) & -16);
    if ([10, 11].includes(w >>> 12)) successors.add((base + 2 * k + 4 + ((w << 20) >> 20) * 2) & -16);
  }
  // A return or indirect call can reach any member of this small group.
  if (hot) {
    for (const addr of labels.keys()) successors.add(addr);
  }
  // Direct branches remain guarded by the target's own code and cache tests.
  const block = labels.get(base);
  const t = [];
  for (const x of successors)
    if (x !== base && labels.has(x)) {
      const j = labels.get(x);
      // Jump straight to a later label or use the backward-edge branch table.
      t.push(...If(eq(G(2), i(x)), j > block ? [12, j - block] : [...V(5, i(j)), 12, batch - block]));
    }
  code.push(...t, 12, batch - block);
  return code;
}
let batch = 0;
// One module owns a set of related instruction lines. Branches within
// it are direct. Others read a checked (base, slot) pair and tail-call
// the private link table. The code has i32 locals 0..79, one i64
// accumulator at 80, and scratch registers 81..116.
function build(rows, layout, hot) {
  if (!hot) {
    for (const [addr, data] of rows) compiledLines.set(addr, data);
  }
  batch = rows.length;
  rows.sort((a, b) => a[0] - b[0]);
  const labels = new Map(rows.map(([x], n) => [x, n]));
  const code = [3, 78, I, 1, Q, 36, I, ...V(5, G(1)), ...V(1, W(0)), ...load(loc), 2, 64, 2, 64, 3, 64];
  for (let j = 0; j < batch; j++) code.push(2, 64);
  code.push(...G(5), 14, batch, ...rows.map((_, j) => j), batch + 1);
  for (const [base, words] of rows) code.push(11, ...makeLine(base, words, layout, labels, hot));
  code.push(
    11,
    11,
    ...V(3, A(W(18), lo(M(bo(hi(G(2), 4), xor, hi(G(2), 19)), 32767), 3))),
    ...If(ne(L32(G(3)), G(2)), [15]),
    ...V(4, L32(G(3), 4)),
    11,
    ...flush(loc),
    ...If(G(4), [...CX, ...G(4), 19, 0, 0]),
    11,
  );
  rewrite(code);
  const bodies = [code, ...rows.map((_, n) => [0, ...CX, ...i(n), 18, 2, 11])];
  const binary = new Uint8Array([
    0,
    97,
    115,
    109,
    1,
    0,
    0,
    0,
    ...sec(1, [4, 96, 1, I, 0, 96, 5, I, I, I, I, I, 1, I, 96, 2, I, I, 1, I, 96, 2, I, I, 0]),
    ...sec(
      2,
      [
        5,
        1, 97, 1, 109, 2, 0, 0, // memory
        1, 97, 1, 116, 1, 112, 0, 0, // links
        1, 97, 1, 114, 0, 1, // access
        1, 97, 1, 104, 0, 2, // inspect
        1, 97, 1, 99, 3, I, 1, // mutable call target hint
      ],
    ),
    ...sec(3, [batch + 1, 3, ...rows.map(() => 0)]),
    ...sec(7, [batch, ...rows.flatMap((_, k) => [1, 65 + k, 0, ...U(3 + k)])]),
    ...sec(10, [batch + 1, ...bodies.flatMap(seg)]),
  ]);

  return new WebAssembly.Module(binary);
}
function deliver(job, send) {
  if (job.hot) {
    // A newer version may have reached this worker while the old one
    // was still installed. Never roll back the compiler's line map.
    const stale = job.rows.some(([pc, ops]) => !compiledLines.get(pc)?.every((v, j) => v === ops[j]));
    if (stale) send({ hot: true, rows: [] });
    else send({ hot: true, rows: job.rows, module: build(job.rows, job.layout, job) });
    return;
  }
  // Recompile preceding leaders when the missing continuation arrives.
  const previous = new Map();
  for (const [addr] of job.rows)
    for (let p = addr - 16; compiledLines.has(p) && addr - p <= 256; p -= 16) {
      if (previous.has(p)) break;
      const data = compiledLines.get(p);
      if (![0, 3, 6, 9, 12, 15, 18, 21].some((j) => data[j] >>> 16 === 1)) break;
      previous.set(p, data);
    }
  for (const [addr] of job.rows) previous.delete(addr);
  const module = build(job.rows, job.layout);
  send({ module, rows: job.rows });
  const affected = [];
  for (const [addr, ops] of previous) {
    parts = job.layout;
    if (kernel(addr, ops, []).length) affected.push([addr, ops]);
  }
  while (affected.length) {
    const rows = affected.splice(0, 12);
    send({ module: build(rows, job.layout), rows });
  }
}
const linkLimit = 4096; // slot zero is the interpreter exit
let links = null,
  targets = [];
// Recompile a bounded set of frequently linked lines together. Sample
// one in sixteen windows. Sparse addresses never reach the second tier.
let profile, callTarget;
function regroup(p) {
  const hot = Array.from(done)
    .filter(([pc, x]) => p.hits[x.id] >= 48 && !busy.has(pc))
    .sort((a, b) => p.hits[b[1].id] - p.hits[a[1].id])
    .slice(0, 14);
  p.hits.fill(0);
  const prediction = p.votes > 32 && done.has(p.likely & -16) ? p.likely : 0;
  p.votes = 0;
  if (hot.length < 2 || p.awaiting) return;
  const rows = hot.map(([pc, x]) => [pc, x.ops]).sort((a, b) => a[0] - b[0]);
  const key = rows.map(([pc]) => pc).join(",");
  // A successful inlined call stops writing most of the hints. Do not
  // rebuild a stable group just because a later sample saw fewer calls.
  if (p.last?.key === key) return;
  p.last = { key, prediction };
  p.awaiting = true;
  compiler.postMessage({ hot: true, rows, layout: p.layout, prediction });
}
function runRegion(id, ptr) {
  if (failed) return;
  targets[id]?.(ptr);
  if (!profile) return;
  try {
    const phase = profile.calls++ & 65535;
    if (phase < 4096) {
      profile.hits[id]++;
      // No references to the CPU or linear memory escape a call. The
      // private global is only a hint, never a host dispatch address.
      const pc = callTarget.value >>> 0;
      callTarget.value = 0;
      // Majority vote with constant storage. Even a stale or minority
      // candidate must pass the same register and instruction checks.
      if (pc) {
        if (!profile.votes) profile.likely = pc;
        profile.votes += profile.likely === pc ? 1 : -1;
      }
      if (phase === 4095) regroup(profile);
    }
    if (profile.awaiting && (phase & 127) === 0) receive?.();
  } catch {
    disable();
  }
}
let pending = new Map(),
  done = new Map(),
  busy = new Set(),
  age = 0,
  owner,
  compiler,
  receive,
  failed = false;
function install(message, api) {
  const { mem, table, access, inspect } = api,
    { module, rows } = message;
  if (table !== owner) return;
  if (message.hot) {
    profile.awaiting = false;
    const stale = ([pc, ops]) => busy.has(pc) || !done.get(pc)?.ops.every((v, j) => v === ops[j]);
    if (!rows.length || rows.some(stale)) {
      profile.last = null;
      return;
    }
  }
  const n = rows.length;
  const missing = rows.filter(([k]) => !done.has(k)).length;
  if (links.length + missing > linkLimit) {
    for (const [base] of rows) busy.delete(base);
    return;
  }
  const f = new WebAssembly.Instance(module, {
    a: { m: mem, c: callTarget, t: links, r: table.get(access), h: table.get(inspect) },
  }).exports;
  let next = missing ? links.grow(missing) : 0;
  for (let j = 0; j < n; j++) {
    const id = done.get(rows[j][0])?.id ?? next++;
    targets[id] = f[String.fromCharCode(65 + j)];
    links.set(id, targets[id]);
    done.set(rows[j][0], { ops: rows[j][1], id });
    busy.delete(rows[j][0]);
  }
}
function disable() {
  failed = true;
  compiler?.terminate();
  compiler = null;
  receive = null;
  pending.clear();
  busy.clear();
  done.clear();
  targets = [];
  profile = null;
  callTarget = null;
  links = null;
}
function attach(api) {
  const probe = new Uint8Array([
    0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 3, 3, 2, 0, 0, 10, 9, 2, 2, 0, 11, 4, 0, 18, 0, 11,
  ]);
  if (!WebAssembly.validate(probe)) throw new Error("Tail calls unavailable");
  const url = new URL(import.meta.url);

  if (graphThread) {
    const { Worker, MessageChannel, receiveMessageOnPort } = graphThread;
    const { port1, port2 } = new MessageChannel();
    compiler = new Worker(url, { workerData: { regionCompiler: true, port: port2 }, transferList: [port2] });
    compiler.on("error", disable);
    compiler.unref();
    port1.unref();
    receive = () => {
      for (let v; (v = receiveMessageOnPort(port1)); ) install(v.message, api);
    };
  } else {
    compiler = new Worker(url, { type: "module", name: "saturn-sh2-compiler" });
    compiler.onmessage = ({ data }) => {
      if (!failed)
        try {
          install(data, api);
        } catch {
          disable();
        }
    };
    compiler.onerror = (event) => {
      event.preventDefault();
      disable();
    };
  }
}
// JS receives borrowed views. Copy each admitted line before queuing it.
// A late install only changes a slot. All targets check tags and contents
// before issue, including when two machines have different code at a PC.
function compileRegion(mem, table, base, ops, layout, access, inspect) {
  if (failed) return 0xffffffff;
  if (owner !== table) {
    compiler?.terminate();
    pending = new Map();
    done = new Map();
    busy = new Set();
    owner = table;
    age = 0;
    targets = [];
    try {
      callTarget = new WebAssembly.Global({ value: "i32", mutable: true }, 0);
      profile = {
        layout: layout.slice(),
        hits: new Uint16Array(linkLimit),
        // Start outside the sampling window. A short burst can pay
        // for single lines but rarely amortizes a second compilation.
        calls: 4096,
        last: null,
        awaiting: false,
        votes: 0,
        likely: 0,
      };
      links = new WebAssembly.Table({ initial: 1, maximum: linkLimit, element: "anyfunc" });
      attach({ mem, table, access, inspect });
    } catch {
      disable();
      return 0;
    }
  }
  try {
    receive?.();
  } catch {
    disable();
    return 0;
  }
  if (failed) return 0xffffffff;
  const cached = done.get(base);
  if (cached && cached.ops.every((v, j) => v === ops[j])) return cached.id;
  if (busy.has(base) || busy.size >= 192) return 0;
  // Reserve room before sending new addresses. A replacement, a warm
  // lookup after a map collision or a queued line consumes no extra slot.
  if (!cached && !pending.has(base) && done.size + busy.size + pending.size >= linkLimit - 1) return 0;
  pending.set(base, ops.slice());
  if (++age < 32 && pending.size < 8) return 0;
  const rows = Array.from(pending);
  pending.clear();
  age = 0;
  for (const [a] of rows) busy.add(a);
  try {
    compiler.postMessage({ rows, layout: layout.slice() });
  } catch {
    disable();
  }
  return 0;
}
// The emitter uses return as a temporary marker for a side exit. Replace
// it with a branch to the common register spill, respecting block nesting.
// Skip variable-length operands so a literal byte cannot be mistaken for
// an opcode. Refuse unsupported encodings and let playback interpret.
function rewrite(code) {
  let p = 7,
    depth = 0;
  const z = [];
  const advance = () => {
    while (code[p++] & 128) {}
  };
  while (p < code.length) {
    const at = p,
      op = code[p++];
    if (op === 15) {
      if (!depth) throw Error("exit depth");
      z.push([at, depth - 1]);
    } else if (op === 2 || op === 3 || op === 4) {
      p++;
      depth++;
    } else if (op === 11) depth--;
    else if (op === 14) {
      let n = code[p++];
      for (let j = 0; j <= n; j++) advance();
    } else if (op === 253) {
      const sub = code[p];
      advance();
      if (sub === 0) {
        advance();
        advance();
      }
    } else if (op === 19 || (op >= 40 && op <= 62)) {
      advance();
      advance();
    } else if ([12, 13, 16, 32, 33, 34, 36, 65, 66].includes(op)) advance();
    else if (op !== 5 && op !== 26 && op !== 27 && op < 69) throw Error("unexpected encoding " + op);
  }
  if (depth !== -1) throw Error("nesting " + depth);
  let at = code.length,
    write = at + z.length;
  code.length = write;
  for (let j = z.length - 1; j >= 0; --j) {
    const [p, n] = z[j];
    if (n > 127) throw Error("branch range");
    while (at > p + 1) code[--write] = code[--at];
    --at;
    code[--write] = n;
    code[--write] = 12;
  }
  if (at !== write) throw Error("rewrite");
}

let graphThread;
if (typeof process !== "undefined" && process.versions?.node) {
  const wt = await import("node:worker_threads");
  if (!wt.workerData?.regionCompiler) graphThread = wt;
  else wt.parentPort.on("message", (job) => deliver(job, (data) => wt.workerData.port.postMessage(data)));
} else if (
  typeof WorkerGlobalScope !== "undefined" &&
  self instanceof WorkerGlobalScope &&
  self.name === "saturn-sh2-compiler"
) {
  self.onmessage = ({ data }) => deliver(data, (answer) => self.postMessage(answer));
}
