//! The view of what Claude's work costs: the limits of the user's plan, and which tasks, tools, websites and pages
//! take the most.

use crate::agent::{TASKS, doing};
use crate::app::{App, Outcome};
use crate::project::Resource;
use crate::usage::{self, Cost, Entry, Limit, Part, Question, share_of_plan, sum};
use crate::web;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, Selectable, Sizable, StyledExt};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::FluentBuilder, px, relative,
};

const DAY: u64 = 86400;
/// What the numbers can be about, in days
const PERIODS: [(&str, u64); 3] = [("24 hours", 1), ("7 days", 7), ("All time", u64::MAX / DAY)];
/// How many lines a list has
const LISTED: usize = 10;

/// Parts of the work that belong together
#[derive(Debug, Default, PartialEq)]
struct Group {
    name: String,
    cost: Cost,
    times: usize,
    seconds: f64,
    places: Vec<String>,
}

/// The dearest first
fn groups<'a>(parts: impl Iterator<Item = &'a Part>, name: impl Fn(&Part) -> Option<String>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for part in parts {
        let Some(name) = name(part) else { continue };
        let at = groups.iter().position(|group| group.name == name).unwrap_or_else(|| {
            groups.push(Group { name, ..Default::default() });
            groups.len() - 1
        });
        let group = &mut groups[at];
        group.cost += part.cost;
        group.times += part.times;
        group.seconds += part.seconds;
        if !group.places.contains(&part.place) {
            group.places.push(part.place.clone());
        }
    }
    groups.sort_by(|a, b| b.cost.dollars.total_cmp(&a.cost.dollars));
    groups
}

/// The resource that a page belongs to, or its site
fn source(place: &str, resources: &[Resource]) -> Option<String> {
    if place.is_empty() {
        return None;
    }
    let Some(site) = web::site_of(place) else { return Some("Attached documents".into()) };
    let own = |r: &&Resource| r.url.as_deref().and_then(web::site_of).is_some_and(|own| web::within(&site, &own));
    Some(resources.iter().find(own).map_or(site.clone(), |r| r.title.clone()))
}

fn task_name(task: &str) -> &str {
    match task {
        "chat" => "Your own questions",
        "suggest" => "Suggest places to search",
        "person" => TASKS[0].1,
        "check" => TASKS[1].1,
        "verify" => TASKS[2].1,
        "relatives" => TASKS[3].1,
        "read" => TASKS[4].1,
        other => other,
    }
}

/// "claude-opus-5-6" is "Opus 5.6"
fn model_name(model: &str) -> String {
    let name = model.trim_start_matches("claude-");
    let numbers = name.split('-').skip(1).filter(|n| n.len() < 3).collect::<Vec<_>>().join(".");
    let name = name.split('-').next().unwrap_or_default();
    let first = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    format!("{first}{} {numbers}", name.get(first.len()..).unwrap_or_default()).trim().to_string()
}

fn tokens_text(tokens: f64) -> String {
    match tokens {
        ..1e3 => format!("{tokens:.0} tokens"),
        ..999.5e3 => format!("{:.0}k tokens", tokens / 1e3),
        _ => format!("{:.1}M tokens", tokens / 1e6),
    }
}

fn time_text(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        3600..DAY => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{} d {} h", seconds / DAY, seconds % DAY / 3600),
    }
}

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

impl crate::agent::Agent {
    /// How far the question is, for the chat
    pub fn used_text(&self) -> String {
        let Some(question) = self.current() else { return String::new() };
        let limit = self.plan.and_then(|plan| plan.five_hours);
        let limit = limit.map(|limit| format!(", five-hour limit {:.0}% used", limit.percent)).unwrap_or_default();
        format!("{}, {}{limit}", time_text(question.seconds), tokens_text(question.cost().tokens))
    }
}

impl App {
    fn clear_usage(&mut self) -> Outcome {
        let cleared = usage::clear(&self.dir());
        self.agent.usage = usage::read(&self.dir());
        cleared
    }

    pub fn usage_view(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let agent = &self.agent;
        let muted = cx.theme().muted_foreground;
        let since = usage::now().saturating_sub(agent.period.saturating_mul(DAY));
        let current = agent.current();
        let kept = agent.usage.iter().filter_map(|entry| match entry {
            Entry::Question(question) => Some(question),
            _ => None,
        });
        let questions: Vec<&Question> = kept.chain(&current).filter(|q| q.at >= since && !q.parts.is_empty()).collect();
        let parts = || questions.iter().flat_map(|question| &question.parts);
        let total = sum(parts().map(|part| part.cost));
        let seconds: u64 = questions.iter().map(|question| question.seconds).sum();

        let periods = ButtonGroup::new("period").small();
        let periods =
            periods.children(PERIODS.map(|(name, days)| Button::new(name).label(name).selected(agent.period == days)));
        let periods = periods.on_click(cx.listener(|app, chosen: &Vec<usize>, _, cx| {
            if let Some(i) = chosen.first() {
                app.agent.period = PERIODS[*i].1;
                cx.notify();
            }
        }));
        let title = div().text_size(px(23.0)).font_weight(FontWeight::BOLD).child("Usage");
        let head = div().h_flex().justify_between().child(title).child(periods);
        let page = div().w_full().max_w(px(860.0)).mx_auto().px_8().py_6().v_flex().gap_6().child(head);
        let page = page.child(self.limits(&questions, total, seconds, cx));
        let page = if questions.is_empty() {
            let text = "Nothing was used in this time. What Claude does here for this tree is counted, and shown by task, \
                        by website and by page.";
            page.child(div().text_color(muted).child(text))
        } else {
            let tasks = questions.iter().map(|q| Part {
                tool: q.task.clone(),
                times: 1,
                seconds: q.seconds as f64,
                cost: q.cost(),
                ..Default::default()
            });
            let tasks: Vec<Part> = tasks.collect();
            let tasks = groups(tasks.iter(), |part| Some(task_name(&part.tool).to_string()));
            let tools = groups(parts(), |part| {
                Some(if part.tool.is_empty() {
                    "Instructions and the chat before".into()
                } else {
                    doing(&part.tool, 1)
                })
            });
            let sources = groups(parts(), |part| source(&part.place, self.resources()));
            let pages = groups(parts(), |part| (!part.place.is_empty()).then(|| part.place.clone()));
            let models = groups(parts(), |part| Some(model_name(&part.model)));
            let times = |group: &Group| if group.times > 0 { format!("{}×", group.times) } else { String::new() };
            let waited = |group: &Group| {
                let pages = count(group.places.len(), "page", "pages");
                format!("{pages}, {} of waiting", time_text(group.seconds as u64))
            };
            let took = |group: &Group| format!("{}×, {}", group.times, time_text(group.seconds as u64));
            let shares = "What Claude did, with everything it read because of that. These are estimates: Claude Code \
                          tells the tokens of each step, and Heartwood divides them.";
            let sites = "Estimates too. Waiting is the time that Heartwood took to fetch and show the pages, with the \
                         pauses that the sites ask for.";
            page.child(chart("Tasks", "", &tasks, total, took, cx))
                .child(chart("Operations", shares, &tools, total, times, cx))
                .when(!sources.is_empty(), |page| {
                    page.child(chart("Websites and documents", sites, &sources, total, waited, cx)).child(chart(
                        "Most expensive pages",
                        "",
                        &pages,
                        total,
                        times,
                        cx,
                    ))
                })
                .child(chart("Models", "", &models, total, |_| String::new(), cx))
                .child(self.latest(&questions, cx))
        };
        let clear = (!agent.usage.is_empty()).then(|| {
            let clear = Button::new("clear-usage").ghost().small().label("Clear these numbers");
            let clear = clear.on_click(cx.listener(|app, _, window, cx| {
                let outcome = app.clear_usage();
                app.report(outcome, window, cx);
                cx.notify();
            }));
            div().flex().child(clear)
        });
        div().size_full().child(page.children(clear)).overflow_y_scrollbar().id("usage")
    }

    /// The limits of the plan, how fast they go, and the whole of the time
    fn limits(
        &self,
        questions: &[&Question],
        total: Cost,
        seconds: u64,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, border, primary) = (theme.muted_foreground, theme.border, theme.primary);
        let tile = |label: &'static str, value: String, detail: String, percent: Option<f64>| {
            let bar = percent.map(|percent| {
                let filled =
                    div().h_full().rounded_full().bg(primary).w(relative(percent.clamp(0.0, 100.0) as f32 / 100.0));
                div().h(px(6.0)).w_full().rounded_full().bg(primary.opacity(0.18)).child(filled)
            });
            div()
                .flex_1()
                .min_w(px(180.0))
                .v_flex()
                .gap_1()
                .p_4()
                .rounded_lg()
                .border_1()
                .border_color(border)
                .child(div().text_size(px(13.5)).text_color(muted).child(label))
                .child(div().text_size(px(21.0)).font_weight(FontWeight::BOLD).child(value))
                .children(bar)
                .child(div().text_size(px(13.5)).text_color(muted).child(detail))
        };
        let now = usage::now();
        let limit = |label: &'static str, limit: Option<Limit>| {
            let limit = limit.filter(|limit| limit.resets.is_none_or(|resets| resets > now))?;
            let resets = limit.resets.map(|at| format!("Starts again in {}", time_text(at - now))).unwrap_or_default();
            Some(tile(label, format!("{:.0}% used", limit.percent), resets, Some(limit.percent)))
        };
        let plan = self.agent.plan;
        let shares = questions.iter().filter_map(|q| Some((share_of_plan(q, &self.agent.usage)?, q.seconds)));
        let (percent, time) = shares.fold((0.0, 0), |(p, t), (percent, seconds)| (p + percent, t + seconds));
        // a few minutes say nothing: the limit is told in rough steps
        let speed = (time >= 300 && percent > 0.0).then(|| {
            let hourly = percent * 3600.0 / time as f64;
            let detail = "of the five hours, with what else you do in Claude";
            tile("Speed", format!("{hourly:.0}% an hour"), detail.into(), None)
        });
        let minutes = seconds as f64 / 60.0;
        let pace =
            if minutes >= 1.0 { format!(", {} a minute", tokens_text(total.tokens / minutes)) } else { String::new() };
        let whole = tile(
            "Work on this tree",
            tokens_text(total.tokens),
            format!(
                "{} of work{pace}. ${:.2} at API prices, which a plan does not bill.",
                time_text(seconds),
                total.dollars
            ),
            None,
        );
        let tiles = [
            limit("Five-hour limit", plan.and_then(|p| p.five_hours)),
            limit("Weekly limit", plan.and_then(|p| p.week)),
        ];
        let unknown = plan.is_none().then(|| {
            let text = "The limits of your plan appear here once Claude Code has told them. An account that pays by use \
                        has none.";
            div().text_size(px(13.5)).text_color(muted).child(text)
        });
        let tiles = div().flex().flex_wrap().gap_3().children(tiles.into_iter().flatten()).children(speed).child(whole);
        div().v_flex().gap_2().child(tiles).children(unknown)
    }

    /// The last questions, one by one
    fn latest(&self, questions: &[&Question], cx: &Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let now = usage::now();
        let rows = questions.iter().rev().take(LISTED * 2).map(|question| {
            let running = self.agent.current().is_some_and(|current| current.at == question.at);
            let state = if running {
                "now".into()
            } else {
                let ago = format!("{} ago", time_text(now.saturating_sub(question.at + question.seconds)));
                if question.finished { ago } else { format!("{ago}, stopped") }
            };
            let share = share_of_plan(question, &self.agent.usage);
            let share = share.map(|share| format!("{share:.1}% of five hours")).unwrap_or_default();
            let cell = |width: f32, text: String| div().flex_none().w(px(width)).text_color(muted).child(text);
            div()
                .h_flex()
                .gap_3()
                .child(div().flex_1().min_w_0().truncate().child(question.name.clone()))
                .child(cell(180.0, state))
                .child(cell(80.0, time_text(question.seconds)))
                .child(cell(100.0, tokens_text(question.cost().tokens)))
                .child(cell(130.0, share))
        });
        let rows: Vec<_> = rows.collect();
        div().v_flex().gap_2().child(heading("Latest work")).children(rows)
    }
}

fn heading(title: &'static str) -> gpui_kit::Div {
    div().text_size(px(17.0)).font_weight(FontWeight::BOLD).child(title)
}

/// Bars for the shares of the whole cost, and what stands behind each
fn chart(
    title: &'static str,
    about: &'static str,
    groups: &[Group],
    total: Cost,
    detail: impl Fn(&Group) -> String,
    cx: &Context<App>,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, primary) = (theme.muted_foreground, theme.primary);
    let whole = total.dollars.max(f64::MIN_POSITIVE);
    let rows = groups.iter().take(LISTED).enumerate().map(|(i, group)| {
        let share = (group.cost.dollars / whole).clamp(0.0, 1.0);
        // the end of an address tells the pages of a book apart
        let long = group.name.chars().count().saturating_sub(38);
        let end: String = group.name.chars().skip(long).collect();
        let name = if long > 0 { format!("…{end}") } else { end };
        let detail = [tokens_text(group.cost.tokens), detail(group)];
        let detail = detail.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(", ");
        let bar = div().h(px(8.0)).rounded_r(px(4.0)).bg(primary).w(relative(share as f32)).min_w(px(2.0));
        div()
            .id(SharedString::from(format!("{title} {i}")))
            .h_flex()
            .gap_3()
            .child(div().flex_none().w(px(270.0)).truncate().child(name))
            .child(div().flex_1().min_w(px(40.0)).child(bar))
            .child(div().flex_none().w(px(42.0)).text_right().child(format!("{:.0}%", share * 100.0)))
            .child(div().flex_none().w(px(250.0)).truncate().text_color(muted).child(detail))
    });
    let rows: Vec<_> = rows.collect();
    let more = groups.len().saturating_sub(LISTED);
    div()
        .v_flex()
        .gap_2()
        .child(heading(title))
        .when(!about.is_empty(), |list| list.child(div().text_color(muted).child(about)))
        .children(rows)
        .when(more > 0, |list| list.child(div().text_color(muted).child(format!("and {more} more"))))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::Test;
    use crate::claude::Event;
    use crate::usage::{Plan, Used};
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt;
    use std::path::Path;

    #[test]
    fn names_and_numbers() {
        assert_eq!(model_name("claude-opus-5-6"), "Opus 5.6");
        assert_eq!(model_name("claude-haiku-4-5-20251001"), "Haiku 4.5");
        assert_eq!(model_name(""), "");
        assert_eq!(tokens_text(999.0), "999 tokens");
        assert_eq!(tokens_text(999_600.0), "1.0M tokens");
        assert_eq!(time_text(3720), "1 h 2 min");
    }

    #[test]
    fn pages_belong_to_resources() {
        let place =
            Resource { id: "Graves".into(), title: "Graves".into(), ..crate::web::tests::resource("https://a.org/x") };
        let part = |place: &str, dollars: f64| Part {
            place: place.into(),
            cost: Cost { tokens: 1.0, dollars },
            times: 1,
            ..Default::default()
        };
        let parts = [
            part("https://www.a.org/1", 1.0),
            part("https://scans.a.org/2, page 4", 2.0),
            part("letter.pdf, page 2", 5.0),
            part("https://b.org", 1.0),
            part("", 9.0),
        ];
        let groups = groups(parts.iter(), |part| source(&part.place, std::slice::from_ref(&place)));
        let found: Vec<_> = groups.iter().map(|g| (&*g.name, g.cost.dollars, g.places.len())).collect();
        assert_eq!(found, [("Attached documents", 5.0, 1), ("Graves", 3.0, 2), ("b.org", 1.0, 1)]);
    }

    /// What was used is there after a stop and after a restart
    #[gpui_kit::test]
    async fn counts_a_question(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        crate::import::import(tree, Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let mut test = Test::start(tree, cx).await;
        let app = test.app.clone();
        test.act(|window, cx| window.click("Usage", cx));
        test.act(|window, _| assert!(window.try_find("clear-usage").is_none()));
        let part = Part {
            model: "claude-opus-5-6".into(),
            tool: "open_page".into(),
            place: "https://a.org/1".into(),
            times: 1,
            cost: Cost { tokens: 5000.0, dollars: 0.1 },
            ..Default::default()
        };
        test.act(|_, cx| {
            app.update(cx, |app, cx| {
                app.agent.begin(tree, "verify", "Verify Rose Oakley");
                app.hear(Event::Used(Used { parts: vec![part], totals: Default::default() }), cx);
                let limit = Limit { percent: 34.0, resets: Some(usage::now() + 4000) };
                app.agent.plan = Some(Plan { at: usage::now(), five_hours: Some(limit), week: None });
                assert_eq!(app.agent.used_text(), "0 s, 5k tokens, five-hour limit 34% used");
                app.hear(Event::Failed("Stopped".into()), cx);
                assert!(app.agent.current().is_none());
                app.agent.open(tree);
                let [Entry::Question(question)] = &app.agent.usage[..] else { panic!("{:?}", app.agent.usage) };
                assert_eq!((question.cost().tokens, question.finished), (5000.0, false));
                cx.notify();
            })
        });
        for period in ["24 hours", "All time"] {
            test.act(|window, cx| window.click(period, cx));
        }
        app.update(&mut test.cx, |app, _| app.clear_usage()).unwrap();
        assert!(usage::read(tree).is_empty() && app.read_with(&test.cx, |app, _| app.agent.usage.is_empty()));
    }
}
