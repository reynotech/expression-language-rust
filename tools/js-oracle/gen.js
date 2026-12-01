// Generates tests/fixtures/js_ops.expected.json: every JavaScript operator of
// the TypeScript expression language applied to a pool of JS values, evaluated
// with the real JS operators (like BinaryNode / UnaryNode do).
//
//   node tools/js-oracle/gen.js
//
// File: {pool, cases}; a case is [expression, a index, b index|null, outcome]
// with outcome {ok: tagged} or {error: message}. Values are tagged: {t:"null"} {t:"bool",v} {t:"num",v:"<String(n)>"|"-0"}
// {t:"string",v} {t:"array",v:[...]} {t:"object"}.
const fs = require('fs');
const path = require('path');

// Each entry builds a fresh value, so two arrays/objects never share identity.
const pool = [
  () => null,
  () => true,
  () => false,
  () => 0,
  () => -0,
  () => 1,
  () => -1,
  () => 2,
  () => 7,
  () => 0.5,
  () => 1e21,
  () => NaN,
  () => Infinity,
  () => -Infinity,
  () => '',
  () => '0',
  () => '1',
  () => 'abc',
  () => ' 1 ',
  () => '1e3',
  () => '0x10',
  () => [],
  () => [1],
  () => [1, 2],
  () => ['a'],
  () => ({}),
];

function tag(v) {
  if (v === null) return { t: 'null' };
  switch (typeof v) {
    case 'boolean':
      return { t: 'bool', v };
    case 'number':
      return { t: 'num', v: Object.is(v, -0) ? '-0' : String(v) };
    case 'string':
      return { t: 'string', v };
    case 'object':
      return Array.isArray(v) ? { t: 'array', v: v.map(tag) } : { t: 'object' };
  }
  throw new Error('untaggable ' + typeof v);
}

// BinaryNode.pow is Math.pow; `/` and `%` by exactly 0 throw.
const binary = {
  '+': (a, b) => a + b,
  '-': (a, b) => a - b,
  '*': (a, b) => a * b,
  '/': (a, b) => {
    if (b === 0) throw new Error('Division by zero.');
    return a / b;
  },
  '%': (a, b) => {
    if (b === 0) throw new Error('Modulo by zero.');
    return a % b;
  },
  '**': (a, b) => Math.pow(a, b),
  '===': (a, b) => a === b,
  '!==': (a, b) => a !== b,
  '==': (a, b) => a == b,
  '!=': (a, b) => a != b,
  '<': (a, b) => a < b,
  '>': (a, b) => a > b,
  '<=': (a, b) => a <= b,
  '>=': (a, b) => a >= b,
  '|': (a, b) => a | b,
  '&': (a, b) => a & b,
  '^': (a, b) => a ^ b,
  '<<': (a, b) => a << b,
  '>>': (a, b) => a >> b,
};
const unary = {
  '-': (a) => -a,
  '+': (a) => +a,
  '~': (a) => ~a,
  '!': (a) => !a,
  not: (a) => !a,
};

function outcome(fn) {
  try {
    return { ok: tag(fn()) };
  } catch (e) {
    return { error: e.message };
  }
}

// {pool: [tagged values], cases: [[expression, indexOfA, indexOfB|null, outcome]]}
const cases = [];
for (const [op, fn] of Object.entries(binary)) {
  pool.forEach((makeA, i) => {
    pool.forEach((makeB, j) => {
      // fresh values per case: two arrays/objects never share identity
      const [a, b] = [makeA(), makeB()];
      cases.push([`a ${op} b`, i, j, outcome(() => fn(a, b))]);
    });
  });
}
for (const [op, fn] of Object.entries(unary)) {
  pool.forEach((makeA, i) => {
    const a = makeA();
    cases.push([op === 'not' ? 'not a' : `${op}a`, i, null, outcome(() => fn(a))]);
  });
}

const out = process.argv[2] || path.join(__dirname, '..', '..', 'tests', 'fixtures', 'js_ops.expected.json');
fs.writeFileSync(out, JSON.stringify({ pool: pool.map((make) => tag(make())), cases }));
console.log(`${cases.length} cases -> ${out} (node ${process.version})`);
