# Heartwood

Desktop family tree viewer in Rust, drawn with GPUI. A tree is a folder of Markdown files, described in README.md.

## Commands

```sh
cargo run -- path/to/tree     # run
cargo test                    # includes the window, without a screen
cargo fmt && cargo clippy
```

## Where things are

- `src/project.rs` reads and writes the Markdown files.
- `src/gedcom.rs` parses GEDCOM, `src/describe.rs` turns its records into Markdown, `src/import.rs` writes a project.
- `src/app.rs` is the window: menu, search, the bar that switches views, and what can be done. A new view gets a line in
  `VIEWS` and a file of its own, as `src/tree.rs` (the canvas with its animations) and `src/sources.rs` have.
- `src/person.rs` is the panel beside the tree, `src/form.rs` edits a person or a source, `src/relatives.rs` adds, links,
  unlinks and removes people.
- `src/settings.rs` keeps the settings, `src/preferences.rs` is the popup where all of them are changed, by category.
- `src/kin.rs` (who is related and who is shown), `src/layout.rs` (where) and `src/dates.rs` know nothing of the screen.
- `src/broken.rs` tests damaged files, broken links and changes by other programs. A new way to fail gets a case there.
- `src/themes.json` has the themes, `src/theme.rs` applies them and mixes the tree's colours from them.

GPUI comes through `gpui-kit`, which re-exports it and adds buttons, text boxes and Markdown. Both are young and change
between versions: read their source in `~/.cargo/registry/src` rather than guess an API.

## Rules

- Keep it small and simple. Prefer deleting code to adding options, and think twice before adding a dependency.
- The files on disk are the only state of a tree. No database, cache or index; the folder is read again on focus.
- The files belong to the user. When saving, change only the properties that were edited and keep everything else
  byte for byte, unknown properties and line ends included. Never write to a file that could not be parsed.
- The format has to stay readable in Obsidian and give small diffs in git.
- The id of a person or a source is the file name without `.md`, unique over both, and `[[id]]` refers to it.
  Compare names with `project::key`: case and accents differ between systems.
- Files may come from other people: pictures load only from inside the project, never from the internet.
- Windows is the main platform. Its release build needs Windows (`fxc.exe` compiles GPUI's shaders); elsewhere only
  `cargo check --target x86_64-pc-windows-gnu` works. `.github/workflows/windows.yml`, started by hand, builds the .exe.
- Never commit real family data. `tests/data/oakley.ged` is an invented family; the `maximal*.ged` files are the
  public samples from gedcom.io.
