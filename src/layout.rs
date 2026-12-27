//! Pure family-tree layout: people in, card positions and connectors out.
//!
//! 1. `generations`: partners share a row, children sit one row below their parents.
//! 2. `Order`: walk outwards from the home person so that each partner's relatives stay on
//!    that partner's side. This is what keeps connectors from crossing.
//! 3. `Positions`: repeatedly pull parents and children under each other, without ever
//!    changing the order or letting cards overlap.

use crate::kin::{Family, Kin};
use gpui_kit::{Point, Size, point, size};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

pub const CARD: Size<f32> = Size { width: 156.0, height: 72.0 };
const COUPLE_GAP: f32 = 28.0;
const SIBLING_GAP: f32 = 18.0;
const FAMILY_GAP: f32 = 52.0;
const NEIGHBOUR_PULL: f32 = 0.3;
const LANE: f32 = 14.0; // vertical distance between sibling lines that would otherwise overlap
const PAD: f32 = 60.0;

/// The parents, and the child unless it is the couple's own connector
pub type LinkKey = (Vec<usize>, Option<usize>);

#[derive(Default, Clone)]
pub struct Layout {
    /// Top left corner of each card
    pub cards: BTreeMap<usize, Point<f32>>,
    /// From top to bottom: position and people of each generation
    pub rows: Vec<(f32, Vec<usize>)>,
    pub links: Vec<(LinkKey, Vec<Point<f32>>)>,
    pub size: Size<f32>,
}

const STACK: usize = 256 * 1024 * 1024; // only what is used is taken

/// Places everyone in `shown`; `kin` holds the families among them. `Order` calls itself from relative to
/// relative, which in a tree of thousands needs more stack than the 1 MB that Windows gives the main thread.
pub fn layout(kin: &Kin, shown: impl IntoIterator<Item = usize>, home: usize) -> Layout {
    let shown = shown.into_iter().collect();
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(STACK).spawn_scoped(scope, || arrange(kin, shown, home));
        thread.expect("a thread can be started").join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

fn arrange(kin: &Kin, mut roots: Vec<usize>, home: usize) -> Layout {
    roots.retain(|p| *p != home);
    roots.insert(0, home);
    let generation = generations(kin, &roots);

    let mut order = Order { kin, generation: &generation, rows: BTreeMap::new(), seen: vec![false; kin.own.len()] };
    for &root in &roots {
        if order.seen[root] {
            continue;
        }
        let partners = kin.partners(root);
        order.place_kin(root, if partners.is_empty() { Edge::Inside } else { Edge::Right });
        partners.into_iter().for_each(|q| order.place_kin(q, Edge::Left));
        order.place_children(root);
    }
    let mut positions = Positions::new(kin, order.rows.values());
    positions.settle_all();
    connect(kin, &generation, order.rows, &positions)
}

// ---------- 1. generations ----------

fn generations(kin: &Kin, roots: &[usize]) -> HashMap<usize, i32> {
    let mut generation = HashMap::new();
    for &root in roots {
        if generation.contains_key(&root) {
            continue;
        }
        let mut members = vec![root];
        generation.insert(root, 0);
        let mut at = 0;
        while at < members.len() {
            let p = members[at];
            let g = generation[&p];
            let partners = kin.partners(p).into_iter().map(|q| (q, g));
            let parents = kin.parents(p).iter().map(|q| (*q, g - 1));
            let children = kin.children(p).into_iter().map(|q| (q, g + 1));
            for (other, value) in partners.chain(parents).chain(children) {
                generation.entry(other).or_insert_with(|| {
                    members.push(other);
                    value
                });
            }
            at += 1;
        }
        // Marriages between generations can leave a child level with a parent: push it down.
        // Bounded, so that a mistake (someone their own ancestor) cannot hang the app.
        for _ in 0..members.len() {
            let mut changed = false;
            for p in &members {
                let lowest = kin.parents(*p).iter().map(|q| generation[q] + 1).max();
                if let Some(lowest) = lowest.filter(|l| *l > generation[p]) {
                    generation.insert(*p, lowest);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // unconnected groups share the bottom row with the main family
        let bottom = members.iter().map(|p| generation[p]).max().unwrap();
        members.iter().for_each(|p| *generation.get_mut(p).unwrap() -= bottom);
    }
    generation
}

// ---------- 2. left-to-right order ----------

/// The side of the sibling group someone stands on, so that they end up next to their partner
#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Left,
    Right,
    Inside,
}

/// Planar for ordinary trees. Cousins on both sides, or in-laws who bring their own ancestors
/// into the middle of a sibling group, may still cross a line.
struct Order<'a> {
    kin: &'a Kin,
    generation: &'a HashMap<usize, i32>,
    rows: BTreeMap<i32, Vec<usize>>,
    seen: Vec<bool>,
}

impl Order<'_> {
    fn row(&mut self, p: usize) -> &mut Vec<usize> {
        self.rows.entry(self.generation[&p]).or_default()
    }

    fn place_children(&mut self, p: usize) {
        for c in self.kin.children(p) {
            if !std::mem::replace(&mut self.seen[c], true) {
                self.place_down(c);
            }
        }
    }

    /// A person with their partners and descendants
    fn place_down(&mut self, p: usize) {
        let mut partners: Vec<usize> = self.kin.partners(p).into_iter().filter(|q| !self.seen[*q]).collect();
        if partners.len() > 1 {
            let second = partners.remove(1);
            self.place_kin(second, Edge::Right);
            self.place_children(second);
        }
        self.row(p).push(p);
        partners.into_iter().for_each(|q| self.place_kin(q, Edge::Left));
        self.place_children(p);
    }

    /// Further marriages of someone already placed: slot the partner in directly beside them
    fn place_extra_partners(&mut self, p: usize, offset: usize) {
        for q in self.kin.partners(p) {
            if std::mem::replace(&mut self.seen[q], true) {
                continue;
            }
            let beside =
                self.row(p).iter().position(|r| *r == p).filter(|_| self.generation[&p] == self.generation[&q]);
            let row = self.row(q);
            row.insert(beside.map_or(row.len(), |at| at + offset), q);
            self.place_children(q);
        }
    }

    /// A person with everyone reached through their parents
    fn place_kin(&mut self, p: usize, edge: Edge) {
        if self.seen[p] {
            return;
        }
        let kin = self.kin;
        let family = kin.born_into[p].map(|f| &kin.families[f]);
        let group = family.map_or(vec![p], |f| f.children.clone());
        let siblings: Vec<usize> = group.iter().copied().filter(|c| *c != p && !self.seen[*c]).collect();
        self.seen[p] = true;
        siblings.iter().for_each(|s| self.seen[*s] = true);

        if edge == Edge::Left {
            self.row(p).push(p);
            self.place_children(p);
            siblings.into_iter().for_each(|s| self.place_down(s));
            self.place_parents(family);
            return;
        }
        self.place_parents(family);
        if edge == Edge::Right {
            siblings.into_iter().for_each(|s| self.place_down(s));
            self.row(p).push(p);
            return;
        }
        for c in group {
            if c == p {
                self.row(p).push(p);
            } else if siblings.contains(&c) {
                self.place_down(c);
            }
        }
    }

    fn place_parents(&mut self, family: Option<&Family>) {
        let parents = family.map_or(&[][..], |f| &f.parents);
        for (p, edge) in parents.iter().zip([Edge::Right, Edge::Left]) {
            self.place_kin(*p, edge);
        }
        for (p, offset) in parents.iter().zip([0, 1]) {
            self.place_extra_partners(*p, offset);
        }
    }
}

// ---------- 3. horizontal positions ----------

/// Neighbouring partners move as one
struct Unit {
    people: Vec<usize>,
    x: f32,
    width: f32,
    gap: f32, // minimum space before this unit
    /// Siblings without children stay packed against the nearest sibling who has some
    anchor: Option<(usize, f32)>,
}

struct Positions<'a> {
    kin: &'a Kin,
    units: Vec<Unit>,
    rows: Vec<Range<usize>>,
    /// Unit of each person, and their place in it
    place: HashMap<usize, (usize, usize)>,
}

fn middle_of(xs: impl Iterator<Item = f32>) -> f32 {
    let (min, max) = xs.fold((f32::MAX, f32::MIN), |(min, max), x| (min.min(x), max.max(x)));
    (min + max) / 2.0
}

impl<'a> Positions<'a> {
    fn new<'r>(kin: &'a Kin, rows: impl Iterator<Item = &'r Vec<usize>>) -> Self {
        let mut all = Positions { kin, units: Vec::new(), rows: Vec::new(), place: HashMap::new() };
        for row in rows {
            let start = all.units.len();
            for &p in row {
                let previous = all.units[start..].last_mut();
                let neighbour = previous.as_ref().map(|u| *u.people.last().unwrap());
                if let (Some(unit), true) = (previous, neighbour.is_some_and(|q| kin.partners(q).contains(&p))) {
                    unit.people.push(p);
                    unit.width += COUPLE_GAP + CARD.width;
                } else {
                    let siblings =
                        neighbour.is_some_and(|q| kin.born_into[p].is_some() && kin.born_into[p] == kin.born_into[q]);
                    let gap = if siblings { SIBLING_GAP } else { FAMILY_GAP };
                    let x = all.units[start..].last().map_or(0.0, |u| u.x + u.width + gap);
                    all.units.push(Unit { people: vec![p], x, width: CARD.width, gap, anchor: None });
                }
                let last = all.units.len() - 1;
                all.place.insert(p, (last, all.units[last].people.len() - 1));
            }
            // positions are still packed, so distances can be measured
            let row = start..all.units.len();
            for i in row.clone() {
                all.units[i].anchor = all.anchor(i, row.clone());
            }
            all.rows.push(row);
        }
        all
    }

    fn anchor(&self, i: usize, row: Range<usize>) -> Option<(usize, f32)> {
        let has_children = |u: &Unit| u.people.iter().any(|p| !self.kin.children(*p).is_empty());
        let born_into = |u: &Unit| u.people.iter().filter_map(|p| self.kin.born_into[*p]).collect::<Vec<_>>();
        let unit = &self.units[i];
        let family = *born_into(unit).first()?;
        if has_children(unit) {
            return None;
        }
        let near = row.filter(|j| has_children(&self.units[*j]) && born_into(&self.units[*j]).contains(&family));
        let nearest = near.min_by_key(|j| j.abs_diff(i))?;
        Some((nearest, unit.x - self.units[nearest].x))
    }

    fn centre(&self, p: usize) -> f32 {
        let (unit, at) = self.place[&p];
        self.units[unit].x + at as f32 * (CARD.width + COUPLE_GAP) + CARD.width / 2.0
    }

    fn middle(&self, people: &[usize]) -> f32 {
        middle_of(people.iter().map(|p| self.centre(*p)))
    }

    /// How far a family's children are to the right of its parents
    fn lean(&self, f: &Family) -> f32 {
        if f.children.is_empty() { 0.0 } else { self.middle(&f.children) - self.middle(&f.parents) }
    }

    fn relax(&mut self, row: Range<usize>) {
        let mut want: Vec<f32> = row.clone().map(|i| self.wanted(i, &row)).collect();
        for i in row.clone() {
            if let Some((nearest, offset)) = self.units[i].anchor {
                want[i - row.start] = want[nearest - row.start] + offset;
            }
        }
        settle(&mut self.units[row], &want);
    }

    fn wanted(&self, i: usize, row: &Range<usize>) -> f32 {
        let unit = &self.units[i];
        let (mut sum, mut weight) = (0.0, 0.0);
        let mut pull = |distance: f32, strength: f32| {
            sum += distance * strength;
            weight += strength;
        };
        for p in &unit.people {
            if let Some(f) = self.kin.born_into[*p] {
                pull(-self.lean(&self.kin.families[f]), 1.0);
            }
            for f in self.kin.own_families(*p).filter(|f| !f.children.is_empty()) {
                pull(self.lean(f), 1.0);
            }
        }
        // a weak pull towards the neighbours keeps gaps from growing without need
        if i > row.start {
            let left = &self.units[i - 1];
            pull(left.x + left.width + unit.gap - unit.x, NEIGHBOUR_PULL);
        }
        if i + 1 < row.end {
            let right = &self.units[i + 1];
            pull(right.x - right.gap - unit.width - unit.x, NEIGHBOUR_PULL);
        }
        if weight > 0.0 { unit.x + sum / weight } else { unit.x }
    }

    /// Families tied together by remarriages can keep pushing each other apart instead of
    /// settling, so this keeps the best arrangement seen: short connectors, narrow tree.
    fn settle_all(&mut self) {
        let mut best = (f32::INFINITY, Vec::new());
        for _ in 0..80 {
            let rows = self.rows.clone();
            rows.iter().chain(rows.iter().rev()).for_each(|row| self.relax(row.clone()));
            let left = self.units.iter().map(|u| u.x).fold(f32::INFINITY, f32::min);
            let right = self.units.iter().map(|u| u.x + u.width).fold(f32::NEG_INFINITY, f32::max);
            let cost = right - left + self.kin.families.iter().map(|f| self.lean(f).abs()).sum::<f32>();
            if cost < best.0 {
                best = (cost, self.units.iter().map(|u| u.x - left + PAD).collect());
            }
        }
        self.units.iter_mut().zip(best.1).for_each(|(unit, x)| unit.x = x);
    }
}

/// Moves units as close as possible to where they want to be, keeping order and gaps
/// (least squares, pool-adjacent-violators)
fn settle(units: &mut [Unit], want: &[f32]) {
    let mut blocks: Vec<(f32, usize)> = Vec::new(); // sum and number of the units in it
    let mut offsets = Vec::new();
    let mut offset = 0.0;
    for (i, unit) in units.iter().enumerate() {
        if i > 0 {
            offset += units[i - 1].width + unit.gap;
        }
        offsets.push(offset);
        let mut block = (want[i] - offset, 1);
        while let Some(last) = blocks.pop_if(|b| b.0 / b.1 as f32 > block.0 / block.1 as f32) {
            block = (last.0 + block.0, last.1 + block.1);
        }
        blocks.push(block);
    }
    let places = blocks.into_iter().flat_map(|(sum, n)| std::iter::repeat_n(sum / n as f32, n));
    for ((unit, x), offset) in units.iter_mut().zip(places).zip(offsets) {
        unit.x = x + offset;
    }
}

// ---------- rows and connectors ----------

fn connect(
    kin: &Kin,
    generation: &HashMap<usize, i32>,
    rows: BTreeMap<i32, Vec<usize>>,
    positions: &Positions,
) -> Layout {
    let centre = |p: &usize| positions.centre(*p);
    let adjacent = |f: &Family| match f.parents[..] {
        [a, b] => {
            let (a, b) = (positions.place[&a], positions.place[&b]);
            a.0 == b.0 && a.1.abs_diff(b.1) == 1
        }
        _ => true,
    };

    // Horizontal connector runs under the same row get separate lanes when they overlap.
    let mut lanes: Vec<usize> = vec![0; kin.families.len()];
    let mut layout = Layout::default();
    let mut y = PAD;
    for (g, people) in rows {
        let lowest = |f: &Family| f.parents.iter().map(|p| generation[p]).max() == Some(g);
        let mut runs: Vec<(f32, f32, usize)> = Vec::new();
        for (i, f) in kin.families.iter().enumerate() {
            if !lowest(f) || (f.children.is_empty() && adjacent(f)) {
                continue;
            }
            let ends =
                if adjacent(f) { vec![positions.middle(&f.parents)] } else { f.parents.iter().map(centre).collect() };
            let xs = || f.children.iter().map(centre).chain(ends.iter().copied());
            runs.push((xs().fold(f32::MAX, f32::min), xs().fold(f32::MIN, f32::max), i));
        }
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut ends: Vec<f32> = Vec::new();
        for (from, to, family) in runs {
            let lane = ends.iter().position(|end| end + 12.0 < from).unwrap_or(ends.len());
            ends.resize(ends.len().max(lane + 1), to);
            ends[lane] = to;
            lanes[family] = lane;
        }

        layout.cards.extend(people.iter().map(|p| (*p, point(centre(p) - CARD.width / 2.0, y))));
        layout.rows.push((y, people));
        y += CARD.height + 56.0 + ends.len().saturating_sub(1) as f32 * LANE;
    }
    let right = positions.units.iter().map(|u| u.x + u.width).fold(0.0, f32::max);
    layout.size = size(right + PAD, y - 56.0 + PAD);

    for (f, lane) in kin.families.iter().zip(lanes) {
        let top = |p: &usize| layout.cards[p].y;
        let bottom = f.parents.iter().map(top).fold(f32::MIN, f32::max) + CARD.height;
        let bus = bottom + 28.0 + lane as f32 * LANE;
        let together = adjacent(f);
        if let [a, b] = &f.parents[..] {
            let points = if together {
                let left = centre(a).min(centre(b)) + CARD.width / 2.0;
                let middle = top(a) + CARD.height / 2.0;
                vec![point(left, middle), point(left + COUPLE_GAP, middle)]
            } else {
                let ends = [(centre(a), top(a) + CARD.height), (centre(b), top(b) + CARD.height)];
                vec![
                    point(ends[0].0, ends[0].1),
                    point(ends[0].0, bus),
                    point(ends[1].0, bus),
                    point(ends[1].0, ends[1].1),
                ]
            };
            layout.links.push(((f.parents.clone(), None), points));
        }
        let x = positions.middle(&f.parents);
        let start = match (f.parents.len(), together) {
            (1, _) => bottom,
            (_, true) => bottom - CARD.height / 2.0,
            (_, false) => bus,
        };
        for c in &f.children {
            // almost above the child: straight down, without a tiny step
            let x = if (x - centre(c)).abs() < 8.0 { centre(c) } else { x };
            let points = vec![point(x, start), point(x, bus), point(centre(c), bus), point(centre(c), top(c))];
            layout.links.push(((f.parents.clone(), Some(*c)), points));
        }
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kin::tests::people;

    type Relatives<'a> = &'a [(&'a [usize], &'a [usize])];

    fn check(name: &str, relatives: Relatives, tidy: bool) {
        let people = people(relatives);
        let kin = Kin::new(&people, |_| true);
        let l = layout(&kin, 0..people.len(), 0);
        assert_eq!(l.cards.len(), people.len(), "{name}: everyone is placed");
        let cards: Vec<Point<f32>> = l.cards.values().copied().collect();
        for (i, a) in cards.iter().enumerate() {
            assert!(a.x.is_finite() && a.y.is_finite(), "{name}: finite position");
            for b in &cards[..i] {
                assert!(a.y != b.y || (a.x - b.x).abs() >= CARD.width - 0.05, "{name}: cards overlap");
                assert!(a.y == b.y || (a.y - b.y).abs() >= CARD.height, "{name}: rows overlap");
            }
        }
        if !tidy {
            return;
        }
        let mut runs: Vec<(f32, f32, f32)> = Vec::new();
        for f in &kin.families {
            let parents: Vec<Point<f32>> = f.parents.iter().map(|p| l.cards[p]).collect();
            if let [a, b] = parents[..] {
                assert_eq!(a.y, b.y, "{name}: partners share a row");
                assert!((a.x - b.x).abs() < CARD.width * 1.5, "{name}: partners are neighbours");
            }
            let xs = || f.children.iter().map(|c| l.cards[c].x);
            assert!(f.children.iter().all(|c| l.cards[c].y > parents[0].y), "{name}: child below parents");
            if let Some(c) = f.children.first() {
                let run = (l.cards[c].y, xs().fold(f32::MAX, f32::min), xs().fold(f32::MIN, f32::max));
                assert!(runs.iter().all(|r| r.0 != run.0 || r.2 < run.1 || run.2 < r.1), "{name}: siblings interleave");
                runs.push(run);
            }
        }
    }

    #[test]
    fn places_everyone() {
        check("single person", &[(&[], &[])], true);
        check("unconnected people", &[(&[], &[]), (&[], &[]), (&[1], &[])], false);
        check("partners without children", &[(&[], &[1]), (&[], &[0])], true);
        let marriages: Relatives =
            &[(&[1, 2], &[]), (&[], &[]), (&[], &[]), (&[], &[]), (&[], &[]), (&[1, 3], &[]), (&[1, 4], &[])];
        check("three marriages", marriages, false);
        let cousins: Relatives = &[
            (&[2, 3], &[]),
            (&[4, 5], &[]),
            (&[6, 7], &[]),
            (&[], &[]),
            (&[6, 7], &[]),
            (&[], &[]),
            (&[], &[]),
            (&[], &[]),
        ];
        check("cousins", cousins, true);
        let uncle: Relatives = &[(&[1, 2], &[]), (&[4, 5], &[]), (&[3], &[]), (&[4, 5], &[]), (&[], &[]), (&[], &[])];
        check("uncle marries niece", uncle, false);
        check("mistake: own ancestor", &[(&[1], &[]), (&[0], &[]), (&[2], &[])], false);
    }

    /// Remarriages across several families must not blow the tree up sideways
    #[test]
    fn tangled_families_stay_narrow() {
        let mut relatives: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
        for i in 0..40 {
            let up = if i > 2 { i * 7 % (i - 1) * 4 } else { 0 };
            relatives.push((if i > 2 { vec![up, up + 1] } else { vec![] }, vec![]));
            relatives.push((vec![], vec![i * 4, i * 4 + 2]));
            relatives.push((if i > 5 { vec![(i - 4) * 4 + 2] } else { vec![] }, vec![]));
            relatives.push((vec![i * 4 + 2, i * 4 + 1], vec![]));
        }
        let relatives: Vec<(&[usize], &[usize])> = relatives.iter().map(|(a, b)| (&a[..], &b[..])).collect();
        let kin = Kin::new(&people(&relatives), |_| true);
        let l = layout(&kin, 0..relatives.len(), 0);
        let widest = l.rows.iter().map(|r| r.1.len()).max().unwrap() as f32 * 184.0;
        assert!(l.size.width < widest * 5.0, "{} wide, widest row {widest}", l.size.width);
    }
}
