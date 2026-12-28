//! The window where an export is chosen: the format, what goes along, and the folder for it. A new format gets a
//! line in `FORMATS`.

use crate::app::App;
use crate::export::{self, Choices};
use crate::parts::{count, row, small};
use crate::research;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Disableable, Selectable, StyledExt, WindowExt};
use gpui_kit::{
    AppContext, Context, FontWeight, IntoElement, ParentElement, PathPromptOptions, Render, Styled, Window, div, px,
};
use std::path::PathBuf;

/// Is it an archive, its ending, and what to say about it
const FORMATS: [(bool, &str, &str); 2] = [
    (false, ".ged", "GEDCOM, which nearly every family tree program and website can import"),
    (true, ".gdz", "GEDCOM and its pictures in one file. Few programs read it"),
];

struct Export {
    tree: PathBuf,
    folder: PathBuf,
    choices: Choices,
    /// How many may be alive
    living: usize,
    busy: bool,
}

impl App {
    pub fn show_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.people().is_empty() || self.unsaved(window, cx) {
            return;
        }
        let tree = self.dir();
        let view = cx.new(|_| Export {
            folder: tree.parent().unwrap_or(&tree).to_path_buf(),
            tree,
            choices: Choices { media: true, ..Default::default() },
            living: research::may_be_alive(self.people()).len(),
            busy: false,
        });
        window.open_dialog(cx, move |dialog, _, _| dialog.p_0().w(px(620.0)).child(view.clone()));
    }
}

impl Export {
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: false, directories: true, multiple: false, prompt: None };
        let answer = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |view, cx| {
            let answer = answer.await;
            view.update_in(cx, |view, window, cx| {
                match answer {
                    Ok(Ok(Some(folders))) => view.folder = folders.into_iter().next().unwrap_or(view.folder.clone()),
                    Ok(Err(e)) => window.push_notification(Notification::error(e.to_string()), cx),
                    _ => {} // nothing chosen
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let (tree, folder, choices) = (self.tree.clone(), self.folder.clone(), self.choices);
        let work = cx.background_spawn(async move { export::export(&tree, &folder, choices) });
        cx.spawn_in(window, async move |view, cx| {
            let done = work.await;
            view.update_in(cx, |view, window, cx| {
                view.busy = false;
                cx.notify();
                let done = match done {
                    Ok(done) => done,
                    Err(e) => return window.push_notification(Notification::error(e), cx),
                };
                window.close_dialog(cx);
                let mut text = format!("Exported to {}", done.path.display());
                if done.incomplete {
                    text += ". \"Imported.ged\" is not in the tree's folder, so events and sources from the import went \
                             out as notes.";
                }
                let note = Notification::success(text).autohide(false).action(move |_, _, cx| {
                    let path = done.path.clone();
                    Button::new("show-export").label("Show").on_click(cx.listener(move |note, _, window, cx| {
                        cx.reveal_path(&path);
                        note.dismiss(window, cx);
                    }))
                });
                window.push_notification(note, cx);
            })
            .ok();
        })
        .detach();
    }
}

impl Render for Export {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choices = self.choices;
        let formats =
            FORMATS.map(|(archive, name, _)| Button::new(name).label(name).selected(choices.archive == archive));
        let formats =
            ButtonGroup::new("format").children(formats).on_click(cx.listener(|view, chosen: &Vec<usize>, _, cx| {
                if let Some(i) = chosen.first() {
                    view.choices.archive = FORMATS[*i].0;
                    cx.notify();
                }
            }));
        let about =
            FORMATS.iter().find(|(archive, _, _)| *archive == choices.archive).map_or("", |(_, _, about)| about);
        let media = Checkbox::new("media").label("Include pictures and documents").checked(choices.media);
        let media = media.on_click(cx.listener(|view, checked: &bool, _, cx| {
            view.choices.media = *checked;
            cx.notify();
        }));
        let media_hint = match choices {
            Choices { media: false, .. } => "Only their file names are in the export.",
            Choices { archive: true, .. } => "They are inside the file.",
            _ => "If there are any, you get a folder with the .ged file and them.",
        };
        let living = Checkbox::new("hide-living").label("Hide people who may be alive").checked(choices.hide_living);
        let living = living.on_click(cx.listener(|view, checked: &bool, _, cx| {
            view.choices.hide_living = *checked;
            cx.notify();
        }));
        let living_hint = format!(
            "{}. Each becomes \"Living\", with no dates, notes or pictures. Their full names are taken out of other \
             texts, but a nickname can remain.",
            count(self.living, "person", "people")
        );
        let folder = Button::new("export-folder").label("Choose…");
        let folder = folder.on_click(cx.listener(|view, _, window, cx| view.choose_folder(window, cx)));
        let folder = div()
            .h_flex()
            .justify_between()
            .gap_4()
            .child(div().flex_1().min_w_0().child("Folder").child(small(self.folder.display().to_string(), cx)))
            .child(folder);
        let export = Button::new("export").primary().label("Export").loading(self.busy).disabled(self.busy);
        let export = export.on_click(cx.listener(|view, _, window, cx| view.export(window, cx)));
        let option = |checkbox: Checkbox, hint: String| {
            div().v_flex().gap_1().child(checkbox).child(small(hint, cx).pl(px(24.0)))
        };
        let line = || div().h(px(1.0)).bg(cx.theme().border);
        div()
            .v_flex()
            .child(
                div()
                    .px_4()
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .font_weight(FontWeight::BOLD)
                    .child("Export"),
            )
            .child(
                div()
                    .v_flex()
                    .gap_4()
                    .px_6()
                    .py_5()
                    .child(row("Format", about, formats, cx))
                    .child(line())
                    .child(option(media, media_hint.into()))
                    .child(option(living, living_hint))
                    .child(line())
                    .child(folder)
                    .child(div().h_flex().justify_end().child(export)),
            )
    }
}
