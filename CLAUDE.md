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
- `src/app.rs` is the window: header, search, side panel, editing. `src/tree.rs` is the canvas with its animations.
- `src/kin.rs` (who is related and who is shown), `src/layout.rs` (where) and `src/dates.rs` know nothing of the screen.
- `src/theme.json` colours the controls, `src/theme.rs` the tree.

GPUI comes through `gpui-kit`, which re-exports it and adds buttons, text boxes and Markdown. Both are young and change
between versions: read their source in `~/.cargo/registry/src` rather than guess an API.

## Rules

- Keep it small and simple. Prefer deleting code to adding options, and think twice before adding a dependency.
- The files on disk are the only state. No database, cache or index; the folder is read again on focus.
- The files belong to the user. When saving, change only the properties that were edited and keep everything else
  byte for byte, unknown properties and line ends included. Never write to a file that could not be parsed.
- The format has to stay readable in Obsidian and give small diffs in git.
- A person's id is their file name without `.md`. Compare names with `project::key`: case and accents differ
  between systems.
- Files may come from other people: pictures load only from inside the project, never from the internet.
- Windows is the main platform. Its release build needs Windows (`fxc.exe` compiles GPUI's shaders); elsewhere only
  `cargo check --target x86_64-pc-windows-gnu` works. `.github/workflows/windows.yml`, started by hand, builds the .exe.
- Never commit real family data. `tests/data/oakley.ged` is an invented family; the `maximal*.ged` files are the
  public samples from gedcom.io.
