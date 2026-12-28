//! What Claude proposes, beside the chat, and what the user decides about it.

use crate::app::{App, Outcome};
use crate::dates::readable;
use crate::parts::{card, count, small};
use crate::proposals::{self, Proposal, State};
use crate::research::with_living;
use crate::tree::display_name;
use gpui_kit::TestSupportExt;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, StyledExt};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, relative,
};
use std::path::Path;

impl App {
    /// Accepts, rejects or undoes a proposal
    fn decide(
        &mut self,
        number: usize,
        decision: fn(&Path, Proposal) -> Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tree = self.dir();
        // as it is now: another window may have decided
        let proposal = proposals::list(&tree).into_iter().find(|p| p.number == number);
        let known = self.agent.proposals.iter().find(|p| p.number == number).map(|p| p.state);
        let outcome = match proposal.filter(|p| Some(p.state) == known) {
            Some(proposal) => decision(&tree, proposal).and_then(|()| self.reload()),
            None => Err("This was decided somewhere else.".into()),
        };
        self.agent.read_proposals(&tree);
        self.report(outcome, window, cx);
    }

    pub fn proposal_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let proposals = &self.agent.proposals;
        let waiting = proposals.iter().filter(|p| p.state == State::Waiting);
        let decided = proposals.iter().rev().filter(|p| p.state != State::Waiting).take(30);
        let title = match waiting.clone().count() {
            0 => "Nothing to decide".into(),
            number => count(number, "proposal", "proposals"),
        };
        let cards: Vec<AnyElement> = waiting.chain(decided).map(|p| self.proposal(p, cx)).collect();
        let list = div().size_full().v_flex().gap_3().px_4().pb_6().children(cards);
        div()
            .w(relative(0.45))
            .max_w(px(400.0))
            .flex_none()
            .h_full()
            .v_flex()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(div().px_4().py_3().font_weight(FontWeight::BOLD).child(title))
            .child(div().flex_1().min_h_0().child(list.overflow_y_scrollbar().id("proposals")))
    }

    fn proposal(&self, p: &Proposal, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border, link) = (theme.muted_foreground, theme.border, theme.link);
        let number = p.number;
        let id = |name: &str| SharedString::from(format!("{name} {number}"));
        let name = |id: &String| {
            let person = self.place_of(id).map(|i| &self.people()[i]);
            let new = self.agent.proposals.iter().find(|q| format!("#{}", q.number) == *id);
            person.map(display_name).or(new.map(Proposal::new_name)).unwrap_or(id).to_string()
        };
        let new = p.new_name();
        let title = if let Some(resource) = &p.resource {
            format!("Search in: {}", resource.title)
        } else if p.person.is_empty() {
            format!("New person: {new}")
        } else {
            name(&p.person)
        };
        let place = self.place_of(&p.person);
        let title = div().id(id("proposed")).test_support().font_weight(FontWeight::BOLD).child(title);
        let title = title.when_some(place, |title, i| {
            title
                .role(Role::Button)
                .tab_index(0)
                .cursor_pointer()
                .text_color(link)
                .on_click(cx.listener(move |app, _, window, cx| app.click_person(i, window, cx)))
        });
        let state = match p.state {
            State::Waiting => p.confidence.clone(),
            State::Accepted => "accepted".into(),
            State::Rejected => "rejected".into(),
            State::Undone => "undone".into(),
        };
        let row = |label: String, text: AnyElement| {
            let label = div().flex_none().w(px(92.0)).text_color(muted).child(label);
            div().flex().child(label).child(div().flex_1().min_w_0().child(text))
        };
        let mut rows = Vec::new();
        for fact in p.facts.iter().filter(|fact| !(p.person.is_empty() && fact.key == "name")) {
            let show =
                |text: &str| if matches!(&*fact.key, "born" | "died") { readable(text) } else { text.to_string() };
            let old = (!fact.old.is_empty()).then(|| div().line_through().text_color(muted).child(show(&fact.old)));
            let new = if fact.new.is_empty() { "nothing".into() } else { show(&fact.new) };
            let text = div().v_flex().children(old).child(new).into_any_element();
            rows.push(row(proposals::label(&fact.key).to_string(), text));
        }
        for (label, people) in [("Parent", &p.parents), ("Partner", &p.partners), ("Child", &p.children)] {
            rows.extend(
                people.iter().map(|id| row(format!("Add {}", label.to_lowercase()), name(id).into_any_element())),
            );
        }
        if let Some(resource) = &p.resource {
            let url = resource.url.clone();
            let address = div().id(id("address")).cursor_pointer().text_color(link).truncate().child(url.clone());
            let address = address.on_click(move |_, _, cx| cx.open_url(&url));
            rows.push(row("Address".into(), address.into_any_element()));
            rows.push(row("Covers".into(), resource.covers.clone().into_any_element()));
            if resource.login {
                rows.push(row("Access".into(), "Needs your account".into_any_element()));
            }
        }
        let decided = p.state != State::Waiting;
        let evidence = p.evidence.iter().chain(&p.findings).enumerate().map(|(i, e)| {
            let source = self.project.iter().flat_map(|q| &q.sources).find(|s| s.id == e.source);
            let title = source.map_or_else(|| format!("{} (new source)", e.source), |s| s.title.clone());
            let place = if e.place.is_empty() { title } else { format!("{title}, {}", e.place) };
            let web = e.url.starts_with("http").then(|| {
                let url = e.url.clone();
                let open = div().id(SharedString::from(format!("evidence {number} {i}"))).cursor_pointer();
                open.text_color(link).child("Open the page").on_click(move |_, _, cx| cx.open_url(&url))
            });
            let quote = (!e.quote.is_empty()).then(|| div().italic().child(format!("“{}”", e.quote)));
            let about = match e.text.as_str() {
                "" => format!("{}: {place}", proposals::label(&e.fact)),
                text => format!("{}: {}. {place}", e.fact, text.trim_end_matches('.')),
            };
            div().pl_3().border_l_2().border_color(border).child(about).children(quote).children(web)
        });
        let evidence: Vec<_> = if decided { Vec::new() } else { evidence.collect() };
        let bare = !decided && p.evidence.is_empty() && !p.facts.is_empty();
        let verify = p.verify.then(|| {
            let icon = Icon::new(IconName::BadgeCheck).text_color(cx.theme().primary);
            let has = !decided && place.is_some_and(|i| self.people()[i].verified);
            let text = if has { "Keeps the verified badge" } else { "Adds the verified badge" };
            div().h_flex().gap_1().child(icon).child(text)
        });
        let losing = p.unverifies(self.people()).filter(|_| !decided).map(|person| {
            let whose = if person.id == p.person { String::new() } else { format!(" of {}", display_name(person)) };
            let text = div().flex_1().min_w_0().child(format!("Removes the verified badge{whose}"));
            let icon = Icon::new(IconName::TriangleAlert).flex_none();
            let line = div().id(id(&format!("unverifies {}", person.id))).test_support().h_flex().gap_1();
            line.text_color(cx.theme().warning).child(icon).child(text)
        });
        let losing: Vec<_> = losing.collect();
        let buttons = match p.state {
            State::Waiting => {
                let accept = Button::new(id("accept")).primary().small().label("Accept");
                let reject = Button::new(id("reject")).small().label("Reject");
                Some(
                    div()
                        .child(accept.on_click(cx.listener(move |app, _, window, cx| {
                            app.decide(number, proposals::accept, window, cx);
                        })))
                        .child(reject.on_click(cx.listener(move |app, _, window, cx| {
                            app.decide(number, proposals::reject, window, cx);
                        }))),
                )
            }
            State::Accepted => {
                let undo = Button::new(id("undo")).small().ghost().label("Undo").icon(Icon::new(IconName::Undo2));
                Some(div().child(undo.on_click(cx.listener(move |app, _, window, cx| {
                    app.decide(number, proposals::undo, window, cx);
                }))))
            }
            _ => None,
        };
        let reason = with_living(&p.reason, self.people()).replace("[[", "").replace("]]", "");
        card(cx)
            .p_3()
            .when(decided, |card| card.opacity(0.75))
            .child(div().h_flex().justify_between().gap_2().child(title.min_w_0()).child(small(state, cx).flex_none()))
            .children(rows)
            .children(verify)
            .children(losing)
            .when(!decided, |card| card.child(div().text_color(muted).child(reason)))
            .children(evidence)
            .when(bare, |card| card.child(div().text_color(cx.theme().warning).child("No source is given for this.")))
            .children(buttons.map(|buttons| buttons.h_flex().gap_2()))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::Test;
    use crate::claude::Status;
    use crate::import;
    use crate::proposals::{Evidence, Fact};
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt;
    use std::fs;

    #[gpui_kit::test]
    async fn decide_about_a_proposal(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        import::import(tree, Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let path = tree.join("people/Thomas Oakley (1921).md");
        let before = fs::read_to_string(&path).unwrap();
        let source = crate::project::open(tree).unwrap().sources[0].id.clone();
        let evidence = Evidence { fact: "born".into(), source, quote: "3 Feb".into(), ..Default::default() };
        let fact = Fact { key: "born".into(), old: "2 FEB 1921".into(), new: "3 FEB 1921".into() };
        let proposal = Proposal {
            person: "Thomas Oakley (1921)".into(),
            facts: vec![fact],
            evidence: vec![evidence],
            verify: true,
            ..Default::default()
        };
        for _ in 0..2 {
            proposals::add(tree, &proposal).unwrap();
        }
        let mut test = Test::start(tree, cx).await;
        let app = test.app.clone();
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, _| assert!(window.try_find("task 0").is_none(), "not signed in"));
        test.act(|_, cx| {
            app.update(cx, |app, cx| {
                app.agent.status = Status::Ready;
                cx.notify();
            })
        });
        test.act(|window, _| window.find("task 0"));
        test.act(|window, cx| window.click("accept 1", cx));
        let verified = |test: &mut Test| {
            test.app
                .read_with(&test.cx, |app, _| app.people().iter().any(|p| p.id == "Thomas Oakley (1921)" && p.verified))
        };
        assert!(verified(&mut test));
        test.act(|window, _| assert!(window.try_find("unverifies Thomas Oakley (1921) 2").is_none(), "keeps it"));
        let died = Fact { key: "died".into(), old: String::new(), new: "1999".into() };
        proposals::add(tree, &Proposal { facts: vec![died], evidence: vec![], verify: false, ..proposal }).unwrap();
        test.act(|_, cx| {
            app.update(cx, |app, cx| {
                app.agent.read_proposals(tree);
                cx.notify();
            })
        });
        test.act(|window, _| window.find("unverifies Thomas Oakley (1921) 3"));
        assert!(fs::read_to_string(&path).unwrap().contains("born: 3 FEB 1921\n"));
        test.act(|window, cx| window.click("accept 2", cx)); // out of date by now
        test.act(|window, cx| window.click("reject 2", cx));
        test.act(|window, _| assert!(window.try_find("reject 2").is_none()));

        test.act(|window, cx| window.click("proposed 1", cx));
        test.act(|window, _| window.find("is-verified"));
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, cx| window.click("undo 1", cx));
        assert!(!verified(&mut test));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }
}
