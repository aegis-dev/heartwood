// Decides who is on the canvas: the main line of the home person, plus the close relatives
// of whoever is being looked at. Pure functions. "Kin" is what kinOf returns.
export function kinOf(families) {
    const from = new Map();
    const own = new Map();
    for (const f of families) {
        for (const c of f.children)
            from.set(c, f);
        for (const p of f.parents)
            own.set(p, [...(own.get(p) ?? []), f]);
    }
    const parents = (id) => from.get(id)?.parents ?? [];
    const children = (id) => (own.get(id) ?? []).flatMap((f) => f.children);
    return {
        parents,
        children,
        partners: (id) => (own.get(id) ?? []).flatMap((f) => f.parents.filter((p) => p !== id)),
        siblings: (id) => [...new Set(parents(id).flatMap(children))].filter((s) => s !== id),
    };
}
function reach(start, next) {
    const found = new Set([start]);
    for (const id of found)
        for (const n of next(id))
            found.add(n); // a Set also visits what is added on the way
    return found;
}
// someone with all their ancestors and descendants
export function lineOf(id, kin) {
    return new Set([...reach(id, kin.parents), ...reach(id, kin.children)]);
}
export function mainLine(home, kin) {
    const line = lineOf(home, kin);
    for (const id of reach(home, kin.children))
        for (const p of kin.partners(id))
            line.add(p);
    return line;
}
const closeKin = (id, kin) => [
    ...kin.parents(id), ...kin.siblings(id), ...kin.partners(id), ...kin.children(id),
];
// Relatives to announce on someone's card. Children of people on the main line are left out:
// they are counted as siblings of the child who is shown.
const announced = (id, main, kin) => [
    ...kin.siblings(id), ...kin.partners(id), ...(main.has(id) ? [] : kin.children(id)),
];
export function hiddenKin(id, visible, main, kin) {
    return [...new Set(announced(id, main, kin))].filter((k) => !visible.has(k));
}
// The main line, the announced relatives of pinned people and all close relatives of the
// person being inspected, each with whoever links them to the main line
export function visiblePeople(main, pinned, inspecting, kin) {
    const visible = new Set(main);
    for (const id of inspecting === null ? pinned : [...pinned, inspecting]) {
        const cameFrom = new Map([[id, null]]);
        for (const at of cameFrom.keys()) {
            if (main.has(at)) {
                for (let p = at; p !== null; p = cameFrom.get(p))
                    visible.add(p);
                break;
            }
            for (const n of [...kin.parents(at), ...kin.children(at), ...kin.partners(at)]) {
                if (!cameFrom.has(n))
                    cameFrom.set(n, at);
            }
        }
        visible.add(id);
        for (const k of id === inspecting ? closeKin(id, kin) : announced(id, main, kin))
            visible.add(k);
    }
    return visible;
}
