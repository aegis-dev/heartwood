//! Who belongs to whom, changed from the panel: adding relatives, ending a relation, removing a person.

use crate::app::{App, Outcome, Side};
use crate::form::Form;
use crate::kin::Kin;
use crate::parts::{person_row, title};
use crate::project::{self, PEOPLE, Person};
use crate::tree::{Go, display_name, years};
use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Selectable, Sizable, StyledExt, WindowExt};
use gpui_kit::{
    AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder, px,
};

/// What someone is to the person in the panel
#[derive(Clone, Copy, PartialEq)]
pub enum Relation {
    Parent,
    Partner,
    Child,
    Sibling,
}

impl Relation {
    pub fn name(self) -> &'static str {
        match self {
            Relation::Parent => "parent",
            Relation::Partner => "partner",
            Relation::Child => "child",
            Relation::Sibling => "sibling",
        }
    }

    /// Siblings follow from parents, and so do partners who have a child together
    pub fn can_end(self, kin: &Kin, person: usize, relative: usize) -> bool {
        match self {
            Relation::Parent | Relation::Child => true,
            Relation::Partner => !kin.children(person).iter().any(|c| kin.parents(*c).contains(&relative)),
            Relation::Sibling => false,
        }
    }
}

/// Looks for a relative of the person in the panel, among the people in the tree or as a new one
pub struct Picker {
    pub relation: Relation,
    /// The id of a child's other parent
    with: Option<String>,
    search: Entity<InputState>,
    _subscription: Subscription,
}

impl App {
    pub fn pick(&mut self, relation: Relation, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.tree.inspecting else { return };
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Type a name"));
        search.update(cx, |search, cx| search.focus(window, cx));
        let subscription = cx.subscribe_in(&search, window, |app, search, event, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => {
                let name = search.read(cx).value();
                let first = app.candidates(&name).first().copied();
                match first {
                    Some(relative) => app.choose_relative(relative, window, cx),
                    None => app.new_relative(window, cx),
                }
            }
            _ => {}
        });
        let with = match self.tree.kin().partners(i)[..] {
            [only] if relation == Relation::Child => Some(self.people()[only].id.clone()),
            _ => None,
        };
        self.panel = Side::Picker(Picker { relation, with, search, _subscription: subscription });
        cx.notify();
    }

    fn candidates(&self, typed: &str) -> Vec<usize> {
        if typed.trim().is_empty() {
            return Vec::new();
        }
        self.people_named(typed).filter(|i| Some(*i) != self.tree.inspecting).take(8).collect()
    }

    fn new_relative(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Side::Picker(picker) = &self.panel {
            let name = picker.search.read(cx).value();
            self.form = Some(Form::new_person(name.trim(), window, cx));
            cx.notify();
        }
    }

    fn choose_relative(&mut self, relative: usize, window: &mut Window, cx: &mut Context<Self>) {
        let outcome = self.relate(relative);
        if outcome.is_ok() {
            self.focus.focus(window, cx);
        }
        self.report(outcome, window, cx);
    }

    /// Someone whose file was just made: a relative if one was asked for
    pub fn place_person(&mut self, id: &str) -> Outcome {
        let Some(i) = self.place_of(id) else { return Ok(()) };
        if let Side::Picker(_) = &self.panel { self.relate(i) } else { self.select(i) }
    }

    pub fn place_of(&self, id: &str) -> Option<usize> {
        self.people().iter().position(|p| p.id == id)
    }

    /// Writes the relation that was asked for into the files
    fn relate(&mut self, relative: usize) -> Outcome {
        let (Side::Picker(picker), Some(i)) = (&self.panel, self.tree.inspecting) else { return Ok(()) };
        let people = self.people();
        let kin = Kin::new(people, |_| true);
        let name = |p: usize| display_name(&people[p]);
        let related = || format!("{} is already a {} of {}.", name(relative), picker.relation.name(), name(i));
        let (child, parents) = match picker.relation {
            Relation::Partner => {
                if kin.partners(i).contains(&relative) {
                    return Err(related());
                }
                project::link(&self.dir(), &people[i].id, "partners", &people[relative].id, true)?;
                return self.show_change();
            }
            Relation::Parent => (i, vec![relative]),
            Relation::Child => {
                let with = picker.with.as_ref().and_then(|id| self.place_of(id));
                (relative, [Some(i), with].into_iter().flatten().collect())
            }
            Relation::Sibling => (relative, people[i].parents.clone()),
        };
        let known = &people[child].parents;
        let missing: Vec<usize> = parents.into_iter().filter(|p| !known.contains(p)).collect();
        if missing.is_empty() {
            return Err(related());
        }
        if known.len() + missing.len() > 2 {
            return Err(format!("{} would have more than two parents. Unlink one first.", name(child)));
        }
        let descendants = kin.descendants(child);
        if let Some(loops) = missing.iter().find(|p| descendants.contains(p)) {
            return Err(format!("{} can't be a parent of {}, an ancestor.", name(*loops), name(child)));
        }
        for parent in missing {
            project::link(&self.dir(), &people[child].id, "parents", &people[parent].id, true)?;
        }
        self.show_change()
    }

    pub fn unrelate(&mut self, relation: Relation, relative: usize) -> Outcome {
        let Some(i) = self.tree.inspecting else { return Ok(()) };
        let (person, other) = (&self.people()[i].id, &self.people()[relative].id);
        let end = |of: &str, key: &str, other: &str| project::link(&self.dir(), of, key, other, false);
        match relation {
            Relation::Parent => end(person, "parents", other)?,
            Relation::Child => end(other, "parents", person)?,
            Relation::Partner => {
                end(person, "partners", other)?;
                end(other, "partners", person)?; // either of them can list the other
            }
            Relation::Sibling => {}
        }
        self.show_change()
    }

    /// The person in the panel stays there, and the tree moves to its new shape around them
    fn show_change(&mut self) -> Outcome {
        self.panel = Side::Person;
        self.reload()?;
        self.tree.next = self.tree.inspecting.map(Go::Person);
        Ok(())
    }

    /// `folder` is `PEOPLE`, `SOURCES` or `RESOURCES`
    pub fn ask_to_remove(&mut self, folder: &'static str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let person = self.place_of(id).filter(|_| folder == PEOPLE).map(|i| display_name(&self.people()[i]));
        let title = format!("Remove {}?", person.unwrap_or(id));
        let relatives = if person.is_some() { ", and relatives are no longer linked to this person" } else { "" };
        let about = format!(
            "The file moves to the folder \".trash\" in this project{relatives}. Notes that mention it stay as they are."
        );
        let (id, app) = (id.to_string(), cx.weak_entity());
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (id, app) = (id.clone(), app.clone());
            alert
                .confirm()
                .title(title.clone())
                .description(about.clone())
                .ok_text("Remove")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let done = app.update(cx, |app, cx| {
                        let outcome = app.remove(folder, &id, window, cx);
                        app.report(outcome, window, cx);
                    });
                    done.is_ok()
                })
        });
    }

    pub fn remove(&mut self, folder: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let removed = project::remove(&self.dir(), folder, id);
        if removed.is_ok() && folder == PEOPLE {
            self.close_panel(window, cx);
        } else if removed.is_ok() {
            (self.source, self.form) = (None, None);
            self.focus.focus(window, cx);
        }
        self.reload()?; // relatives may have changed even if it failed
        if removed.is_ok() && folder == PEOPLE && !self.people().is_empty() {
            self.tree.next = Some(Go::Close);
        }
        removed
    }

    pub fn picker(&self, picker: &Picker, person: &Person, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let relation = picker.relation;
        let typed = picker.search.read(cx).value();
        let typed = typed.trim();
        let found = self.candidates(typed);
        let rows = found.iter().enumerate().map(|(at, &i)| {
            let p = &self.people()[i];
            person_row(("candidate", i), display_name(p).to_string(), years(p), cx)
                .when(at == 0, |row| row.bg(cx.theme().accent)) // Enter takes it
                .on_click(cx.listener(move |app, _, window, cx| app.choose_relative(i, window, cx)))
        });
        let rows: Vec<_> = rows.collect();
        let new = if typed.is_empty() { "New person".into() } else { format!("New person \"{typed}\"") };
        let new = person_row("new-relative", new, String::new(), cx)
            .text_color(cx.theme().primary)
            .when(found.is_empty() && !typed.is_empty(), |row| row.bg(cx.theme().accent))
            .on_click(cx.listener(|app, _, window, cx| app.new_relative(window, cx)));

        let partners = match self.tree.inspecting {
            Some(i) if relation == Relation::Child => self.tree.kin().partners(i),
            _ => Vec::new(),
        };
        let partners = partners.into_iter().map(|i| Some(&self.people()[i]));
        let others: Vec<_> = partners.chain([None]).collect();
        let others = (others.len() > 1).then(|| {
            let buttons = others.into_iter().map(|p| {
                let (id, label) = (p.map(|p| p.id.clone()), p.map_or("Not known", display_name).to_string());
                let button = Button::new(SharedString::from(format!("with {}", id.as_deref().unwrap_or_default())));
                button.small().label(label).selected(picker.with == id).on_click(cx.listener(move |app, _, _, cx| {
                    if let Side::Picker(picker) = &mut app.panel {
                        picker.with = id.clone();
                        cx.notify();
                    }
                }))
            });
            let buttons = div().flex().flex_wrap().gap_2().children(buttons.collect::<Vec<_>>());
            div().v_flex().gap_1().child(div().text_color(muted).child("Other parent")).child(buttons)
        });
        let cancel = Button::new("cancel-picker").label("Cancel").on_click(cx.listener(|app, _, window, cx| {
            app.stop_picking(window, cx);
        }));
        div()
            .v_flex()
            .gap_4()
            .capture_action(cx.listener(|app, _: &Escape, window, cx| {
                cx.stop_propagation(); // or it closes the panel too
                app.stop_picking(window, cx);
            }))
            .child(
                div()
                    .child(title(format!("Add a {}", relation.name())))
                    .child(div().text_color(muted).child(format!("of {}", display_name(person)))),
            )
            .children(others)
            .child(Input::new(&picker.search).id("relative").aria_label("Name"))
            .child(div().mx(px(-8.0)).children(rows).child(new))
            .child(div().flex().child(cancel))
    }

    fn stop_picking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = Side::Person;
        self.focus.focus(window, cx);
        cx.notify();
    }
}
