//! Who is hidden from Claude because they may be alive, and why. The tree often only lacks a death, and here the user
//! says so.

use crate::app::{App, Outcome};
use crate::project::{self, PEOPLE};
use crate::research;
use crate::tree::{display_name, years};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Sizable, StyledExt, WindowExt};
use gpui_kit::{
    AppContext, Context, Entity, FontWeight, IntoElement, ParentElement, Render, SharedString, Styled, Window, div,
    prelude::FluentBuilder, px,
};

struct Living {
    app: Entity<App>,
    /// Whom the user wanted to work on, and who comes first
    wanted: Option<String>,
    /// Who was marked as deceased here, and can be unmarked
    marked: Vec<String>,
}

impl App {
    /// Opens the list over the window
    pub fn show_hidden(&mut self, wanted: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let app = cx.entity();
        let view = cx.new(|_| Living { app, wanted, marked: Vec::new() });
        window.open_dialog(cx, move |dialog, _, _| dialog.p_0().w(px(720.0)).child(view.clone()));
    }

    fn mark_deceased(&mut self, id: &str, deceased: bool) -> Outcome {
        let file = project::file(&self.dir(), PEOPLE, id)?;
        project::save(&file, &vec![("deceased", deceased.then(|| "true".into()))], None)?;
        self.reload()
    }
}

impl Living {
    fn mark(&mut self, id: &str, deceased: bool, window: &mut Window, cx: &mut Context<Self>) {
        let outcome = self.app.update(cx, |app, cx| {
            cx.notify();
            app.mark_deceased(id, deceased)
        });
        match outcome {
            Ok(()) if deceased => self.marked.push(id.into()),
            Ok(()) => self.marked.retain(|marked| marked != id),
            Err(e) => window.push_notification(Notification::error(e), cx),
        }
        cx.notify();
    }
}

impl Render for Living {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let app = self.app.read(cx);
        let (people, all) = (app.people(), app.includes_living());
        let marked = people.iter().filter(|p| self.marked.contains(&p.id)).map(|p| (p, "Marked as deceased".into()));
        let mut rows: Vec<_> = marked.chain(research::may_be_alive(people)).collect();
        rows.sort_by_key(|(p, _)| self.wanted.as_ref() != Some(&p.id));
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(p, why)| {
                let (id, marked, shown) = (p.id.clone(), self.marked.contains(&p.id), app.is_shown(&p.id));
                let button = |name: &str| Button::new(SharedString::from(format!("{name} {id}"))).small();
                let died = button("died").label(if marked { "Undo" } else { "Has died" });
                let died = died.on_click(cx.listener({
                    let id = id.clone();
                    move |view, _, window, cx| view.mark(&id, !marked, window, cx)
                }));
                let show = button("show").ghost().label(if shown { "Hide again" } else { "Show to Claude" });
                let show = show.on_click(cx.listener({
                    let id = id.clone();
                    move |view, _, window, cx| {
                        view.app.update(cx, |app, cx| {
                            let outcome = app.show_to_claude(&id, !shown);
                            app.report(outcome, window, cx);
                        });
                        cx.notify();
                    }
                }));
                let years = Some(years(p)).filter(|years| !years.is_empty()).map(|years| format!(" ({years})"));
                let name = format!("{}{}", display_name(p), years.unwrap_or_default());
                let why = if shown && !marked { format!("{why}. Shown to Claude") } else { why };
                div()
                    .h_flex()
                    .gap_2()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .child(div().flex_1().min_w_0().child(name).child(div().text_sm().text_color(muted).child(why)))
                    .child(died)
                    .when(!marked && !all, |row| row.child(show))
            })
            .collect();
        let text = "What Claude reads is sent to Anthropic. So people stay hidden from Claude if nothing in the tree \
                    says that they have died, and they could be younger than 110. If someone has died, say so here: \
                    that is written into their file, and Claude can work on them.";
        let everyone = Checkbox::new("living").label("Show all of them to Claude in this chat").checked(all);
        let everyone = everyone.on_click(cx.listener(|view, checked, _, cx| {
            view.app.update(cx, |app, cx| app.include_living(*checked, cx));
            cx.notify();
        }));
        let height = (window.viewport_size().height - px(130.0)).clamp(px(240.0), px(640.0));
        let empty = rows.is_empty().then(|| div().text_color(muted).child("Everyone in the tree has died."));
        div()
            .h(height)
            .v_flex()
            .gap_3()
            .px_6()
            .py_5()
            .child(div().text_size(px(17.0)).font_weight(FontWeight::BOLD).child("Who may be alive"))
            .child(div().text_color(muted).child(text))
            .child(everyone)
            .child(div().flex_1().min_h_0().child(
                div().size_full().child(div().pr_3().children(rows).children(empty)).overflow_y_scrollbar().id("rows"),
            ))
    }
}
