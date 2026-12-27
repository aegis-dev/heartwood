// The interface's pure functions. Run: node --test tests/*.mjs
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readableDate, shortYear, yearOf } from '../ui/dates.js';
import { NODE_H, NODE_W, buildFamilies, computeLayout } from '../ui/layout.js';
import { pathMixer } from '../ui/motion.js';
import { hiddenKin, kinOf, mainLine, visiblePeople } from '../ui/visible.js';

const person = (id, parents = [], partners = []) => ({ id, name: id, parents, partners });

function checkLayout(name, list, { tidy = false } = {}) {
  const people = new Map(list.map((p) => [p.id, p]));
  const l = computeLayout(people, list[0].id);
  assert.equal(l.nodes.size, people.size, `${name}: everyone is placed`);
  const cards = [...l.nodes.values()];
  cards.forEach((a, i) => {
    assert.ok(Number.isFinite(a.x) && Number.isFinite(a.y), `${name}: finite position`);
    for (const b of cards.slice(0, i)) {
      assert.ok(a.y !== b.y || Math.abs(a.x - b.x) >= NODE_W - 0.01, `${name}: cards overlap`);
      assert.ok(a.y === b.y || Math.abs(a.y - b.y) >= NODE_H, `${name}: rows overlap`);
    }
  });
  if (!tidy) return;
  const families = buildFamilies(people);
  for (const f of families) {
    const [a, b] = f.parents.map((p) => l.nodes.get(p));
    if (b) {
      assert.equal(a.y, b.y, `${name}: partners share a row`);
      assert.ok(Math.abs(a.x - b.x) < NODE_W * 1.5, `${name}: partners are neighbours`);
    }
    for (const c of f.children) assert.ok(l.nodes.get(c).y > a.y, `${name}: child below parents`);
  }
  const runs = families.filter((f) => f.children.length).map((f) => {
    const xs = f.children.map((c) => l.nodes.get(c).x);
    return { y: l.nodes.get(f.children[0]).y, from: Math.min(...xs), to: Math.max(...xs) };
  });
  runs.forEach((r, i) => runs.slice(0, i).forEach((q) =>
    assert.ok(r.y !== q.y || r.to < q.from || q.to < r.from, `${name}: sibling groups interleave`)));
}

test('layout', () => {
  const p = person;
  checkLayout('single person', [p('1')]);
  checkLayout('unconnected people', [p('1'), p('2'), p('3', ['2'])]);
  checkLayout('partners without children', [p('1', [], ['2']), p('2', [], ['1'])], { tidy: true });
  checkLayout('three marriages', [p('1', ['2', '3']), p('2'), p('3'), p('4'), p('5'), p('6', ['2', '4']), p('7', ['2', '5'])]);
  checkLayout('cousins', [p('1', ['3', '4']), p('2', ['5', '6']), p('3', ['7', '8']), p('4'), p('5', ['7', '8']), p('6'), p('7'), p('8')], { tidy: true });
  checkLayout('cousins marry', [p('1', ['3', '4']), p('3', ['5', '6']), p('4', ['7', '8']), p('5', ['9', '10']), p('6'), p('7', ['9', '10']), p('8'), p('9'), p('10')]);
  checkLayout('uncle marries niece', [p('1', ['2', '3']), p('2', ['5', '6']), p('3', ['4']), p('4', ['5', '6']), p('5'), p('6')]);
  checkLayout('corrupt: own ancestor', [p('1', ['2']), p('2', ['1']), p('3', ['3'])]);
});

test('remarriages across several families do not blow the tree up sideways', () => {
  const list = [];
  for (let i = 0; i < 40; i++) {
    const [a, b, c, d] = [1, 2, 3, 4].map((n) => String(i * 4 + n));
    const up = ((i * 7) % (i - 1)) * 4;
    list.push(person(a, i > 2 ? [String(up + 1), String(up + 2)] : []), person(b, [], [a, c]),
      person(c, i > 5 ? [String((i - 4) * 4 + 3)] : []), person(d, [c, b]));
  }
  const l = computeLayout(new Map(list.map((x) => [x.id, x])), '1');
  assert.ok(l.width < Math.max(...l.rows.map((r) => r.ids.length)) * 184 * 5);
});

test('who is shown when', () => {
  // me, my parents, my aunt with partner and cousin, grandparents, my child with partner,
  // grandfather's other partner and their child
  const kin = kinOf([
    { parents: ['dad', 'mum'], children: ['me'] },
    { parents: ['grandpa', 'grandma'], children: ['dad', 'aunt'] },
    { parents: ['uncle', 'aunt'], children: ['cousin'] },
    { parents: ['me'], children: ['child'] },
    { parents: ['child', 'inlaw'], children: [] },
    { parents: ['grandpa', 'other'], children: ['half'] },
  ]);
  const same = (set, ...ids) => assert.deepEqual([...set].sort(), ids.sort());
  const main = mainLine('me', kin);
  same(main, 'me', 'dad', 'mum', 'grandpa', 'grandma', 'child', 'inlaw');
  same(visiblePeople(main, new Set(), null, kin), ...main);
  same(hiddenKin('dad', main, main, kin), 'aunt', 'half');
  same(hiddenKin('grandpa', main, main, kin), 'other');
  const open = visiblePeople(main, new Set(['dad']), null, kin);
  same(open, ...main, 'aunt', 'half');
  same(hiddenKin('aunt', open, main, kin), 'uncle', 'cousin');
  const cousin = visiblePeople(main, new Set(), 'cousin', kin);
  assert.ok(['aunt', 'uncle', 'cousin'].every((id) => cousin.has(id)), 'a cousin comes with the link to the main line');
  assert.equal(mainLine('a', kinOf([{ parents: ['a'], children: ['b'] }, { parents: ['b'], children: ['a'] }])).size, 2, 'loops end');
});

test('connectors in motion', () => {
  const mixed = pathMixer('M10 0V20q0 8 8 8H50', 'M20 0V40q0 8 -8 8H-50.5');
  assert.equal(mixed(1), 'M20 0V40q0 8 -8 8H-50.5');
  assert.equal(mixed(0.5), 'M15 0V30q0 8 0 8H-0.25');
  assert.equal(pathMixer('M0 0V1', 'M0 0H1'), null);
});

test('dates', () => {
  for (const [date, year] of [
    ['15 JUL 1995', 1995], ['BET 1890 AND 1899', 1890], ['ABT 850', 850], ['11 FEB 1699/00', 1699], ['44 BCE', -44],
    ['100 B.C.', -100], ['@#DJULIAN@ 25 DEC 1899', 1899], ['HEBREW 2 TVT 5758', 1997], ['FRENCH_R 11 NIVO 6', 1797],
    ['INT 1900 (about 12 years old)', 1900], ['(unknown)', null], ['', null], ['1995-07-15', 1995], ['15 JUL', null],
  ]) assert.equal(yearOf(date), year, date);
  assert.equal(shortYear('ABT 1902'), 'c. 1902');
  assert.equal(readableDate('BET 1 JAN 1890 AND 1899'), 'between 1 Jan 1890 and 1899');
  assert.equal(readableDate('@#DJULIAN@ 25 DEC 1899'), '25 Dec 1899 (Julian calendar)');
  assert.equal(readableDate('1995-07-15'), '1995-07-15');
});
