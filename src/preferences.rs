//! The Preferences popup. Everything that can be set belongs here, and takes effect at once.

use crate::extension::{self, For, Setup};
use crate::parts::{heading, row, small};
use crate::settings::{self, Mode, Settings};
use crate::theme::{self, THEMES};
use crate::web;
use gpui_kit::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IndexPath, Selectable, StyledExt, ThemeConfig, ThemeMode, WindowExt,
};
use gpui_kit::{
    AppContext, ClipboardItem, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    PathPromptOptions, Render, Rgba, Role, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    assets, div, prelude::FluentBuilder, px,
};
use std::path::PathBuf;

const MODES: [(Mode, &str); 3] = [(Mode::System, "System"), (Mode::Light, "Light"), (Mode::Dark, "Dark")];

/// The programs that can use Heartwood's tools. One more gets a line here, its steps, and an arm in `integrations`.
#[derive(Clone, Copy, PartialEq)]
enum Program {
    Claude,
    ClaudeCode,
    ChatGpt,
    Other,
}

const PROGRAMS: [(Program, &str); 4] = [
    (Program::Claude, "Claude"),
    (Program::ClaudeCode, "Claude Code"),
    (Program::ChatGpt, "ChatGPT and Codex"),
    (Program::Other, "Other apps"),
];

/// What to do in the Claude app once the extension is saved. Its menus are not ours and change: README.md says the same.
const CLAUDE_STEPS: [&str; 5] = [
    "In the Claude desktop app, open Settings, then Desktop app, and click Manage beside Extensions. In older versions: \
     Settings, then Extensions.",
    "Click Advanced settings, then Install Extension…, and choose the file that you saved.",
    "It asks for a folder. Choose the folder of your Heartwood tree, or for a tree elsewhere the folder with your scans \
     and GEDCOM exports.",
    FIRST_WORDS,
    "Claude asks at first whether it may use a tool. Choose Always allow, so that it can work without you: they \
     change no person in your tree.",
];

const FIRST_WORDS: &str = "Start a new chat and write: Go on with the research of my family tree in Heartwood.";

/// What to do with the copied setup, and in which form the program takes it
fn setup_for(program: Program) -> (Setup, &'static str) {
    match program {
        Program::ClaudeCode => {
            (Setup::ClaudeCode, "Paste it into a terminal and press Enter. Then start Claude Code anew.")
        }
        Program::ChatGpt => (
            Setup::Codex,
            "Open the file .codex/config.toml in your user folder, or make it, and paste this at its end. Then start \
             ChatGPT or Codex anew. In ChatGPT it is then listed in Settings under MCP servers. ChatGPT on the web can't \
             use programs on your computer.",
        ),
        Program::Claude | Program::Other => (
            Setup::Json,
            "Paste it into the app's settings for MCP servers, which is often a file, and start the app again. Most apps \
             take it in this form.",
        ),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Category {
    Appearance,
    Text,
    Integrations,
    Storage,
}

const CATEGORIES: [(Category, assets::IconName, &str); 4] = [
    (Category::Appearance, assets::IconName::Palette, "Appearance"),
    (Category::Text, assets::IconName::CaseSensitive, "Text"),
    (Category::Integrations, assets::IconName::Blocks, "Integrations"),
    (Category::Storage, assets::IconName::HardDrive, "Storage"),
];

pub struct Preferences {
    category: Category,
    /// Whose steps are shown under Integrations
    program: Program,
    font: Entity<SelectState<SearchableVec<SharedString>>>,
    /// What was fetched for each tree: its name, folder and size
    stored: Vec<(String, PathBuf, u64)>,
    _subscription: Subscription,
}

/// Opens over the window, which waits until it is closed
pub fn open(window: &mut Window, cx: &mut gpui_kit::App) {
    open_at(Category::Appearance, window, cx);
}

/// How to connect an AI app
pub fn open_integrations(window: &mut Window, cx: &mut gpui_kit::App) {
    open_at(Category::Integrations, window, cx);
}

fn open_at(category: Category, window: &mut Window, cx: &mut gpui_kit::App) {
    if !window.has_active_dialog(cx) {
        let view = cx.new(|cx| Preferences { category, ..Preferences::new(window, cx) });
        window.open_dialog(cx, move |dialog, _, _| dialog.p_0().w(px(900.0)).child(view.clone()));
    }
}

fn change(cx: &mut gpui_kit::App, change: impl FnOnce(&mut Settings)) {
    settings::change(cx, change);
    theme::apply(cx);
}

impl Preferences {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = Settings::default().font;
        // names that start with these are not for people
        let mut fonts = cx.text_system().all_font_names();
        fonts.retain(|name| !name.starts_with(['.', '@']) && *name != own);
        fonts.insert(0, own);
        let chosen = fonts.iter().position(|name| *name == cx.global::<Settings>().font);
        let fonts = SearchableVec::new(fonts.into_iter().map(SharedString::from).collect::<Vec<_>>());
        let font = cx.new(|cx| {
            SelectState::new(fonts, chosen.map(|i| IndexPath::default().row(i)), window, cx).searchable(true)
        });
        let subscription = cx.subscribe(&font, |_, _, event, cx| {
            let SelectEvent::Confirm(font) = event;
            if let Some(font) = font {
                change(cx, |settings| settings.font = font.to_string());
            }
        });
        Preferences {
            category: Category::Appearance,
            program: Program::Claude,
            font,
            stored: web::storage(),
            _subscription: subscription,
        }
    }

    /// A picture of the theme and its name
    fn theme(&self, theme: &'static ThemeConfig, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let settings = cx.global::<Settings>();
        let chosen = theme.name == settings.light || theme.name == settings.dark;
        let colors = &theme.colors;
        let color = |value: &Option<SharedString>| {
            value.as_ref().and_then(|text| Rgba::try_from(text.as_ref()).ok()).unwrap_or_default()
        };
        let line = |width: f32, color: Rgba| div().h(px(5.0)).w(px(width)).rounded_full().bg(color);
        let picture = div()
            .h(px(64.0))
            .overflow_hidden()
            .rounded(px(7.0))
            .border_1()
            .border_color(color(&colors.border))
            .bg(color(&colors.background))
            .flex()
            .child(div().w(px(20.0)).h_full().bg(color(&colors.title_bar)))
            .child(
                div()
                    .flex_1()
                    .v_flex()
                    .justify_center()
                    .gap(px(7.0))
                    .px_3()
                    .child(line(64.0, color(&colors.foreground)))
                    .child(line(92.0, color(&colors.muted_foreground)))
                    .child(line(40.0, color(&colors.primary))),
            );
        let ring = cx.theme().primary;
        div()
            .id(theme.name.clone())
            .role(Role::Button)
            .aria_label(theme.name.clone())
            .test_support()
            .tab_index(0)
            .w(px(156.0))
            .cursor_pointer()
            .child(
                div()
                    .p(px(3.0))
                    .rounded(px(12.0))
                    .border_2()
                    .border_color(if chosen { ring } else { ring.opacity(0.0) })
                    .when(!chosen, |frame| frame.hover(|style| style.border_color(ring.opacity(0.35))))
                    .child(picture),
            )
            .child(
                div()
                    .px(px(7.0))
                    .text_size(px(13.5))
                    .when(!chosen, |name| name.text_color(cx.theme().muted_foreground))
                    .child(theme.name.clone()),
            )
            .on_click(cx.listener(|_, _, _, cx| {
                change(cx, |settings| {
                    let (mode, name) = match theme.mode {
                        ThemeMode::Light => (Mode::Light, &mut settings.light),
                        ThemeMode::Dark => (Mode::Dark, &mut settings.dark),
                    };
                    *name = theme.name.to_string();
                    if settings.mode != Mode::System {
                        settings.mode = mode; // show what was chosen
                    }
                });
            }))
    }

    /// The list on the left. A new category gets a line in `CATEGORIES`.
    fn categories(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (accent, muted) = (cx.theme().accent, cx.theme().muted_foreground);
        let rows = CATEGORIES.map(|(category, icon, name)| {
            let on = category == self.category;
            div()
                .id(name)
                .role(Role::Button)
                .aria_label(name)
                .test_support()
                .tab_index(0)
                .h_flex()
                .gap_3()
                .px_3()
                .py(px(6.0))
                .rounded_md()
                .cursor_pointer()
                .hover(|style| style.bg(accent.opacity(0.6)))
                .focus_visible(|style| style.bg(accent))
                .when(on, |row| row.bg(accent))
                .child(Icon::new(icon).text_color(muted))
                .child(name)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.category = category;
                    cx.notify();
                }))
        });
        div()
            .w(px(200.0))
            .flex_none()
            .h_full()
            .v_flex()
            .gap(px(2.0))
            .p_3()
            .bg(cx.theme().sidebar)
            .rounded_bl(cx.theme().radius_lg)
            .border_r_1()
            .border_color(cx.theme().border)
            .children(rows)
    }

    fn appearance(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mode = cx.global::<Settings>().mode;
        let modes = ButtonGroup::new("mode")
            .children(MODES.map(|(value, label)| Button::new(label).label(label).selected(mode == value)))
            .on_click(cx.listener(|_, chosen: &Vec<usize>, _, cx| {
                if let Some(i) = chosen.first() {
                    change(cx, |settings| settings.mode = MODES[*i].0);
                }
            }));
        let mut themes = |label: &'static str, mode: ThemeMode| {
            let themes = THEMES.iter().filter(|theme| theme.mode == mode).map(|theme| self.theme(theme, cx));
            let themes: Vec<_> = themes.collect();
            let cards = div().flex().flex_wrap().gap_x_2().gap_y_3().mx(px(-4.0)).children(themes);
            div().v_flex().gap_2().child(label).child(cards)
        };
        let (light, dark) = (themes("Light theme", ThemeMode::Light), themes("Dark theme", ThemeMode::Dark));
        let line = div().h(px(1.0)).bg(cx.theme().border);
        div()
            .v_flex()
            .gap_5()
            .child(row("Colours", "System follows your computer", modes, cx))
            .child(line)
            .child(light)
            .child(dark)
    }

    fn text(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let font = Select::new(&self.font).id("font").accessibility_label("Font").search_placeholder("Find a font");
        row("Font", "For everything in the window", div().w(px(260.0)).child(font), cx)
    }
}

impl Preferences {
    fn integrations(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let about = "Heartwood gives your AI app its tools: a way of verifying people, a reader for old handwriting and \
                     scanned books, and the research so far. You see each request in the view Research.";
        let programs = PROGRAMS.map(|(program, name)| Button::new(name).label(name).selected(self.program == program));
        let programs = ButtonGroup::new("program").children(programs);
        let programs = programs.on_click(cx.listener(|view, chosen: &Vec<usize>, _, cx| {
            if let Some(i) = chosen.first() {
                view.program = PROGRAMS[*i].0;
                cx.notify();
            }
        }));
        let steps = match self.program {
            Program::Claude => self.claude_steps(cx).into_any_element(),
            program => {
                let (form, last) = setup_for(program);
                let tree = cx.global::<Settings>().folder.clone();
                let inside = Button::new("copy-setup").label("Copy the setup").disabled(tree.is_none());
                let inside = inside.on_click(move |_, window, cx| {
                    if let Some(tree) = &tree {
                        copy(extension::setup(form, &For::Heartwood(Some(tree.clone()))), window, cx);
                    }
                });
                let elsewhere = Button::new("copy-research-tools").label("Copy the setup…");
                let elsewhere =
                    elsewhere.on_click(cx.listener(move |_, _, window, cx| copy_elsewhere(form, window, cx)));
                let choices = choices(inside, elsewhere, cx);
                let steps = div().w_full().v_flex().items_start().gap_3();
                let steps =
                    steps.child(step(1, "Copy the setup that fits.", cx)).child(choices).child(step(2, last, cx));
                steps.child(step(3, FIRST_WORDS, cx)).into_any_element()
            }
        };
        let about = div().text_color(cx.theme().muted_foreground).child(about);
        div().v_flex().items_start().gap_4().child(about).child(programs).child(steps)
    }

    fn claude_steps(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let save = |name: &'static str, whose: fn(Option<PathBuf>) -> For| {
            Button::new(name).label("Save…").on_click(cx.listener(move |_, _, window, cx| {
                save_extension(whose(cx.global::<Settings>().folder.clone()), window, cx);
            }))
        };
        let (inside, elsewhere) =
            (save("save-extension", For::Heartwood), save("save-research-tools", |_| For::Elsewhere(None)));
        let choices = choices(inside, elsewhere, cx);
        let first = "Save the extension that fits, where you find it again, such as on the desktop.";
        let help = "If the window closes and nothing is installed, some versions of the Claude app are at fault. Rename the \
                    file so that it ends in .zip, extract it, and choose that folder with Install Unpacked Extension. \
                    After an update of Heartwood, save and install the extension again.";
        let help = small(help, cx).pt_1();
        let rest: Vec<_> = (2..).zip(CLAUDE_STEPS).map(|(number, text)| step(number, text, cx)).collect();
        let steps = div().w_full().v_flex().gap_3().child(step(1, first, cx)).child(choices);
        steps.children(rest).child(help)
    }

    fn storage(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let about = "Pages, pictures and documents that the AI looked at are kept on this computer, so that no website is \
                     asked twice. Clearing them frees the space. Your trees, the scans in them, the research and the proposals stay.";
        let about = div().text_color(cx.theme().muted_foreground).child(about);
        let clear = |view: &mut Self, dirs: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>| {
            for error in dirs.iter().filter_map(|dir| web::clear(dir).err()) {
                window.push_notification(Notification::error(error), cx);
            }
            view.stored = web::storage();
            cx.notify();
        };
        let rows = self.stored.iter().map(|(name, dir, size)| {
            let button = Button::new(SharedString::from(format!("clear {}", dir.display()))).label("Clear");
            let dir = dir.clone();
            let button =
                button.on_click(cx.listener(move |view, _, window, cx| clear(view, vec![dir.clone()], window, cx)));
            div()
                .h_flex()
                .justify_between()
                .child(name.clone())
                .child(div().h_flex().gap_3().child(web::size_text(*size)).child(button))
        });
        let rows: Vec<_> = rows.collect();
        let all = (rows.len() > 1).then(|| {
            let total = self.stored.iter().map(|(_, _, size)| size).sum();
            let button =
                Button::new("clear-all").label("Clear all").on_click(cx.listener(move |view, _, window, cx| {
                    let dirs = view.stored.iter().map(|(_, dir, _)| dir.clone()).collect();
                    clear(view, dirs, window, cx);
                }));
            div()
                .h_flex()
                .justify_between()
                .pt_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .child("Total")
                .child(div().h_flex().gap_3().child(web::size_text(total)).child(button))
        });
        let none = rows.is_empty().then_some("Nothing is stored now.");
        div().v_flex().gap_3().child(about).children(none).children(rows).children(all)
    }
}

fn save_extension(whose: For, window: &mut Window, cx: &mut Context<Preferences>) {
    let home = std::env::home_dir().unwrap_or_default();
    let answer = cx.prompt_for_new_path(&home, Some(whose.file()));
    cx.spawn_in(window, async move |_, cx| {
        let Ok(Ok(Some(path))) = answer.await else { return };
        let file = path.clone();
        let saved = cx.background_spawn(async move { extension::save(&file, &whose) }).await;
        cx.update(|window, cx| match saved {
            Ok(()) => cx.reveal_path(&path),
            Err(e) => window.push_notification(Notification::error(e), cx),
        })
        .ok();
    })
    .detach();
}

/// Where the user's tree is, with a button for each
fn choices(inside: Button, elsewhere: Button, cx: &gpui_kit::App) -> gpui_kit::Div {
    let choice = |title: &'static str, about: &'static str, button: Button| {
        let text = div().flex_1().min_w_0().child(title).child(small(about, cx));
        let row = div().w_full().h_flex().gap_4().p_3().rounded_md().border_1().border_color(cx.theme().border);
        row.child(text).child(button.accessibility_label(title))
    };
    let here =
        "The AI reads it, and its proposals wait for you in the view Research. This is for the tree that is open now.";
    let there = "In another app or on a website, not in Heartwood. Choose a folder with your scans and GEDCOM exports, the only one that the AI \
                 may read. It tells you in the chat what to change.";
    let choices = div().w_full().pl(px(24.0)).v_flex().gap_2();
    choices.child(choice("My tree is in Heartwood", here, inside)).child(choice(
        "My tree is somewhere else",
        there,
        elsewhere,
    ))
}

fn copy(setup: Result<String, String>, window: &mut Window, cx: &mut gpui_kit::App) {
    match setup {
        Ok(setup) => {
            cx.write_to_clipboard(ClipboardItem::new_string(setup));
            window.push_notification(Notification::success("The setup is copied."), cx);
        }
        Err(e) => window.push_notification(Notification::error(e), cx),
    }
}

/// Asks for the folder of documents first, because the setup names it
fn copy_elsewhere(form: Setup, window: &mut Window, cx: &mut Context<Preferences>) {
    let options = PathPromptOptions { files: false, directories: true, multiple: false, prompt: None };
    let answer = cx.prompt_for_paths(options);
    cx.spawn_in(window, async move |_, cx| {
        let Ok(Ok(Some(folder))) = answer.await else { return };
        let Some(folder) = folder.into_iter().next() else { return };
        cx.update(|window, cx| copy(extension::setup(form, &For::Elsewhere(Some(folder))), window, cx)).ok();
    })
    .detach();
}

/// One of several things to do in turn
fn step(number: usize, text: &'static str, cx: &gpui_kit::App) -> gpui_kit::Div {
    let number = div().w(px(24.0)).flex_none().text_color(cx.theme().muted_foreground).child(format!("{number}."));
    div().w_full().flex().child(number).child(div().flex_1().min_w_0().child(text))
}

impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.category {
            Category::Appearance => self.appearance(cx).into_any_element(),
            Category::Integrations => self.integrations(cx).into_any_element(),
            Category::Storage => self.storage(cx).into_any_element(),
            Category::Text => self.text(cx).into_any_element(),
        };
        let name =
            CATEGORIES.iter().find(|(category, _, _)| *category == self.category).map_or("", |(_, _, name)| name);
        let page = div().v_flex().gap_5().px_6().py_5().child(heading(name)).child(content);
        // the same size for every category, and never larger than the window
        let height = (window.viewport_size().height - px(130.0)).clamp(px(240.0), px(690.0));
        div()
            .h(height)
            .v_flex()
            .child(
                div()
                    .flex_none()
                    .px_4()
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .font_weight(FontWeight::BOLD)
                    .child("Preferences"),
            )
            .child(div().flex_1().min_h_0().flex().child(self.categories(cx)).child(
                div().flex_1().min_w_0().h_full().child(div().size_full().child(page).overflow_y_scrollbar().id(name)),
            ))
    }
}
