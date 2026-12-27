// Pure family-tree layout: people in, card positions and connector paths out. No DOM.
//
// 1. generation(): partners share a row, children sit one row below their parents.
// 2. order(): walk outwards from the focus person so that each partner's relatives stay on
//    that partner's side. This is what keeps connectors from crossing.
// 3. position(): repeatedly pull parents and children under each other, without ever
//    changing the order or letting cards overlap.
import { yearOf } from './dates.js';
export const NODE_W = 156;
export const NODE_H = 72;
const COUPLE_GAP = 28;
const SIBLING_GAP = 18;
const FAMILY_GAP = 52;
const NEIGHBOUR_PULL = 0.3;
const LANE_H = 14; // vertical distance between sibling lines that would otherwise overlap
const PAD = 60;
export function buildFamilies(people) {
    const fams = new Map();
    const family = (parents) => {
        const key = [...parents].sort().join('|');
        let f = fams.get(key);
        if (!f)
            fams.set(key, (f = { parents, children: [] }));
        return f;
    };
    for (const p of people.values()) {
        const parents = [...new Set(p.parents)].filter((x) => x != null && x !== p.id && people.has(x));
        if (parents.length)
            family(parents).children.push(p.id);
    }
    for (const p of people.values()) {
        for (const q of p.partners ?? [])
            if (q !== p.id && people.has(q))
                family([p.id, q]);
    }
    const wife = (id) => Number(people.get(id).sex === 'F');
    const born = (id) => yearOf(people.get(id).born) ?? Infinity;
    for (const f of fams.values()) {
        f.parents.sort((a, b) => wife(a) - wife(b)); // husband left, wife right
        // subtracting Infinity from Infinity gives NaN, which falls through to the id
        f.children.sort((a, b) => born(a) - born(b) || (a < b ? -1 : 1));
    }
    return [...fams.values()];
}
export function computeLayout(people, focus) {
    const families = buildFamilies(people);
    const parentFam = new Map();
    const ownFams = new Map();
    for (const f of families) {
        for (const c of f.children)
            parentFam.set(c, f);
        for (const p of f.parents)
            ownFams.set(p, [...(ownFams.get(p) ?? []), f]);
    }
    const partnersOf = (id) => (ownFams.get(id) ?? []).flatMap((f) => f.parents.filter((p) => p !== id));
    // ---------- 1. generations ----------
    const gen = new Map();
    const spread = (start) => {
        const queue = [start];
        gen.set(start, 0);
        for (const id of queue) {
            const g = gen.get(id);
            const visit = (other, value) => {
                if (gen.has(other))
                    return;
                gen.set(other, value);
                queue.push(other);
            };
            for (const q of partnersOf(id))
                visit(q, g);
            for (const p of parentFam.get(id)?.parents ?? [])
                visit(p, g - 1);
            for (const f of ownFams.get(id) ?? [])
                for (const c of f.children)
                    visit(c, g + 1);
        }
        return queue;
    };
    const roots = [focus, ...people.keys()].filter((id) => people.has(id));
    for (const root of roots) {
        if (gen.has(root))
            continue;
        const members = spread(root);
        // Marriages between generations can leave a child level with a parent: push it down.
        // Bounded, so that a corrupt file (someone their own ancestor) cannot hang the page.
        for (let i = 0, changed = true; changed && i < members.length; i++) {
            changed = false;
            for (const id of members) {
                for (const p of parentFam.get(id)?.parents ?? []) {
                    if (gen.get(id) <= gen.get(p)) {
                        gen.set(id, gen.get(p) + 1);
                        changed = true;
                    }
                }
            }
        }
        // unconnected groups share the bottom row with the main family
        const bottom = members.reduce((m, id) => Math.max(m, gen.get(id)), -Infinity);
        for (const id of members)
            gen.set(id, gen.get(id) - bottom);
    }
    // ---------- 2. left-to-right order ----------
    // ponytail: planar for ordinary trees. Cousins on both sides, or in-laws who bring their
    // own ancestors into the middle of a sibling group, may still cross a line. Upgrade
    // path: crossing minimisation (Sugiyama median sweeps) over the rows.
    const rowMap = new Map();
    const rowOf = (id) => {
        const g = gen.get(id);
        if (!rowMap.has(g))
            rowMap.set(g, []);
        return rowMap.get(g);
    };
    const seen = new Set();
    const push = (id) => void rowOf(id).push(id);
    const placeKids = (id) => {
        for (const f of ownFams.get(id) ?? []) {
            for (const c of f.children) {
                if (seen.has(c))
                    continue;
                seen.add(c);
                placeDown(c);
            }
        }
    };
    // a person with their partners and descendants
    const placeDown = (id) => {
        const [first, second, ...rest] = partnersOf(id).filter((q) => !seen.has(q));
        if (second !== undefined) {
            placeKin(second, 'right');
            placeKids(second);
        }
        push(id);
        for (const q of [first, ...rest])
            if (q !== undefined)
                placeKin(q, 'left');
        placeKids(id);
    };
    // further marriages of someone already placed: slot the partner in directly beside them
    const placeExtraPartners = (id, offset) => {
        for (const q of partnersOf(id)) {
            if (seen.has(q))
                continue;
            seen.add(q);
            if (gen.get(q) === gen.get(id))
                rowOf(id).splice(rowOf(id).indexOf(id) + offset, 0, q);
            else
                push(q);
            placeKids(q);
        }
    };
    // a person with everyone reached through their parents; `edge` is the side of the
    // sibling group they stand on, so that they end up next to their partner
    const placeKin = (id, edge) => {
        if (seen.has(id))
            return;
        const f = parentFam.get(id);
        const siblings = (f?.children ?? []).filter((c) => c !== id && !seen.has(c));
        seen.add(id);
        siblings.forEach((s) => seen.add(s));
        const placeParents = () => {
            const [a, b] = f?.parents ?? [];
            if (a !== undefined)
                placeKin(a, 'right');
            if (b !== undefined)
                placeKin(b, 'left');
            if (a !== undefined)
                placeExtraPartners(a, 0);
            if (b !== undefined)
                placeExtraPartners(b, 1);
        };
        if (edge === 'left') {
            push(id);
            placeKids(id);
            siblings.forEach(placeDown);
            placeParents();
        }
        else {
            placeParents();
            if (edge === 'right') {
                siblings.forEach(placeDown);
                push(id);
            }
            else {
                for (const c of f?.children ?? [id]) {
                    if (c === id)
                        push(id);
                    else if (siblings.includes(c))
                        placeDown(c);
                }
            }
        }
    };
    for (const root of roots) {
        if (seen.has(root))
            continue;
        placeKin(root, partnersOf(root).length ? 'right' : 'inside');
        for (const q of partnersOf(root))
            placeKin(q, 'left');
        placeKids(root);
    }
    // ---------- 3. horizontal positions ----------
    const gens = [...rowMap.keys()].sort((a, b) => a - b);
    const areCouple = (a, b) => partnersOf(a).includes(b);
    const unitOf = new Map();
    const unitRows = gens.map((g) => {
        const units = [];
        for (const id of rowMap.get(g)) {
            const prev = units[units.length - 1];
            const last = prev?.ids[prev.ids.length - 1];
            if (prev && areCouple(last, id)) {
                prev.ids.push(id);
                prev.w += COUPLE_GAP + NODE_W;
                unitOf.set(id, prev);
                continue;
            }
            const siblings = last !== undefined && parentFam.has(id) && parentFam.get(id) === parentFam.get(last);
            const unit = {
                ids: [id],
                w: NODE_W,
                gap: prev ? (siblings ? SIBLING_GAP : FAMILY_GAP) : 0,
                x: 0,
            };
            if (prev)
                unit.x = prev.x + prev.w + unit.gap;
            units.push(unit);
            unitOf.set(id, unit);
        }
        return units;
    });
    const centre = (id) => {
        const u = unitOf.get(id);
        return u.x + u.ids.indexOf(id) * (NODE_W + COUPLE_GAP) + NODE_W / 2;
    };
    const middle = (ids) => {
        const xs = ids.map(centre);
        return (Math.min(...xs) + Math.max(...xs)) / 2;
    };
    const hasKids = (u) => u.ids.some((id) => (ownFams.get(id) ?? []).some((f) => f.children.length));
    // Move units as close as possible to where they want to be, keeping order and gaps
    // (least squares, pool-adjacent-violators).
    const settle = (units, want) => {
        const blocks = [];
        const offsets = [];
        let offset = 0;
        units.forEach((u, i) => {
            if (i)
                offset += units[i - 1].w + u.gap;
            offsets.push(offset);
            let block = { sum: want[i] - offset, n: 1 };
            while (blocks.length && blocks[blocks.length - 1].sum / blocks[blocks.length - 1].n > block.sum / block.n) {
                const b = blocks.pop();
                block = { sum: b.sum + block.sum, n: b.n + block.n };
            }
            blocks.push(block);
        });
        let i = 0;
        for (const b of blocks)
            for (let k = 0; k < b.n; k++, i++)
                units[i].x = b.sum / b.n + offsets[i];
    };
    const anchor = new Map();
    for (const units of unitRows) {
        const at = []; // packed positions, to measure distances with
        units.forEach((u, i) => at.push(i ? at[i - 1] + units[i - 1].w + u.gap : 0));
        const parents = new Map(); // indexes of the siblings who have children
        const famOf = (u) => u.ids.map((id) => parentFam.get(id));
        units.forEach((u, i) => {
            if (hasKids(u))
                for (const f of famOf(u))
                    if (f)
                        parents.set(f, [...(parents.get(f) ?? []), i]);
        });
        units.forEach((u, i) => {
            const fam = famOf(u).find(Boolean);
            const near = fam && !hasKids(u) ? parents.get(fam) : undefined;
            if (!near)
                return;
            const index = near.reduce((a, b) => (Math.abs(b - i) < Math.abs(a - i) ? b : a));
            anchor.set(u, { index, offset: at[i] - at[index] });
        });
    }
    const relax = (units) => {
        const want = units.map((u, i) => {
            const pulls = [];
            for (const id of u.ids) {
                const up = parentFam.get(id);
                if (up)
                    pulls.push(middle(up.parents) - middle(up.children));
                for (const f of ownFams.get(id) ?? []) {
                    if (f.children.length)
                        pulls.push(middle(f.children) - middle(f.parents));
                }
            }
            let sum = pulls.reduce((a, b) => a + b, 0);
            let weight = pulls.length;
            // a weak pull towards the neighbours keeps gaps from growing without need
            const [left, right] = [units[i - 1], units[i + 1]];
            if (left) {
                sum += NEIGHBOUR_PULL * (left.x + left.w + u.gap - u.x);
                weight += NEIGHBOUR_PULL;
            }
            if (right) {
                sum += NEIGHBOUR_PULL * (right.x - right.gap - u.w - u.x);
                weight += NEIGHBOUR_PULL;
            }
            return weight ? u.x + sum / weight : u.x;
        });
        // siblings without children stay packed against the nearest sibling who has some
        units.forEach((u, i) => {
            const a = anchor.get(u);
            if (a)
                want[i] = want[a.index] + a.offset;
        });
        settle(units, want);
    };
    // Families tied together by remarriages can keep pushing each other apart instead of
    // settling, so remember the best arrangement seen: short connectors, narrow tree.
    const allUnits = unitRows.flat();
    let best = { cost: Infinity, xs: [] };
    for (let i = 0; i < 80; i++) {
        for (const units of unitRows)
            relax(units);
        for (const units of [...unitRows].reverse())
            relax(units);
        const left = allUnits.reduce((m, u) => Math.min(m, u.x), Infinity);
        const right = allUnits.reduce((m, u) => Math.max(m, u.x + u.w), -Infinity);
        let cost = right - left;
        for (const f of families)
            if (f.children.length)
                cost += Math.abs(middle(f.parents) - middle(f.children));
        if (cost < best.cost)
            best = { cost, xs: allUnits.map((u) => u.x) };
    }
    allUnits.forEach((u, i) => (u.x = best.xs[i]));
    // ---------- rows and connectors ----------
    let minX = Infinity;
    let maxX = -Infinity;
    for (const u of unitOf.values()) {
        minX = Math.min(minX, u.x);
        maxX = Math.max(maxX, u.x + u.w);
    }
    for (const units of unitRows)
        for (const u of units)
            u.x += PAD - minX;
    // Horizontal connector runs under the same row get separate lanes when they overlap.
    const adjacent = (f) => {
        const [a, b] = f.parents;
        if (b === undefined)
            return true;
        const u = unitOf.get(a);
        return u === unitOf.get(b) && Math.abs(u.ids.indexOf(a) - u.ids.indexOf(b)) === 1;
    };
    const lane = new Map();
    const laneCount = new Map();
    const lowest = (f) => Math.max(...f.parents.map((p) => gen.get(p)));
    for (const g of gens) {
        const ends = [];
        const runs = families
            .filter((f) => lowest(f) === g && (f.children.length || !adjacent(f)))
            .map((f) => {
            const xs = [...f.children.map(centre), ...(adjacent(f) ? [middle(f.parents)] : f.parents.map(centre))];
            return { f, from: Math.min(...xs), to: Math.max(...xs) };
        })
            .sort((a, b) => a.from - b.from);
        for (const r of runs) {
            let l = ends.findIndex((end) => end + 12 < r.from);
            if (l < 0)
                l = ends.length;
            ends[l] = r.to;
            lane.set(r.f, l);
        }
        laneCount.set(g, ends.length);
    }
    const nodes = new Map();
    const rows = [];
    let y = PAD;
    for (const g of gens) {
        const ids = rowMap.get(g);
        rows.push({ y, ids });
        for (const id of ids)
            nodes.set(id, { x: centre(id) - NODE_W / 2, y });
        y += NODE_H + 56 + Math.max(0, laneCount.get(g) - 1) * LANE_H;
    }
    const links = [];
    for (const f of families) {
        const [a, b] = f.parents;
        const together = adjacent(f);
        const bottomY = Math.max(...f.parents.map((p) => nodes.get(p).y)) + NODE_H;
        const busY = bottomY + 28 + (lane.get(f) ?? 0) * LANE_H;
        const midX = middle(f.parents);
        if (b !== undefined) {
            if (together) {
                const cy = nodes.get(a).y + NODE_H / 2;
                const left = Math.min(centre(a), centre(b)) + NODE_W / 2;
                links.push({ parents: f.parents, d: `M${left} ${cy}H${left + COUPLE_GAP}` });
            }
            else {
                links.push({
                    parents: f.parents,
                    d: `M${centre(a)} ${nodes.get(a).y + NODE_H}V${busY}H${centre(b)}V${nodes.get(b).y + NODE_H}`,
                });
            }
        }
        const startY = b === undefined ? bottomY : together ? bottomY - NODE_H / 2 : busY;
        for (const c of f.children) {
            links.push({ parents: f.parents, child: c, d: elbow(midX, startY, busY, centre(c), nodes.get(c).y) });
        }
    }
    return { nodes, rows, links, width: maxX - minX + 2 * PAD, height: y - 56 + PAD };
}
// down, across, down, with rounded corners
function elbow(x1, y1, busY, x2, y2) {
    const dx = x2 - x1;
    const s = Math.sign(dx);
    const r = Math.min(8, Math.abs(dx) / 2);
    const start = y1 < busY ? `M${x1} ${y1}V${busY - r}q0 ${r} ${s * r} ${r}` : `M${x1} ${busY}`;
    return `${start}H${x2 - s * r}q${s * r} 0 ${s * r} ${r}V${y2}`;
}
