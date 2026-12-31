//! The canvas: a pannable, zoomable family tree. Every person appears exactly once.

use crate::app::App;
use crate::dates::{short_year, year_of, year_text};
use crate::kin::Kin;
use crate::layout::{CARD, Layout, LinkKey, layout};
use crate::overview::{Mark, color};
use crate::project::Person;
use crate::theme::{mix, tree_colors};
use gpui_kit::TestSupportExt;
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Icon, StyledExt};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, PathBuilder, PinchEvent, Pixels, Point, Role, ScrollEvent, Size, StatefulInteractiveElement, Styled,
    Window, canvas, div, point, prelude::FluentBuilder, px,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Instant;

const MOVE_TIME: f32 = 0.8;
const ZOOM_TIME: f32 = 0.25;
const MIN_SCALE: f32 = 0.02;
const MAX_SCALE: f32 = 2.0;

pub fn display_name(p: &Person) -> &str {
    if p.name.is_empty() { "Name unknown" } else { &p.name }
}

pub fn years(p: &Person) -> String {
    let year = |date: &Option<String>| date.as_deref().and_then(short_year);
    match (year(&p.born), year(&p.died)) {
        (Some(born), Some(died)) => format!("{born} – {died}"),
        (Some(born), None) if p.deceased => format!("{born} – ?"),
        (Some(born), None) => format!("born {born}"),
        (None, Some(died)) => format!("died {died}"),
        (None, None) if p.deceased => "deceased".into(),
        (None, None) => String::new(),
    }
}

/// Where the tree is on the canvas
#[derive(Clone, Copy)]
struct Camera {
    offset: Point<f32>,
    scale: f32,
}

impl Camera {
    /// From the tree to the canvas
    fn at(&self, p: Point<f32>) -> Point<f32> {
        self.offset + p * self.scale
    }
    fn zoom(&mut self, factor: f32, keep: Point<f32>) {
        let scale = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        self.offset = keep - (keep - self.offset) * (scale / self.scale);
        self.scale = scale;
    }
    fn center(&mut self, card: Point<f32>, size: Size<f32>) {
        self.offset = middle(size) - (card + middle(CARD)) * self.scale;
    }
}

/// Something to do in the next frame, when the size of the canvas is known
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Go {
    /// The first look at a tree
    Open,
    /// Show the tree as it is now, after files changed
    Refresh,
    Person(usize),
    /// Nobody is being inspected any more
    Close,
    Relatives(usize),
    Everyone,
    Fit,
    Zoom(f32),
}

/// From one arrangement to the next
struct Motion {
    start: Instant,
    time: f32,
    from: Shown,
    camera: Camera,
    to_camera: Camera,
    /// Takes a straight path across the screen, so the eye can follow it. New people unfold from here.
    anchor: Option<usize>,
    /// The user has taken over
    free_camera: bool,
}

/// An arrangement as it is on the screen
#[derive(Clone, Default)]
struct Shown {
    cards: BTreeMap<usize, (Point<f32>, f32)>, // with their opacity
    links: HashMap<LinkKey, (Vec<Point<f32>>, f32)>,
    rows: Vec<f32>,
}

#[derive(Default)]
pub struct Tree {
    pub next: Option<Go>,
    pub everyone: bool,
    /// Open in the panel: their close relatives are shown too
    pub inspecting: Option<usize>,
    /// People whose "+3" was clicked
    pinned: HashSet<usize>,
    home: usize,
    kin: Kin,
    layout: Layout,
    /// How many relatives of each person are not shown
    hidden: HashMap<usize, usize>,
    /// Ancestors of the home person whose parents are not in the tree: here it can grow
    ends: BTreeSet<usize>,
    /// How far the research about each person is, in the view of that. Empty in the view of the tree.
    pub marks: Vec<Mark>,
    /// The ancestors and descendants of the selected person
    line: BTreeSet<usize>,
    camera: Option<Camera>,
    motion: Option<Motion>,
    room: Size<f32>,
    /// The pointer, while it drags the canvas
    drag: Option<Point<Pixels>>,
    /// The press became a drag, so letting go of it is not a click
    dragged: bool,
}

impl Tree {
    /// After the project was read again: `moved` says where each person is in the new list
    pub fn remap(&mut self, moved: impl Fn(usize) -> Option<usize>) {
        self.inspecting = self.inspecting.and_then(&moved);
        self.pinned = self.pinned.iter().filter_map(|p| moved(*p)).collect();
        self.home = moved(self.home).unwrap_or(0);
        // what is on the screen now, so that the next step can start from it
        let all = |people: &[usize]| people.iter().map(|p| moved(*p)).collect::<Option<Vec<_>>>();
        let layout = std::mem::take(&mut self.layout);
        self.layout.cards = layout.cards.into_iter().filter_map(|(p, at)| Some((moved(p)?, at))).collect();
        let link = |((parents, child), points): (LinkKey, _)| {
            Some(((all(&parents)?, if child.is_some() { Some(moved(child?)?) } else { None }), points))
        };
        self.layout.links = layout.links.into_iter().filter_map(link).collect();
        self.layout.rows = layout.rows;
        // not halfway to where it was going
        if let Some(motion) = self.motion.take().filter(|motion| !motion.free_camera) {
            self.camera = Some(motion.to_camera);
        }
        self.next = Some(Go::Refresh);
    }

    fn arrange(&mut self, people: &[Person]) {
        self.kin = Kin::new(people, |_| true);
        self.home = self.kin.home(people);
        let main = self.kin.main_line(self.home);
        let visible = if self.everyone {
            (0..people.len()).collect()
        } else {
            self.kin.visible(&main, &self.pinned, self.inspecting)
        };
        let shown = Kin::new(people, |p| visible.contains(&p));
        self.layout = layout(&shown, visible.iter().copied(), self.home);
        self.hidden = visible.iter().map(|p| (*p, self.kin.hidden(*p, &visible, &main))).collect();
        self.line = self.kin.line(self.selected());
        self.ends = self.kin.ancestors(self.home);
        self.ends.retain(|p| self.kin.parents(*p).is_empty());
        if visible.is_subset(&self.line) {
            self.line.clear(); // nothing to set it apart from
        }
    }

    fn selected(&self) -> usize {
        self.inspecting.unwrap_or(self.home)
    }

    fn go(&mut self, go: Go, people: &[Person], size: Size<f32>, now: Instant) {
        let old = self.shown(now);
        let camera = self.camera.unwrap_or(Camera { offset: Point::default(), scale: 1.0 });
        let anchor = match go {
            Go::Open => None,
            Go::Person(p) | Go::Relatives(p) => Some(p),
            _ => Some(self.selected()),
        };
        let anchor = anchor.filter(|p| old.cards.contains_key(p));
        if let Go::Relatives(p) = go
            && !self.pinned.remove(&p)
        {
            self.pinned.insert(p);
        }
        if go == Go::Everyone {
            self.everyone = !self.everyone;
            self.pinned.clear();
        }
        if !matches!(go, Go::Fit | Go::Zoom(_)) {
            self.arrange(people);
        }

        // the anchor stays where it is on the screen, unless the step says otherwise
        let mut target = camera;
        let new_place = anchor.and_then(|p| Some((old.cards[&p].0, *self.layout.cards.get(&p)?)));
        if let Some((from, to)) = new_place {
            target.offset += (from - to) * camera.scale;
        }
        match go {
            Go::Open => target = self.opening_view(size),
            Go::Person(p) => {
                target.scale = camera.scale.max(0.8); // coming from the overview: until names are readable
                target.center(self.layout.cards[&p], size);
            }
            Go::Fit => target = self.fit(size),
            Go::Everyone if self.everyone => target = self.fit(size),
            Go::Everyone => match self.inspecting {
                Some(p) => target.center(self.layout.cards[&p], size),
                None => target = self.opening_view(size),
            },
            // the person looked at may be hidden again: go back to the main line
            Go::Close if new_place.is_none() => target = self.opening_view(size),
            Go::Zoom(factor) => target.zoom(factor, middle(size)),
            Go::Relatives(_) | Go::Close | Go::Refresh => {}
        }
        if matches!(go, Go::Open | Go::Refresh) {
            self.motion = None;
            self.camera = Some(target);
            return;
        }
        let time = if matches!(go, Go::Zoom(_)) { ZOOM_TIME } else { MOVE_TIME };
        self.camera = Some(camera);
        self.motion =
            Some(Motion { start: now, time, from: old, camera, to_camera: target, anchor, free_camera: false });
    }

    fn fit(&self, size: Size<f32>) -> Camera {
        let labels = if size.width > 500.0 { 90.0 } else { 0.0 }; // keep the birth years clear of the cards
        let tree = self.layout.size;
        let scale = ((size.width - labels) / tree.width).min(size.height / tree.height).clamp(MIN_SCALE, 1.0);
        Camera { offset: (point(size.width + labels, size.height) - Point::from(tree) * scale) / 2.0, scale }
    }

    /// The whole main line if it stays readable, else all generations around the home person
    fn opening_view(&self, size: Size<f32>) -> Camera {
        let tree = self.layout.size;
        if (size.width / tree.width).min(size.height / tree.height) >= 0.6 {
            return self.fit(size);
        }
        let mut camera = Camera { offset: Point::default(), scale: (size.height / tree.height).clamp(0.6, 1.0) };
        camera.center(self.layout.cards[&self.home], size);
        camera.offset.y = size.height - tree.height * camera.scale;
        if camera.offset.y > 0.0 {
            camera.offset.y /= 2.0;
        }
        camera
    }

    /// What is on the screen now, part of the way to the current layout if it is moving
    fn shown(&self, now: Instant) -> Shown {
        let Some(motion) = &self.motion else {
            return Shown {
                cards: self.layout.cards.iter().map(|(p, at)| (*p, (*at, 1.0))).collect(),
                links: self.layout.links.iter().map(|(key, points)| (key.clone(), (points.clone(), 1.0))).collect(),
                rows: self.layout.rows.iter().map(|r| r.0).collect(),
            };
        };
        let progress = motion.progress(now);
        let t = ease(progress);
        let from = &motion.from;
        let origin = motion.anchor.map(|p| from.cards[&p].0);
        let leaving = 1.0 - (progress / 0.4).min(1.0);

        // first make room, then show
        let mut shown = Shown::default();
        for (p, (at, opacity)) in &from.cards {
            shown.cards.insert(*p, (*at, opacity * leaving));
        }
        for (p, to) in &self.layout.cards {
            let (at, opacity) = match from.cards.get(p) {
                Some((at, opacity)) => (*at, lerp(*opacity, 1.0, progress)),
                None => (origin.unwrap_or(*to), late(progress, 0.35)),
            };
            shown.cards.insert(*p, (between(at, *to, t), opacity));
        }
        for (key, (points, opacity)) in &from.links {
            shown.links.insert(key.clone(), (points.clone(), opacity * leaving));
        }
        for (key, to) in &self.layout.links {
            let link = match from.links.get(key).filter(|old| old.0.len() == to.len()) {
                Some((points, opacity)) => {
                    (points.iter().zip(to).map(|(a, b)| between(*a, *b, t)).collect(), lerp(*opacity, 1.0, progress))
                }
                None => (to.clone(), late(progress, 0.7)), // once its cards have arrived
            };
            shown.links.insert(key.clone(), link);
        }
        // generations are matched from the bottom: ancestors are added at the top
        for (i, row) in self.layout.rows.iter().enumerate() {
            let old = (i + from.rows.len()).checked_sub(self.layout.rows.len()).map(|i| from.rows[i]);
            shown.rows.push(lerp(old.unwrap_or(row.0), row.0, t));
        }
        shown
    }

    /// Moves on when the user does something
    fn move_by(&mut self, change: Point<Pixels>, zoom: f32, pointer: Point<Pixels>) {
        let Some(camera) = &mut self.camera else { return };
        camera.offset += change.map(f32::from);
        camera.zoom(zoom, pointer.map(f32::from));
        if let Some(motion) = &mut self.motion {
            motion.free_camera = true;
        }
    }

    fn move_camera(&mut self, now: Instant) {
        let Some(motion) = &self.motion else { return };
        let progress = motion.progress(now);
        if !motion.free_camera {
            let t = ease(progress);
            let (from, to) = (motion.camera, motion.to_camera);
            let scale = lerp(from.scale, to.scale, t);
            let ends = motion.anchor.and_then(|p| Some((motion.from.cards[&p].0, *self.layout.cards.get(&p)?)));
            let offset = match ends {
                Some((a, b)) => between(from.at(a), to.at(b), t) - between(a, b, t) * scale,
                None => from.offset + (to.offset - from.offset) * t,
            };
            self.camera = Some(Camera { offset, scale });
        }
        if progress >= 1.0 {
            self.motion = None;
        }
    }

    /// The tree at the top left of an element that is `size` large and starts at `origin` in the window
    pub fn render(
        &mut self,
        people: &[Person],
        origin: Point<Pixels>,
        size: Size<f32>,
        window: &mut Window,
        cx: &mut Context<App>,
    ) -> impl IntoElement + use<> {
        let now = cx.background_executor().now();
        // the overview stays one when the window becomes narrow to make room for another program
        if self.next == Some(Go::Refresh) {
            window.request_animation_frame(); // first the files that changed, then the new size
        } else {
            if self.room != size && !self.marks.is_empty() && self.next.is_none() {
                self.next = Some(Go::Fit);
            }
            self.room = size;
        }
        if let Some(go) = self.next.take() {
            self.go(go, people, size, now);
        }
        let shown = self.shown(now);
        self.move_camera(now);
        if self.motion.is_some() {
            window.request_animation_frame();
        }
        let camera = self.camera.unwrap_or(Camera { offset: Point::default(), scale: 1.0 });
        let on_screen = |at: Point<f32>, width: f32, height: f32| {
            at.x < size.width && at.y < size.height && at.x + width > 0.0 && at.y + height > 0.0
        };

        let mut cards: Vec<_> = shown.cards.iter().collect();
        cards.sort_by(|a, b| a.1.1.total_cmp(&b.1.1)); // people unfold from behind the others
        let cards = cards.into_iter().filter_map(|(&i, &(at, opacity))| {
            let at = camera.at(at);
            let visible = opacity > 0.0 && on_screen(at, CARD.width * camera.scale, CARD.height * camera.scale);
            visible.then(|| self.card(i, &people[i], at, opacity, camera.scale, cx))
        });
        let cards: Vec<AnyElement> = cards.collect();

        div()
            .id("tree")
            .absolute()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .children(self.bands(&shown, people, camera, cx))
            .child(self.connectors(&shown, camera, size, cx))
            .children(cards)
            .on_any_mouse_down(cx.listener(|app, event: &MouseDownEvent, _, _| {
                if event.button != MouseButton::Right {
                    app.tree.drag = Some(event.position);
                    app.tree.dragged = false;
                }
            }))
            .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
                let Some(before) = app.tree.drag else { return };
                if event.pressed_button.is_none() {
                    (app.tree.drag, app.tree.dragged) = (None, false);
                } else if app.tree.dragged || (event.position - before).magnitude() > 4.0 {
                    app.tree.dragged = true;
                    app.tree.drag = Some(event.position);
                    app.tree.move_by(event.position - before, 1.0, Point::default());
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(move |app, event: &ScrollEvent, _, cx| {
                let mut change = event.delta.pixel_delta(px(20.0));
                let mut zoom = 1.0;
                if event.modifiers.control || event.modifiers.platform {
                    zoom = (f32::from(change.y) / 240.0).exp();
                    change = Point::default();
                } else if event.modifiers.shift && change.x == px(0.0) {
                    change = point(change.y, px(0.0));
                }
                app.tree.move_by(change, zoom, event.position - origin);
                cx.notify();
            }))
            .on_pinch(cx.listener(move |app, event: &PinchEvent, _, cx| {
                app.tree.move_by(Point::default(), 1.0 + event.delta, event.position - origin);
                cx.notify();
            }))
    }

    /// Generations, with the years of birth in each
    fn bands(&self, shown: &Shown, people: &[Person], camera: Camera, cx: &Context<App>) -> Vec<AnyElement> {
        let band = |(y, (_, row)): (&f32, &(f32, Vec<usize>))| {
            let years = || row.iter().filter_map(|p| year_of(people[*p].born.as_deref()?));
            let born = years().min().zip(years().max()).map(|(from, to)| {
                let to = if from == to { String::new() } else { format!("–{}", year_text(to)) };
                format!("Born {}{to}", year_text(from))
            });
            div()
                .absolute()
                .left_0()
                .w_full()
                .top(px(camera.at(point(0.0, y - 20.0)).y))
                .h(px((CARD.height + 40.0) * camera.scale))
                .bg(tree_colors(cx).band)
                .pl(px(20.0))
                .pt(px(2.0))
                .text_size(px(13.5))
                .text_color(cx.theme().muted_foreground)
                .children(born)
                .into_any_element()
        };
        shown.rows.iter().zip(&self.layout.rows).map(band).collect()
    }

    fn connectors(
        &self,
        shown: &Shown,
        camera: Camera,
        size: Size<f32>,
        cx: &Context<App>,
    ) -> impl IntoElement + use<> {
        let in_line = |(parents, child): &LinkKey| match child {
            Some(c) => self.line.contains(c) && parents.iter().any(|p| self.line.contains(p)),
            None => parents.iter().all(|p| self.line.contains(p)),
        };
        // highlighted connectors go last so they paint over the plain ones
        let mut links: Vec<_> = shown.links.iter().map(|(key, link)| (in_line(key), key, link)).collect();
        links.sort_by_key(|(marked, key, _)| (*marked, *key));
        let (accent, plain) = (cx.theme().primary, tree_colors(cx).link.into());
        let mut lines = Vec::new();
        for (marked, _, (points, opacity)) in links {
            let points: Vec<_> = points.iter().map(|at| camera.at(*at)).collect();
            let outside = |side: &dyn Fn(&Point<f32>) -> bool| points.iter().all(side);
            if *opacity == 0.0
                || outside(&|p| p.x < -4.0)
                || outside(&|p| p.y < -4.0)
                || outside(&|p| p.x > size.width + 4.0)
                || outside(&|p| p.y > size.height + 4.0)
            {
                continue;
            }
            let (width, color) = if marked { (3.0, accent) } else { (1.5, plain) };
            lines.push((points, (width * camera.scale).max(0.75), color.opacity(*opacity)));
        }
        let paint = move |bounds: gpui_kit::Bounds<Pixels>, _: (), window: &mut Window, _: &mut gpui_kit::App| {
            for (points, width, color) in lines {
                if let Ok(path) = rounded(&points, 8.0 * camera.scale, bounds.origin, px(width)).build() {
                    window.paint_path(path, color);
                }
            }
        };
        canvas(|_, _, _| (), paint).absolute().size_full()
    }

    fn card(
        &self,
        i: usize,
        person: &Person,
        at: Point<f32>,
        opacity: f32,
        scale: f32,
        cx: &Context<App>,
    ) -> AnyElement {
        let theme = cx.theme();
        let colors = tree_colors(cx);
        let mark = self.marks.get(i);
        // in the research the colour of a card says how far it is, so only its frame shows who is selected
        let selected = i == self.selected() && mark.is_none();
        let fill = match person.sex.as_deref() {
            _ if mark.is_some() => {
                let stage = mark.map(|mark| mark.stage).unwrap_or_default();
                // from far away there is nothing but the colour
                mix(theme.background, color(stage, cx), if scale < 0.4 { 0.6 } else { 0.16 }).into()
            }
            _ if selected => theme.primary,
            Some("M") => colors.male.into(),
            Some("F") => colors.female.into(),
            _ => theme.muted,
        };
        let marked = match mark {
            Some(_) => self.inspecting == Some(i),
            None => selected || self.line.contains(&i),
        };
        let (ink, muted) = if selected {
            (theme.primary_foreground, theme.primary_foreground)
        } else {
            (theme.foreground, theme.muted_foreground)
        };
        let (names, surname) = match person.name.rsplit_once(' ') {
            Some((names, surname)) => (names, surname),
            None => (display_name(person), ""),
        };
        let line = |text: &str, height: f32| {
            div().w_full().text_center().truncate().line_height(px(height * scale)).child(text.to_string())
        };
        let years = years(person);
        // the badge has a place of its own in the row, so no text can run into it
        let verified = person.verified.then(|| {
            let ink = if selected { theme.primary_foreground } else { theme.primary };
            Icon::new(IconName::BadgeCheck).size(px(15.0 * scale)).flex_none().text_color(ink)
        });
        let dates = div()
            .h_flex()
            .w_full()
            .h(px(17.0 * scale))
            .justify_center()
            .gap(px(4.0 * scale))
            .text_size(px(font_size(13.0, scale)))
            .text_color(muted)
            .children(verified)
            .when(!years.is_empty(), |row| row.child(line(&years, 17.0).w_auto().min_w_0()));
        let there = self.layout.cards.contains_key(&i); // not on the way out

        let card = div()
            .id(("card", i))
            .role(Role::Button)
            .aria_label(display_name(person).to_string())
            .test_support()
            .size_full()
            .v_flex()
            .justify_center()
            .px(px(8.0 * scale))
            .rounded(px(10.0 * scale))
            .border(px(if marked { (2.0 * scale).max(1.0) } else { 1.0 }))
            .border_color(if marked { theme.primary } else { colors.border.into() })
            .bg(fill)
            .text_color(ink)
            .when(scale >= 0.25, |card| {
                card.text_size(px(font_size(16.0, scale)))
                    .child(line(names, 19.0).when(person.name.is_empty(), |name| name.text_color(muted)))
                    .when(!surname.is_empty(), |card| card.child(line(surname, 19.0).font_weight(FontWeight::BOLD)))
                    .when(person.verified || !years.is_empty(), |card| card.child(dates))
            })
            .when(there, |card| {
                card.cursor_pointer()
                    .tab_index(0)
                    .hover(|style| style.border_color(theme.primary))
                    .focus_visible(|style| style.border_color(theme.primary).shadow_md())
                    .on_click(cx.listener(move |app, _, window, cx| {
                        if !app.tree.dragged {
                            app.click_person(i, window, cx);
                        }
                    }))
            });
        div()
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(CARD.width * scale))
            .h(px(CARD.height * scale))
            .opacity(opacity)
            .child(card)
            .children((there && scale >= 0.2).then(|| self.more(i, scale, cx)).flatten())
            .children(mark.filter(|_| there && scale >= 0.4).map(|mark| stage(mark, scale, cx)))
            .children(
                (there && mark.is_some() && scale >= 0.4 && self.ends.contains(&i)).then(|| self.end(i, scale, cx)),
            )
            .into_any_element()
    }

    /// The badge that shows relatives who are not on the canvas
    fn more(&self, i: usize, scale: f32, cx: &Context<App>) -> Option<impl IntoElement + use<>> {
        let hidden = self.hidden.get(&i).copied().unwrap_or(0);
        let open = self.pinned.contains(&i) && self.inspecting != Some(i) && !self.everyone;
        if hidden == 0 && !open {
            return None;
        }
        let relatives = if hidden == 1 { "relative" } else { "relatives" };
        let tip = if open { "Hide relatives".into() } else { format!("Show {hidden} more {relatives}") };
        let theme = cx.theme();
        let badge = div()
            .id(("more", i))
            .role(Role::Button)
            .aria_label(tip.clone())
            .occlude()
            .absolute()
            .top(px(-12.0 * scale))
            .right(px(-11.0 * scale))
            .min_w(px(28.0 * scale))
            .h(px(24.0 * scale))
            .px(px(5.0 * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(theme.primary)
            .bg(theme.background)
            .text_color(theme.primary)
            .text_size(px(font_size(13.0, scale)))
            .cursor_pointer()
            .hover(|style| style.bg(theme.primary).text_color(theme.primary_foreground))
            .child(if open { "−".into() } else { format!("+{hidden}") })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.tree.next = Some(Go::Relatives(i));
                cx.notify();
            }));
        Some(badge)
    }

    /// Over an ancestor whose parents are not known
    fn end(&self, i: usize, scale: f32, cx: &Context<App>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let line = div().w(px(1.0)).h(px(11.0 * scale)).bg(theme.muted_foreground.opacity(0.6));
        let label = div()
            .id(("end", i))
            .px(px(10.0 * scale))
            .line_height(px(22.0 * scale))
            .rounded(px(7.0 * scale))
            .border_1()
            .border_dashed()
            .border_color(theme.muted_foreground.opacity(0.7))
            .bg(theme.background)
            .text_color(theme.muted_foreground)
            .text_size(px(font_size(12.5, scale)))
            .cursor_pointer()
            .hover(|style| style.border_color(theme.primary))
            .child("Parents not found yet")
            .on_click(cx.listener(move |app, _, window, cx| app.click_person(i, window, cx)));
        let column = div().absolute().left_0().w_full().top(px(-35.0 * scale)).v_flex().items_center();
        column.child(label).child(line)
    }

    pub fn kin(&self) -> &Kin {
        &self.kin
    }
}

/// On the lower edge of a card
fn stage(mark: &Mark, scale: f32, cx: &Context<App>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (text, ink) = match mark.busy {
        true => ("AI is working".to_string(), theme.primary),
        false => (mark.caption.clone(), color(mark.stage, cx)),
    };
    let label = div()
        .max_w_full()
        .truncate()
        .px(px(8.0 * scale))
        .line_height(px(17.0 * scale))
        .rounded_full()
        .border_1()
        .border_color(ink)
        .bg(if mark.busy { ink } else { theme.background })
        .text_color(if mark.busy { theme.primary_foreground } else { theme.foreground })
        .text_size(px(font_size(12.0, scale)))
        .child(text);
    div().absolute().left_0().w_full().bottom(px(-13.0 * scale)).flex().justify_center().child(label)
}

impl Motion {
    fn progress(&self, now: Instant) -> f32 {
        ((now - self.start).as_secs_f32() / self.time).min(1.0)
    }
}

fn ease(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t.powi(3) } else { 1.0 - (2.0 - 2.0 * t).powi(3) / 2.0 }
}

/// Every size of every letter is drawn once and kept, so zooming goes in steps
fn font_size(size: f32, scale: f32) -> f32 {
    (size * scale * 2.0).round().max(1.0) / 2.0
}

fn middle(size: Size<f32>) -> Point<f32> {
    point(size.width / 2.0, size.height / 2.0)
}
fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}
fn between(from: Point<f32>, to: Point<f32>, t: f32) -> Point<f32> {
    from + (to - from) * t
}
/// From 0 to 1 in what is left of the time after `start`
fn late(progress: f32, start: f32) -> f32 {
    ((progress - start) / (1.0 - start)).max(0.0)
}

/// A line with its corners rounded off
fn rounded(points: &[Point<f32>], radius: f32, origin: Point<Pixels>, width: Pixels) -> PathBuilder {
    let place = |p: Point<f32>| origin + p.map(px);
    let mut path = PathBuilder::stroke(width);
    path.move_to(place(points[0]));
    for corner in points.windows(3) {
        let (before, at, after) = (corner[0] - corner[1], corner[1], corner[2] - corner[1]);
        let length = |p: Point<f32>| p.x.hypot(p.y).max(0.001);
        let r = radius.min(length(before) / 2.0).min(length(after) / 2.0);
        path.line_to(place(at + before * (r / length(before))));
        path.curve_to(place(at + after * (r / length(after))), place(at));
    }
    path.line_to(place(points[points.len() - 1]));
    path
}
