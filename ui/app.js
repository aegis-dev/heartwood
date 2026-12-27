// The interface: a pannable, zoomable family tree and a panel with one person's file.
// No framework and no build step. Files are read and written in Rust, see src/main.rs.
// People are identified by their file name; every person appears exactly once in the tree.
import { readableDate, shortYear, yearOf, yearText } from './dates.js';
import { NODE_H, NODE_W, buildFamilies, computeLayout } from './layout.js';
import { ease, mix, pathMixer } from './motion.js';
import { hiddenKin, kinOf, lineOf, mainLine, visiblePeople } from './visible.js';

const { core, dialog, opener, window: windows } = window.__TAURI__;
const appWindow = windows.getCurrentWindow();

let project = null; // as last read from disk, see Project in src/project.rs
const byId = new Map(); // its people
let layout = null;
let selected = null; // whose ancestors and descendants are highlighted
let inspecting = null; // open in the panel: their close relatives are shown too
const pinned = new Set(); // people whose "+3" was clicked
let rowY = []; // where the generation bands are right now
let everyone = false; // show the whole tree instead of the main line
const pan = { x: 0, y: 0, scale: 1 };
const MIN_SCALE = 0.02;
const MAX_SCALE = 2;
let note = null; // the text of the person in the panel
let editMode = false;
let busy = false; // files are being written or a dialog is open: do not reload now
let searchMatches = [];
let activeMatch = 0;

const $ = (id) => document.getElementById(id);
const viewport = $('viewport');
const world = $('world');
const nodesDiv = $('nodes');
const edgesSvg = $('edges'); // svg; only setAttribute/innerHTML used
const gensDiv = $('gens');
const panel = $('panel');
const startView = $('start-view');
const problemsButton = $('problems');
const searchBox = $('search');
const searchResults = $('search-results');
const themeToggle = $('theme-toggle');

const esc = (s) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

function yearsLine(p) {
    const b = shortYear(p.born);
    const d = shortYear(p.died);
    if (b && d)
        return `${b} – ${d}`;
    if (b)
        return p.deceased ? `${b} – ?` : `born ${b}`;
    if (p.deceased && !d)
        return 'deceased';
    return d ? `died ${d}` : '';
}
const displayName = (p) => p.name || 'Name unknown';
const initials = (name) => name.trim().split(/\s+/).slice(0, 2).map((w) => w[0]?.toUpperCase() ?? '').join('') || '?';

function toast(msg, isErr = false) {
    document.querySelector('.toast')?.remove();
    const el = document.createElement('div');
    el.className = 'toast' + (isErr ? ' err' : '');
    el.textContent = msg;
    el.setAttribute('role', 'status');
    document.body.appendChild(el);
    setTimeout(() => el.remove(), isErr ? 7000 : 3500);
}

// Runs something that opens dialogs or writes files, and says so if it fails
async function run(action) {
    if (busy)
        return;
    busy = true;
    try {
        await action();
    }
    catch (err) {
        toast(String(err?.message ?? err), true);
    }
    finally {
        busy = false;
    }
}

// ---------- theme ----------
function applyTheme(dark) {
    document.body.classList.toggle('dark', dark);
    themeToggle.textContent = dark ? '☀' : '☾';
    themeToggle.title = dark ? 'Switch to light theme' : 'Switch to dark theme';
    themeToggle.setAttribute('aria-label', themeToggle.title);
}
themeToggle.addEventListener('click', () => {
    const dark = !document.body.classList.contains('dark');
    applyTheme(dark);
    localStorage.setItem('theme', dark ? 'dark' : 'light');
});
// ---------- canvas ----------
function cardHtml(p, x, y, hidden) {
    const words = displayName(p).split(' ');
    const surname = words.length > 1 && p.name ? words.pop() : '';
    const open = pinned.has(p.id) && p.id !== inspecting && !everyone;
    const label = open ? 'Hide relatives' : `Show ${hidden} more ${hidden === 1 ? 'relative' : 'relatives'}`;
    const more = hidden || open
        ? `<button type="button" class="more" data-more="${esc(p.id)}" style="left:${x + NODE_W}px;top:${y}px"
        title="${label}" aria-label="${esc(`${label} of ${displayName(p)}`)}">${open ? '−' : `+${hidden}`}</button>`
        : '';
    const kind = p.sex === 'M' ? 'male' : p.sex === 'F' ? 'female' : '';
    return `<button type="button" class="card ${kind}${!p.name ? ' unnamed' : ''}" data-id="${esc(p.id)}"
    title="${esc(displayName(p))}" style="left:${x}px;top:${y}px">
    <span class="card-name">${esc(words.join(' '))}</span>
    ${surname ? `<span class="card-name surname">${esc(surname)}</span>` : ''}
    <span class="card-meta">${yearsLine(p)}</span>
  </button>${more}`;
}
function renderTree() {
    const home = bottomPersonId();
    if (home === null)
        return;
    if (selected === null || !byId.has(selected))
        selected = home;
    const kin = kinOf(buildFamilies(byId));
    const main = mainLine(home, kin);
    const visible = everyone
        ? new Set(byId.keys())
        : visiblePeople(main, pinned, inspecting, kin);
    if (!visible.has(selected))
        selected = home;
    layout = computeLayout(new Map([...byId].filter(([id]) => visible.has(id))), home);
    world.style.width = `${layout.width}px`;
    world.style.height = `${layout.height}px`;
    edgesSvg.setAttribute('width', String(layout.width));
    edgesSvg.setAttribute('height', String(layout.height));
    nodesDiv.innerHTML = [...layout.nodes].map(([id, n]) => cardHtml(byId.get(id), n.x, n.y, hiddenKin(id, visible, main, kin).length)).join('');
    gensDiv.innerHTML = layout.rows
        .map((row) => {
        const years = row.ids.map((id) => yearOf(byId.get(id).born)).filter((y) => y !== null);
        const from = Math.min(...years);
        const to = Math.max(...years);
        const label = !years.length ? '' : from === to ? `Born ${yearText(from)}` : `Born ${yearText(from)}–${yearText(to)}`;
        return `<div class="gen"><span>${label}</span></div>`;
    })
        .join('');
    rowY = layout.rows.map((row) => row.y);
    renderLineage();
    applyPan();
}
function renderLineage() {
    if (!layout || selected === null)
        return;
    const line = lineOf(selected, kinOf(buildFamilies(byId)));
    // with only that line on screen there is nothing to set it apart from
    if ([...layout.nodes.keys()].every((id) => line.has(id)))
        line.clear();
    nodesDiv.querySelectorAll('.card').forEach((card) => {
        const id = card.dataset.id;
        card.classList.toggle('line', line.has(id));
        card.classList.toggle('focus', id === selected);
    });
    const inLine = (l) => l.child !== undefined
        ? line.has(l.child) && l.parents.some((p) => line.has(p))
        : l.parents.every((p) => line.has(p));
    // highlighted connectors go last so they paint over the plain ones
    edgesSvg.innerHTML = [...layout.links]
        .sort((a, b) => Number(inLine(a)) - Number(inLine(b)))
        .map((l) => `<path data-key="${esc([...l.parents, l.child ?? ''].join('|'))}"${inLine(l) ? ' class="line"' : ''} d="${l.d}"/>`)
        .join('');
}
// Redraw after people were shown or hidden, without `anchor` moving on the screen
function rerender(anchor) {
    const before = anchor === null ? undefined : layout?.nodes.get(anchor);
    const active = document.activeElement;
    const focused = nodesDiv.contains(active) ? { ...active.dataset } : null;
    renderTree();
    const after = anchor === null ? undefined : layout?.nodes.get(anchor);
    if (before && after) {
        pan.x += (before.x - after.x) * pan.scale;
        pan.y += (before.y - after.y) * pan.scale;
        applyPan();
    }
    if (focused) {
        const again = focused.more ? `[data-more="${CSS.escape(focused.more)}"]` : `[data-id="${CSS.escape(focused.id)}"]`;
        nodesDiv.querySelector(again)?.focus({ preventScroll: true });
    }
}
function toggleRelatives(id) {
    transition(id, () => {
        if (!pinned.delete(id))
            pinned.add(id);
        rerender(id);
    });
}
function applyPan() {
    world.style.transform = `translate(${pan.x}px, ${pan.y}px) scale(${pan.scale})`;
    rowY.forEach((y, i) => {
        const el = gensDiv.children[i];
        el.style.top = `${pan.y + (y - 20) * pan.scale}px`;
        el.style.height = `${(NODE_H + 40) * pan.scale}px`;
    });
}
// ---------- motion ----------
const MOVE_MS = 1000;
const ZOOM_MS = 300;
const MAX_MOVING = 400; // redrawing more cards than this per frame stutters: jump instead
let motion = null;
let changing = false;
const cardPosition = (el) => ({
    x: parseFloat(el.style.left),
    y: parseFloat(el.style.top),
});
const move = (el, x, y) => {
    if (!el)
        return;
    el.style.left = `${x}px`;
    el.style.top = `${y}px`;
};
// Runs `change`, which may redraw the tree and move the camera, and animates from what is on
// screen now to the result. People who appear unfold from `anchor`; the anchor itself takes a
// straight path across the screen, so the eye can follow it.
function transition(anchor, change, ms = MOVE_MS) {
    motion?.cancel(); // leaves everything where it is, so the next move starts from there
    const cards = () => new Map([...nodesDiv.querySelectorAll('.card')].map((el) => [el.dataset.id, el]));
    const lines = () => new Map([...edgesSvg.querySelectorAll('path')].map((el) => [el.dataset.key, el]));
    const oldCards = cards();
    const oldLines = lines();
    const oldPlace = new Map([...oldCards].map(([id, el]) => [id, cardPosition(el)]));
    const oldPath = new Map([...oldLines].map(([key, el]) => [key, el.getAttribute('d')]));
    const oldRows = rowY;
    const oldPan = { ...pan };
    changing = true;
    change();
    changing = false;
    // no answer (old browser) or "reduce motion": just show the result
    const wanted = window.matchMedia?.('(prefers-reduced-motion: no-preference)').matches;
    if (!wanted || !layout || Math.max(oldCards.size, layout.nodes.size) > MAX_MOVING)
        return;
    const newPan = { ...pan };
    const newRows = rowY;
    const origin = anchor === null ? undefined : oldPlace.get(anchor);
    const newCards = cards();
    const moving = [...newCards].map(([id, el]) => {
        const to = cardPosition(el);
        const isNew = !oldPlace.has(id);
        const badge = nodesDiv.querySelector(`.more[data-more="${CSS.escape(id)}"]`);
        if (isNew)
            el.classList.add('entering');
        return { el, badge, isNew, to, from: oldPlace.get(id) ?? origin ?? to };
    });
    const drawn = [...lines()].map(([key, el]) => {
        const before = oldPath.get(key);
        const after = el.getAttribute('d');
        return { el, after, shape: before === undefined ? null : pathMixer(before, after) };
    });
    // people and lines that go away fade out where they were
    const leaving = [];
    for (const [id, el] of oldCards) {
        if (newCards.has(id))
            continue;
        const ghost = el.cloneNode(true);
        ghost.classList.replace('card', 'ghost');
        ghost.inert = true;
        nodesDiv.append(ghost);
        leaving.push(ghost);
    }
    const kept = new Set(drawn.map((l) => l.el.dataset.key));
    for (const [key, el] of oldLines) {
        if (kept.has(key))
            continue;
        const ghost = el.cloneNode();
        edgesSvg.prepend(ghost);
        leaving.push(ghost);
    }
    const anchorMove = origin && moving.find((m) => m.el.dataset.id === anchor);
    const onScreen = (at, view) => ({
        x: view.x + at.x * view.scale,
        y: view.y + at.y * view.scale,
    });
    const frame = (progress) => {
        const t = ease(progress);
        const appear = Math.max(0, (progress - 0.35) / 0.65); // first make room, then show
        for (const m of moving) {
            const x = mix(m.from.x, m.to.x, t);
            const y = mix(m.from.y, m.to.y, t);
            move(m.el, x, y);
            move(m.badge, x + NODE_W, y);
            if (m.isNew) {
                m.el.style.opacity = String(appear);
                if (m.badge)
                    m.badge.style.opacity = String(appear);
            }
        }
        for (const l of drawn) {
            if (l.shape)
                l.el.setAttribute('d', l.shape(t));
            else
                l.el.style.opacity = String(Math.max(0, (progress - 0.7) / 0.3)); // once its cards have arrived
        }
        for (const el of leaving)
            el.style.opacity = String(Math.max(0, 1 - progress / 0.4));
        // generations are matched from the bottom: ancestors are added at the top
        rowY = newRows.map((y, i) => mix(oldRows[i - newRows.length + oldRows.length] ?? y, y, t));
        if (!current.freeCamera) {
            pan.scale = mix(oldPan.scale, newPan.scale, t);
            if (anchorMove) {
                const a = onScreen(anchorMove.from, oldPan);
                const b = onScreen(anchorMove.to, newPan);
                pan.x = mix(a.x, b.x, t) - mix(anchorMove.from.x, anchorMove.to.x, t) * pan.scale;
                pan.y = mix(a.y, b.y, t) - mix(anchorMove.from.y, anchorMove.to.y, t) * pan.scale;
            }
            else {
                pan.x = mix(oldPan.x, newPan.x, t);
                pan.y = mix(oldPan.y, newPan.y, t);
            }
        }
        applyPan();
    };
    const finish = () => {
        for (const el of leaving)
            el.remove();
        for (const m of moving) {
            m.el.classList.remove('entering');
            m.el.style.opacity = '';
            if (m.badge)
                m.badge.style.opacity = '';
        }
        for (const l of drawn)
            l.el.style.opacity = '';
        motion = null;
    };
    let request = 0;
    let start;
    const current = {
        freeCamera: false,
        cancel: () => {
            cancelAnimationFrame(request);
            finish();
        },
    };
    const tick = (now) => {
        start ?? (start = now);
        const progress = Math.min(1, (now - start) / ms);
        frame(progress);
        if (progress < 1) {
            request = requestAnimationFrame(tick);
            return;
        }
        for (const l of drawn)
            l.el.setAttribute('d', l.after);
        finish();
    };
    motion = current;
    frame(0); // before the browser paints the end result
    request = requestAnimationFrame(tick);
}
function clampScale(s) {
    return Math.min(MAX_SCALE, Math.max(MIN_SCALE, s));
}
// zoom while keeping the canvas point at (x, y) in place
function zoomAt(factor, x, y) {
    const scale = clampScale(pan.scale * factor);
    pan.x = x - ((x - pan.x) * scale) / pan.scale;
    pan.y = y - ((y - pan.y) * scale) / pan.scale;
    pan.scale = scale;
    applyPan();
}
// canvas area not covered by the open panel
function visibleSize() {
    const w = viewport.clientWidth;
    const h = viewport.clientHeight;
    if (!panel.classList.contains('open'))
        return { w, h };
    return panel.offsetWidth < w ? { w: w - panel.offsetWidth, h } : { w, h: h - panel.offsetHeight };
}
function fitTree() {
    if (!layout)
        return;
    const { w, h } = visibleSize();
    const labels = w > 700 ? 90 : 0; // keep the birth-year labels clear of the cards
    pan.scale = clampScale(Math.min((w - labels) / layout.width, h / layout.height, 1));
    pan.x = (w + labels - layout.width * pan.scale) / 2;
    pan.y = (h - layout.height * pan.scale) / 2;
    applyPan();
}
function centerOn(id) {
    const n = layout?.nodes.get(id);
    if (!n)
        return;
    const { w, h } = visibleSize();
    pan.x = w / 2 - (n.x + NODE_W / 2) * pan.scale;
    pan.y = h / 2 - (n.y + NODE_H / 2) * pan.scale;
    applyPan();
}
// first view: the whole main line if it stays readable, else all generations around the home person
function openingView() {
    if (!layout || selected === null)
        return;
    const h = viewport.clientHeight;
    if (Math.min(viewport.clientWidth / layout.width, h / layout.height) >= 0.6)
        return fitTree();
    pan.scale = Math.min(1, Math.max(0.6, h / layout.height || 1));
    centerOn(selected);
    pan.y = h - layout.height * pan.scale;
    if (pan.y > 0)
        pan.y /= 2;
    applyPan();
}
// the "bottom" person: youngest birth year among those with no children
function bottomPersonId() {
    const parents = new Set([...byId.values()].flatMap((p) => p.parents));
    let best = null;
    let bestYear = -Infinity;
    for (const p of byId.values()) {
        if (parents.has(p.id))
            continue;
        const y = yearOf(p.born) ?? -9999;
        if (y > bestYear || (y === bestYear && (best === null || p.id < best))) {
            bestYear = y;
            best = p.id;
        }
    }
    return best ?? byId.keys().next().value ?? null;
}
const drag = { active: false, moved: false, sx: 0, sy: 0, px: 0, py: 0, downCard: null };
viewport.addEventListener('pointerdown', (e) => {
    if (e.button > 0)
        return;
    if (motion)
        motion.freeCamera = true; // the user takes over
    e.preventDefault(); // no native drag/selection side-effects during canvas drag
    drag.active = true;
    drag.moved = false;
    drag.sx = e.clientX;
    drag.sy = e.clientY;
    drag.px = pan.x;
    drag.py = pan.y;
    drag.downCard = e.target.closest('.card, .more');
    viewport.classList.add('panning');
    try {
        viewport.setPointerCapture(e.pointerId); // keep move/up flowing if pointer leaves the viewport
    }
    catch {
        // engines without pointer capture: window listeners below still cover us
    }
});
window.addEventListener('pointermove', (e) => {
    if (!drag.active)
        return;
    const dx = e.clientX - drag.sx;
    const dy = e.clientY - drag.sy;
    if (Math.abs(dx) > 4 || Math.abs(dy) > 4)
        drag.moved = true;
    pan.x = drag.px + dx;
    pan.y = drag.py + dy;
    applyPan();
});
window.addEventListener('pointercancel', () => {
    drag.active = false;
    drag.downCard = null;
    viewport.classList.remove('panning');
});
window.addEventListener('pointerup', () => {
    drag.active = false;
    viewport.classList.remove('panning');
    // select on release, not on click: pointer capture can retarget click events
    // to the capture element in some browsers, so a click listener never fires
    if (!drag.moved && drag.downCard) {
        activate(drag.downCard);
    }
    drag.downCard = null;
});
function activate(el) {
    if (el.dataset.more)
        toggleRelatives(el.dataset.more);
    else
        void selectPerson(el.dataset.id);
}
// keyboard: Tab moves between cards, Enter opens (mouse clicks are handled on pointerup)
nodesDiv.addEventListener('click', (e) => {
    const card = e.target.closest('.card, .more');
    if (card && e.detail === 0)
        activate(card);
});
nodesDiv.addEventListener('focusin', (e) => {
    const card = e.target;
    viewport.scrollTo(0, 0); // the browser scrolls focused cards into view; we pan instead
    if (!changing && card.matches(':focus-visible')) {
        transition(null, () => centerOn(card.dataset.id ?? card.dataset.more), ZOOM_MS);
    }
});
const zoomBy = (factor) => {
    const { w, h } = visibleSize();
    transition(null, () => zoomAt(factor, w / 2, h / 2), ZOOM_MS);
};
document.getElementById('zoom-in').addEventListener('click', () => zoomBy(1.3));
document.getElementById('zoom-out').addEventListener('click', () => zoomBy(1 / 1.3));
document.getElementById('zoom-fit').addEventListener('click', () => transition(null, fitTree));
const everyoneButton = document.getElementById('toggle-everyone');
everyoneButton.addEventListener('click', () => {
    everyone = !everyone;
    everyoneButton.textContent = everyone ? 'Show main line' : 'Show everyone';
    transition(null, () => {
        pinned.clear();
        renderTree();
        if (everyone)
            fitTree();
        else if (inspecting !== null)
            centerOn(inspecting);
        else
            openingView();
    });
});
// wheel / trackpad pan (deltaX/deltaY may be undefined in some engines -> guard)
viewport.addEventListener('wheel', (e) => {
    e.preventDefault();
    if (motion)
        motion.freeCamera = true;
    if (e.ctrlKey) { // ctrl + wheel, and how browsers report a trackpad pinch
        const box = viewport.getBoundingClientRect();
        zoomAt(Math.exp(-e.deltaY / 300), e.clientX - box.left, e.clientY - box.top);
        return;
    }
    pan.x -= Number(e.deltaX) || 0;
    pan.y -= Number(e.deltaY) || 0;
    applyPan();
}, { passive: false });
// ---------- person selection + panel ----------
// Typed text is not thrown away by a click elsewhere
function unsaved() {
    if (!editMode || !Object.keys(formChanges().changes).length && formChanges().body === null)
        return false;
    toast('Save or cancel your changes first.');
    return true;
}

async function selectPerson(id) {
    if (unsaved())
        return;
    try {
        note = await core.invoke('read_note', { dir: project.path, id });
    }
    catch (err) {
        toast(String(err), true);
        return;
    }
    showPerson(id);
    panel.scrollTop = 0;
    transition(id, () => {
        selected = inspecting = id;
        rerender(id);
        pan.scale = Math.max(pan.scale, 0.8); // coming from the overview: zoom in until names are readable
        centerOn(id);
    });
}

function openPanel(html) {
    panel.innerHTML = html;
    $('panel-close').addEventListener('click', closePanel);
    panel.classList.add('open');
    panel.inert = false;
}

function closePanel() {
    if (unsaved())
        return;
    editMode = false;
    panel.classList.remove('open');
    panel.inert = true;
    if (inspecting === null)
        return;
    const last = inspecting;
    transition(last, () => {
        inspecting = null;
        selected = null; // back to the home person
        rerender(last);
        // the person looked at may be hidden again: go back to the main line
        if (!layout?.nodes.has(last))
            openingView();
    });
}
window.addEventListener('keydown', (e) => {
    // not while editing: Escape would throw away typed text
    if (e.key === 'Escape' && !editMode && e.target !== searchBox)
        closePanel();
});

const CLOSE = '<button type="button" id="panel-close" class="icon-btn" title="Close" aria-label="Close">✕</button>';

// Panels that are not about a person
function openInfo(title, html) {
    if (unsaved())
        return;
    if (inspecting !== null) {
        inspecting = null;
        rerender(selected);
    }
    editMode = false;
    openPanel(`<div class="panel-head">${CLOSE}</div><h2 class="panel-name">${esc(title)}</h2>`);
    panel.append(html);
    panel.scrollTop = 0;
}
$('about').addEventListener('click', () => run(async () => {
    const about = await core.invoke('read_note', { dir: project.path, id: null }).catch(() => ({ html: '<p>There is no About.md in this folder.</p>' }));
    openInfo(project.name, noteElement(about.html));
}));
problemsButton.addEventListener('click', () => {
    const list = document.createElement('ul');
    list.className = 'note';
    for (const problem of project.problems)
        list.appendChild(document.createElement('li')).textContent = problem;
    openInfo('Files that need attention', list);
});

// A note's HTML with its links and pictures pointing into the project. Rust has made it safe.
function noteElement(html) {
    const div = document.createElement('div');
    div.className = 'note';
    // parsed apart from the page, so that nothing loads before its address is right
    const parsed = new DOMParser().parseFromString(html, 'text/html');
    for (const img of parsed.querySelectorAll('img'))
        img.src = fileUrl(decodeURIComponent(img.getAttribute('src')));
    div.append(...parsed.body.childNodes);
    div.addEventListener('click', (e) => {
        const a = e.target.closest('a');
        if (!a)
            return;
        e.preventDefault();
        const href = a.getAttribute('href');
        if (/^(https?|mailto):/i.test(href))
            return void opener.openUrl(href).catch((err) => toast(String(err), true));
        const id = linkedPerson(decodeURIComponent(href));
        if (id)
            void selectPerson(id);
        else
            toast(`There is no file for "${a.textContent}".`);
    });
    return div;
}
const fileUrl = (path) => core.convertFileSrc(`${project.path}/${path.replace(/^(\.\.?\/)+/, '')}`);

// "people/Jonas (1902).md#Notes" -> the id in the tree
function linkedPerson(link) {
    const key = (s) => s.normalize('NFC').toLowerCase();
    const wanted = key(link.split('#')[0].split('/').pop().replace(/\.md$/i, ''));
    return [...byId.keys()].find((id) => key(id) === wanted);
}

function lifeDates(p) {
    const item = (label, date, place) => {
        const text = [date ? readableDate(date) : '', place ?? ''].filter(Boolean).join(', ');
        return text ? `<dt>${label}</dt><dd>${esc(text)}</dd>` : '';
    };
    const items = item('Married name', null, p.marriedName) +
        item('Born', p.born, p.birthplace) +
        (p.deceased && !p.died
            ? item('Died', null, ['date unknown', p.deathplace].filter(Boolean).join(', '))
            : item('Died', p.died, p.deathplace));
    return items ? `<dl class="panel-life">${items}</dl>` : '<p class="empty">No dates recorded.</p>';
}

function relatives(id) {
    const families = buildFamilies(byId);
    const from = families.find((f) => f.children.includes(id));
    const own = families.filter((f) => f.parents.includes(id));
    const group = (one, many, ids) => {
        if (!ids.length)
            return '';
        const items = ids.map((r) => {
            const p = byId.get(r);
            return `<li><button type="button" class="relative" data-id="${esc(r)}">${esc(displayName(p))} <small>${yearsLine(p)}</small></button></li>`;
        });
        return `<section class="relatives"><h3>${ids.length > 1 ? many : one}</h3><ul>${items.join('')}</ul></section>`;
    };
    return (group('Parent', 'Parents', from?.parents ?? []) +
        group('Partner', 'Partners', own.flatMap((f) => f.parents.filter((p) => p !== id))) +
        group('Child', 'Children', own.flatMap((f) => f.children)) +
        group('Sibling', 'Siblings', (from?.children ?? []).filter((c) => c !== id)));
}

function showPerson(id) {
    editMode = false;
    const p = byId.get(id);
    const photo = p.photo
        ? `<img class="portrait" src="${esc(fileUrl(p.photo))}" alt="">`
        : `<div class="portrait" aria-hidden="true">${esc(initials(p.name))}</div>`;
    openPanel(`
    <div class="panel-head">
      <button type="button" id="show-file" class="btn" title="${esc(id)}.md">Show file</button>
      <button type="button" id="edit-btn" class="btn">Edit</button>
      ${CLOSE}
    </div>
    <div class="panel-id">${photo}
      <div>
        <h2 class="panel-name">${esc(displayName(p))}</h2>
        <button type="button" id="photo-btn" class="text-btn">${p.photo ? 'Change photo' : 'Add photo'}</button>
      </div>
    </div>
    ${lifeDates(p)}
    ${relatives(id)}`);
    panel.append(noteElement(note.html));
    panel.querySelectorAll('.relative').forEach((el) => el.addEventListener('click', () => void selectPerson(el.dataset.id)));
    $('edit-btn').addEventListener('click', () => editPerson(id));
    $('show-file').addEventListener('click', () => run(() => opener.revealItemInDir(`${project.path}/people/${id}.md`)));
    $('photo-btn').addEventListener('click', () => run(async () => {
        const filters = [{ name: 'Pictures', extensions: ['jpg', 'jpeg', 'png', 'webp', 'gif'] }];
        const file = await dialog.open({ title: 'Choose a photo', filters });
        if (!file)
            return;
        await core.invoke('set_photo', { dir: project.path, id, file });
        await reload();
    }));
}

const SEXES = { '': '', M: 'Male', F: 'Female', X: 'Other', U: 'Unknown' };

function editPerson(id) {
    const p = byId.get(id);
    const input = (label, name, value, wide = '') => `<label class="${wide}">${label}<input name="${name}" value="${esc(value ?? '')}"></label>`;
    const sexes = Object.entries(SEXES).map(([v, text]) => `<option value="${v}"${v === (p.sex ?? '') ? ' selected' : ''}>${text}</option>`);
    openPanel(`
    <div class="panel-head">${CLOSE}</div>
    <form id="panel-form">
      <div class="form-grid">
        ${input('Name', 'name', p.name)}
        <label>Sex<select name="sex">${sexes.join('')}</select></label>
        ${input('Married name', 'married_name', p.marriedName, 'wide')}
        ${input('Birth date', 'born', p.born)}
        ${input('Birth place', 'birthplace', p.birthplace)}
        ${input('Death date', 'died', p.died)}
        ${input('Death place', 'deathplace', p.deathplace)}
        <label class="check"><input type="checkbox" name="deceased"${p.deceased ? ' checked' : ''}>Deceased</label>
      </div>
      <label class="desc-label">Notes (Markdown)<textarea name="body">${esc(note.markdown)}</textarea></label>
      <div class="form-actions">
        <button type="submit" class="btn primary">Save</button>
        <button type="button" id="cancel-btn" class="btn">Cancel</button>
      </div>
    </form>`);
    editMode = true;
    $('cancel-btn').addEventListener('click', () => {
        showPerson(id);
        void refresh(); // the files may have changed meanwhile
    });
    $('panel-form').addEventListener('submit', (e) => {
        e.preventDefault();
        void run(async () => {
            await core.invoke('save_person', { dir: project.path, id, ...formChanges() });
            editMode = false;
            await reload();
            toast('Saved');
        });
    });
}

// Only what was edited is sent, so that changes made to the file by others stay
function formChanges() {
    const { elements } = $('panel-form');
    const changes = {};
    for (const el of elements) {
        if (el.type === 'checkbox' || el.name === 'body' || !el.name)
            continue;
        const before = el.tagName === 'SELECT' ? byId.get(inspecting).sex ?? '' : el.defaultValue;
        // an empty name means "unknown"; without the property the file name would be shown
        if (el.value !== before)
            changes[el.name] = el.value.trim() || (el.name === 'name' ? '' : null);
    }
    const { deceased, died, body } = elements;
    if ('died' in changes || deceased.checked !== deceased.defaultChecked)
        changes.deceased = deceased.checked && !died.value.trim() ? 'true' : null; // a date says enough
    return { changes, body: body.value === body.defaultValue ? null : body.value };
}

// ---------- search ----------
// "zurov" finds "Žurov"
const fold = (t) => t.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
function renderMatches() {
    searchResults.innerHTML = searchMatches
        .map((p, i) => `<div class="sr${i === activeMatch ? ' active' : ''}" id="sr-${i}" role="option"
      aria-selected="${i === activeMatch}" data-id="${esc(p.id)}">${esc(displayName(p))}${p.marriedName ? ` (${esc(p.marriedName)})` : ''} <small>${yearsLine(p)}</small></div>`)
        .join('');
    if (!searchMatches.length)
        searchResults.innerHTML = '<div class="sr-none">No one by that name.</div>';
    searchResults.hidden = searchBox.value.trim() === '';
    searchBox.setAttribute('aria-expanded', String(!searchResults.hidden));
    if (searchMatches.length)
        searchBox.setAttribute('aria-activedescendant', `sr-${activeMatch}`);
    else
        searchBox.removeAttribute('aria-activedescendant');
}
function closeSearch() {
    searchResults.hidden = true;
    searchBox.setAttribute('aria-expanded', 'false');
    searchBox.removeAttribute('aria-activedescendant');
}
searchBox.addEventListener('input', () => {
    const q = fold(searchBox.value.trim());
    const matches = (p) => {
        const names = fold(`${p.name} ${p.marriedName ?? ''}`);
        return q.split(/\s+/).every((word) => names.includes(word));
    };
    searchMatches = q ? [...byId.values()].filter(matches).slice(0, 10) : [];
    activeMatch = 0;
    renderMatches();
});
searchBox.addEventListener('keydown', (e) => {
    if (e.key === 'Escape')
        closeSearch();
    if (searchResults.hidden || !searchMatches.length)
        return;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        const step = e.key === 'ArrowDown' ? 1 : -1;
        activeMatch = (activeMatch + step + searchMatches.length) % searchMatches.length;
        renderMatches();
    }
    else if (e.key === 'Tab' && !e.shiftKey) {
        e.preventDefault();
        searchBox.value = displayName(searchMatches[activeMatch]);
        closeSearch();
    }
    else if (e.key === 'Enter') {
        e.preventDefault();
        closeSearch();
        searchBox.value = '';
        void selectPerson(searchMatches[activeMatch].id);
    }
});
searchBox.addEventListener('blur', closeSearch);
// mousedown, not click: it fires before the search box loses focus and closes the list
searchResults.addEventListener('mousedown', (e) => {
    e.preventDefault();
    const sr = e.target.closest('.sr[data-id]');
    if (!sr)
        return;
    closeSearch();
    searchBox.value = '';
    void selectPerson(sr.dataset.id);
});
// ---------- project ----------
// Reads the folder again. Nothing moves unless a file has changed.
async function reload() {
    const fresh = await core.invoke('open_project', { dir: project.path });
    const before = note?.markdown;
    if (inspecting !== null && fresh.people.some((p) => p.id === inspecting))
        note = await core.invoke('read_note', { dir: project.path, id: inspecting });
    if (JSON.stringify(fresh) === JSON.stringify(project)) {
        if (inspecting !== null && (note.markdown !== before || $('panel-form')))
            showPerson(inspecting);
        return;
    }
    const wasEmpty = !byId.size;
    setProject(fresh);
    if (!byId.size || wasEmpty)
        return showProject();
    if (inspecting !== null && !byId.has(inspecting))
        closePanel();
    else if (inspecting !== null)
        showPerson(inspecting);
    transition(selected, () => rerender(selected));
}

// Files change behind our back: a git pull, a sync, another editor
async function refresh() {
    if (project && !editMode)
        await run(reload);
}
appWindow.onFocusChanged(({ payload: focused }) => focused && refresh());

function setProject(fresh) {
    project = fresh;
    byId.clear();
    for (const p of project.people)
        byId.set(p.id, p);
    const n = project.problems.length;
    problemsButton.hidden = !n;
    problemsButton.textContent = `${n} ${n === 1 ? 'problem' : 'problems'}`;
    $('title').textContent = project.name;
    $('count').textContent = `${byId.size} ${byId.size === 1 ? 'person' : 'people'}`;
    void appWindow.setTitle(`${project.name} – Heartwood`);
}

function showProject() {
    selected = inspecting = null;
    pinned.clear();
    editMode = false;
    panel.classList.remove('open');
    panel.inert = true;
    const empty = !byId.size;
    document.body.classList.toggle('no-tree', empty);
    startView.hidden = !empty;
    if (empty) {
        $('start-title').textContent = project ? `No tree in "${project.name}" yet` : 'Open a family tree';
        $('start-text').textContent = project
            ? 'Import a GEDCOM file to fill this folder with one Markdown file per person.'
            : 'A tree is a folder with one Markdown file per person. To start a new one, open an empty folder.';
        $('import').hidden = !project;
        $('start-open').classList.toggle('primary', !project);
        return;
    }
    motion?.cancel();
    renderTree();
    openingView();
}

async function openFolder(dir) {
    setProject(await core.invoke('open_project', { dir }));
    localStorage.setItem('project', project.path);
    showProject();
}

const chooseFolder = () => {
    if (unsaved())
        return;
    void run(async () => {
        const dir = await dialog.open({ directory: true, title: 'Open a family tree folder' });
        if (dir)
            await openFolder(dir);
    });
};
$('open').addEventListener('click', chooseFolder);
$('start-open').addEventListener('click', chooseFolder);
$('import').addEventListener('click', () => run(async () => {
    const filters = [{ name: 'GEDCOM', extensions: ['ged', 'gdz'] }];
    const file = await dialog.open({ title: 'Import a GEDCOM file', filters });
    if (!file)
        return;
    $('start-text').textContent = 'Importing…';
    try {
        await core.invoke('import_gedcom', { dir: project.path, file });
    }
    finally {
        await openFolder(project.path);
    }
}));

// ---------- start ----------
const theme = localStorage.getItem('theme');
applyTheme(theme ? theme === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches);
showProject();
void run(async () => {
    const dir = (await core.invoke('initial_folder')) ?? localStorage.getItem('project');
    if (dir)
        await openFolder(dir);
});
