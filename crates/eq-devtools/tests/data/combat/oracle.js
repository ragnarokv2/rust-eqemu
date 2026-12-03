// runs the unmodified utils/combat-sim/app.js with a stand-in for angular and scripted Math.random
const fs = require('fs');
const src = fs.readFileSync(process.argv[2], 'utf8');
let ctrl;
const angular = { module: () => ({ controller: (n, f) => { ctrl = f; } }), isDefined: v => v !== undefined };
new Function('angular', 'console', src)(angular, { log() {} });
function round(offense, mitigation, r1, r2) {
  let tick;
  const scope = { $on() {} };
  const interval = f => { tick = f; return 1; };
  interval.cancel = () => {};
  ctrl(scope, interval);
  scope.offense = offense; scope.mitigation = mitigation;
  scope.start();
  const rs = [r1, r2]; let i = 0; const old = Math.random;
  Math.random = () => rs[i++];
  let out;
  try {
    tick();
    const hit = scope.data[0].values.filter(v => v.value !== 0);
    out = hit.length === 1 && hit[0].value === 1 ? String(hit[0].label) : (hit.length === 0 ? 'none' : 'odd');
  } catch (e) { out = 'none'; }
  Math.random = old;
  if (i !== 2) throw new Error('random calls: ' + i);
  return out;
}
const stats = [0, 1, 5, 20, 100, 100.5, 250, 1000, -3, -5, -5.5, -10, -20, 0.5, 7.25, 1e8, 3e9, 4e22, -1e8];
const rs = [0, 1e-9, 0.125, 0.25, 0.2500001, 0.375, 0.5, 0.5000001, 0.75, 0.7500001, 0.9, 0.999999];
const lines = ['# round: offense mitigation, then one result for each pair (r1, r2) of the list of randoms, r1 outer'];
lines.push('randoms ' + rs.join(' '));
for (const o of stats) for (const m of stats) {
  const res = [];
  for (const a of rs) for (const b of rs) res.push(round(o, m, a, b));
  lines.push('round ' + o + ' ' + m + ' ' + res.join(','));
}
const xs = [0, -0, 0.5, -0.5, 1, -1, 19.99, 20, 105.25, 1e-6, 9.99e-7, 2e-7, -2e-7, 5e-7, 1.5e-10, 1e20, 999999999999999900000, 1e21, 1.5e21, 4e22, -7.3e25, 123456789.75, -123456789.75, Infinity, -Infinity, NaN, 4.9e-324, 1.7976931348623157e308];
for (const x of xs) lines.push('parseint ' + x + ' ' + parseInt(x));
process.stdout.write(lines.join('\n') + '\n');
