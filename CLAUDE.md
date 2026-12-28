# Heartwood

Desktop app for family trees in Rust, drawn with GPUI. A tree is a folder of Markdown files, described in README.md.

## Commands

```sh
cargo run -- path/to/tree     # run
cargo test                    # includes the window, without a screen
cargo fmt && cargo clippy
```

## Where things are

- `src/project.rs` reads and writes the Markdown files.
- `src/gedcom.rs` parses and writes GEDCOM, `src/describe.rs` turns its records into Markdown, `src/import.rs` writes a
  project, `src/export.rs` puts what was changed into the records of `Imported.ged`. It tells an added text from an
  imported one by what `describe.rs` writes: if its wording changes, older trees export the old wording as notes.
  `src/export_window.rs` is where the user chooses what to export.
- `src/app.rs` is the window: menu, search, the bar that switches views, and what can be done. A new view gets a line in
  `VIEWS` and a file of its own, as `src/tree.rs` (the canvas with its animations) and `src/sources.rs` have.
- `src/parts.rs` has what the views share: titles, frames, rows. Use these before styling something anew.
- `src/person.rs` is the panel beside the tree, `src/form.rs` edits a person or a source, `src/relatives.rs` adds, links and
  unlinks people, and removes files.
- `src/agent.rs` is the view for Claude, and `src/decide.rs` the list of proposals in it. `src/claude.rs` runs the
  user's own Claude Code, which starts this program again with `--mcp` and gets the tools of `src/mcp.rs`.
  `src/research.rs` is all that Claude may read of a tree, and `src/proposals.rs` keeps, applies and undoes what it
  proposes. `src/skills.rs` and the texts in `src/skills/` tell Claude how to work: keep them short and true for any
  region. What is special to one goes into a guide that Claude opens when it needs it.
- `src/extension.rs` packs this program as an extension for the Claude desktop app, which starts it with `--mcp --guide`.
  A second one is for trees that are not in Heartwood: `--mcp` without a folder. `ONLY_IN_HEARTWOOD` in `src/mcp.rs` lists
  the tools that it lacks, so a new tool is in both unless it is named there. `skills/rules.md` is for both,
  `skills/project.md` and `skills/elsewhere.md` for one each.
  The steps for installing it are under Integrations in `src/preferences.rs`; one more app gets a line in `PROGRAMS`.
- `src/living.rs` lists who is hidden from Claude and why. Claude Code's name, logo and mascot may
  not be used as ours.
- `src/attach.rs` takes in the files and folders that the user gives to Claude.
- `src/web.rs` fetches pages for Claude and keeps them: only from the sites under resources/, if there is a tree,
  and by their robots.txt. It also shows documents, with `src/convert.rs`, which turns web pages and office files into
  Markdown, and `src/pdf.rs`, which reads and draws PDF pages.
- `src/browser.rs` runs the computer's own browser without a window for pages that need scripts.
- `vendor/djvu-jb2` is a published crate with a higher size limit; its README says when it can go.
- `src/usage.rs` works out from Claude Code's output what each tool and page costs, `src/stats.rs` is the view of it.
- `src/settings.rs` keeps the settings and says where local data goes, `src/preferences.rs` is the popup where all of them are changed, by category.
- `src/kin.rs` (who is related and who is shown), `src/layout.rs` (where) and `src/dates.rs` know nothing of the screen.
- `src/broken.rs` tests damaged files, broken links and changes by other programs. A new way to fail gets a case there.
- `src/themes.json` has the themes, `src/theme.rs` applies them and mixes the tree's colours from them.

GPUI comes through `gpui-kit`, which re-exports it and adds buttons, text boxes and Markdown. Both are young and change
between versions: read their source in `~/.cargo/registry/src` rather than guess an API.

## Rules

- Keep it small and simple. Prefer deleting code to adding options, and think twice before adding a dependency.
- The files on disk are the only state of a tree. No database, cache or index; the folder is read again on focus.
  Chats, proposals and the pages that Claude fetched are not part of the tree and stay in the computer's local data.
- The files belong to the user. When saving, change only the properties that were edited and keep everything else
  byte for byte, unknown properties and line ends included. Never write to a file that could not be parsed.
- The format has to stay readable in Obsidian and give small diffs in git.
- The id of a person, a source or a resource is the file name without `.md`, unique over all, and `[[id]]` refers to it.
  Compare names with `project::key`: case and accents differ between systems.
- Files may come from other people: pictures load only from inside the project, never from the internet.
- Claude never writes to the tree by itself, except new notes in `research/`: a change is a proposal that the user
  accepts. Whatever reaches Claude goes through `research::Reader`, which hides living people.
- Run Claude Code as it is published, with every way to sign in left to it. Never read, keep or pass on its sign-in, and
  never call Heartwood "Claude Code".
- Windows is the main platform. Its release build needs Windows (`fxc.exe` compiles GPUI's shaders); elsewhere only
  `cargo check --target x86_64-pc-windows-gnu` works. `.github/workflows/release.yml`, started by hand, tests and
  builds for Windows, macOS and Linux. From main it also makes a draft release with the version in `Cargo.toml`.
- Never commit real family data. `tests/data/oakley.ged` is an invented family; the `maximal*.ged` files are the
  public samples from gedcom.io.
