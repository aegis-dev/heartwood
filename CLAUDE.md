# Heartwood

Desktop family tree viewer. Tauri 2: Rust in `src/`, plain JavaScript modules in `ui/`. A tree is a folder of
Markdown files, described in README.md.

## Commands

```sh
cargo run -- path/to/tree     # run
cargo test                    # Rust
node --test tests/*.mjs       # the interface's pure functions
cargo fmt && cargo clippy
```

There is no npm, bundler or build step for `ui/`; it is embedded in the program, so rebuild after changing it.

## Where things are

- `src/project.rs` reads and writes the Markdown files. `src/main.rs` has the commands the interface calls.
- `src/gedcom.rs` parses GEDCOM, `src/describe.rs` turns its records into Markdown, `src/import.rs` writes a project.
- `ui/app.js` is the interface. `layout.js`, `visible.js`, `motion.js` and `dates.js` are pure functions without DOM.

## Rules

- Keep it small and simple. Prefer deleting code to adding options, and think twice before adding a dependency.
- The files on disk are the only state. No database, cache or index; Rust keeps nothing between commands.
- The files belong to the user. When saving, change only the properties that were edited and keep everything else
  byte for byte, unknown properties and line ends included. Never write to a file that could not be parsed.
- The format has to stay readable in Obsidian and give small diffs in git.
- A person's id is their file name without `.md`. Compare names with `project::key`: case and accents differ
  between systems.
- Files may come from other people: note HTML is stripped in Rust, and text put into HTML goes through `esc()`.
- Windows is the main platform.
- Never commit real family data. `tests/data/oakley.ged` is an invented family; the `maximal*.ged` files are the
  public samples from gedcom.io.
