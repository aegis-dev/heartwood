//! Who is related to whom, and who of them is on the canvas: the main line of the home person,
//! plus the close relatives of whoever is being looked at. People are places in the project's list.

use crate::dates::year_of;
use crate::project::Person;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Default)]
pub struct Family {
    pub parents: Vec<usize>,
    pub children: Vec<usize>,
}

/// The families that a set of people form among themselves
#[derive(Default)]
pub struct Kin {
    pub families: Vec<Family>,
    /// Places in `families`: the one someone was born into, and those they are a parent in
    pub born_into: Vec<Option<usize>>,
    pub own: Vec<Vec<usize>>,
}

impl Kin {
    pub fn new(people: &[Person], shown: impl Fn(usize) -> bool) -> Self {
        let mut families: Vec<Family> = Vec::new();
        let mut places: HashMap<Vec<usize>, usize> = HashMap::new();
        let mut family = |mut parents: Vec<usize>| {
            parents.sort();
            parents.dedup();
            let place = *places.entry(parents.clone()).or_insert(families.len());
            if place == families.len() {
                families.push(Family { parents, children: Vec::new() });
            }
            place
        };
        let shown_people = || (0..people.len()).filter(|p| shown(*p));
        let mut children = Vec::new();
        for p in shown_people() {
            let parents: Vec<usize> = people[p].parents.iter().copied().filter(|q| *q != p && shown(*q)).collect();
            if !parents.is_empty() {
                children.push((family(parents), p));
            }
        }
        for p in shown_people() {
            for q in people[p].partners.iter().filter(|q| **q != p && shown(**q)) {
                family(vec![p, *q]);
            }
        }

        let mut kin = Kin { families, born_into: vec![None; people.len()], own: vec![Vec::new(); people.len()] };
        for (f, child) in children {
            kin.families[f].children.push(child);
            kin.born_into[child] = Some(f);
        }
        for (i, f) in kin.families.iter_mut().enumerate() {
            f.parents.sort_by_key(|p| people[*p].sex.as_deref() == Some("F")); // husband left, wife right
            f.children.sort_by_key(|c| people[*c].born.as_deref().and_then(year_of).unwrap_or(i32::MAX));
            f.parents.iter().for_each(|p| kin.own[*p].push(i));
        }
        kin
    }

    pub fn parents(&self, p: usize) -> &[usize] {
        self.born_into[p].map_or(&[], |f| &self.families[f].parents)
    }
    pub fn own_families(&self, p: usize) -> impl Iterator<Item = &Family> {
        self.own[p].iter().map(|f| &self.families[*f])
    }
    pub fn children(&self, p: usize) -> Vec<usize> {
        self.own_families(p).flat_map(|f| f.children.iter().copied()).collect()
    }
    pub fn partners(&self, p: usize) -> Vec<usize> {
        self.own_families(p).flat_map(|f| f.parents.iter().copied()).filter(|q| *q != p).collect()
    }
    /// Half-siblings included
    pub fn siblings(&self, p: usize) -> Vec<usize> {
        let mut seen = HashSet::from([p]);
        self.parents(p).iter().flat_map(|q| self.children(*q)).filter(|s| seen.insert(*s)).collect()
    }

    /// Someone with all their ancestors and descendants
    pub fn line(&self, p: usize) -> BTreeSet<usize> {
        let mut line = self.ancestors(p);
        line.extend(self.descendants(p));
        line
    }

    pub fn main_line(&self, home: usize) -> BTreeSet<usize> {
        let mut line = self.line(home);
        for p in self.descendants(home) {
            line.extend(self.partners(p));
        }
        line
    }

    /// Relatives to announce on someone's card. Children of people on the main line are left out:
    /// they are counted as siblings of the child who is shown.
    fn announced(&self, p: usize, main: &BTreeSet<usize>) -> Vec<usize> {
        let children = if main.contains(&p) { Vec::new() } else { self.children(p) };
        [self.siblings(p), self.partners(p), children].concat()
    }

    pub fn hidden(&self, p: usize, visible: &BTreeSet<usize>, main: &BTreeSet<usize>) -> usize {
        self.announced(p, main).into_iter().filter(|q| !visible.contains(q)).collect::<HashSet<_>>().len()
    }

    /// The main line, the announced relatives of pinned people and all close relatives of the
    /// person being inspected, each with whoever links them to the main line
    pub fn visible(
        &self,
        main: &BTreeSet<usize>,
        pinned: &HashSet<usize>,
        inspecting: Option<usize>,
    ) -> BTreeSet<usize> {
        let mut visible = main.clone();
        for &p in pinned.iter().chain(&inspecting) {
            visible.insert(p);
            visible.extend(self.path_to(p, main));
            if inspecting == Some(p) {
                visible
                    .extend([self.parents(p).to_vec(), self.siblings(p), self.partners(p), self.children(p)].concat());
            } else {
                visible.extend(self.announced(p, main));
            }
        }
        visible
    }

    /// With the person
    pub fn ancestors(&self, p: usize) -> BTreeSet<usize> {
        reach(p, |q| self.parents(q).to_vec())
    }

    pub fn descendants(&self, p: usize) -> BTreeSet<usize> {
        reach(p, |q| self.children(q))
    }

    fn path_to(&self, p: usize, main: &BTreeSet<usize>) -> Vec<usize> {
        let mut came_from = HashMap::from([(p, p)]);
        let mut queue = VecDeque::from([p]);
        while let Some(at) = queue.pop_front() {
            if main.contains(&at) {
                let step = |q: &usize| Some(came_from[q]).filter(|next| next != q);
                return std::iter::successors(Some(at), step).collect();
            }
            for next in [self.parents(at).to_vec(), self.children(at), self.partners(at)].concat() {
                came_from.entry(next).or_insert_with(|| {
                    queue.push_back(next);
                    at
                });
            }
        }
        Vec::new()
    }

    /// The youngest of those without children, where the tree starts. Not someone without any relatives.
    pub fn home(&self, people: &[Person]) -> usize {
        let year = |p: usize| people[p].born.as_deref().and_then(year_of).unwrap_or(-9999);
        let childless = (0..people.len()).filter(|p| self.children(*p).is_empty());
        let alone = |p: usize| self.born_into[p].is_none() && self.own[p].is_empty();
        childless.min_by_key(|p| (alone(*p), -year(*p))).unwrap_or(0)
    }
}

fn reach(start: usize, next: impl Fn(usize) -> Vec<usize>) -> BTreeSet<usize> {
    let mut found = BTreeSet::from([start]);
    let mut queue = vec![start];
    while let Some(p) = queue.pop() {
        queue.extend(next(p).into_iter().filter(|q| found.insert(*q)));
    }
    found
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// (parents, partners) of each person
    pub fn people(relatives: &[(&[usize], &[usize])]) -> Vec<Person> {
        let person = |(parents, partners): &(&[usize], &[usize])| Person {
            parents: parents.to_vec(),
            partners: partners.to_vec(),
            ..Default::default()
        };
        relatives.iter().map(person).collect()
    }

    #[test]
    fn who_is_shown_when() {
        const ME: usize = 0;
        const DAD: usize = 1;
        const AUNT: usize = 3;
        const UNCLE: usize = 4;
        const COUSIN: usize = 5;
        const GRANDPA: usize = 6;
        const OTHER: usize = 10;
        const HALF: usize = 11;
        let people = people(&[
            (&[1, 2], &[]),
            (&[6, 7], &[]),
            (&[], &[]),
            (&[6, 7], &[]),
            (&[], &[AUNT]),
            (&[4, 3], &[]),
            (&[], &[OTHER]),
            (&[], &[]),
            (&[0], &[9]), // my child
            (&[], &[]),
            (&[], &[]),
            (&[6, 10], &[]),
        ]);
        let kin = Kin::new(&people, |_| true);
        let none = HashSet::new();
        let main = kin.main_line(ME);
        assert_eq!(main, BTreeSet::from([0, 1, 2, 6, 7, 8, 9]));
        assert_eq!(kin.visible(&main, &none, None), main);
        assert_eq!(kin.hidden(DAD, &main, &main), 2, "sister and half-sister");
        assert_eq!(kin.hidden(GRANDPA, &main, &main), 1, "children are left to the siblings");
        let open = kin.visible(&main, &HashSet::from([DAD]), None);
        assert!(open.contains(&AUNT) && open.contains(&HALF) && open.len() == main.len() + 2);
        assert_eq!(kin.hidden(AUNT, &open, &main), 2);
        let cousin = kin.visible(&main, &none, Some(COUSIN));
        assert!([AUNT, UNCLE, COUSIN].iter().all(|p| cousin.contains(p)), "with the link to the main line");
    }

    #[test]
    fn home_has_relatives() {
        let mut people = people(&[(&[1], &[]), (&[], &[]), (&[], &[])]);
        people[2].born = Some("2020".into());
        assert_eq!(Kin::new(&people, |_| true).home(&people), 0);
    }

    #[test]
    fn loops_end() {
        let kin = Kin::new(&people(&[(&[1], &[]), (&[0], &[])]), |_| true);
        assert_eq!(kin.main_line(0).len(), 2);
    }
}
