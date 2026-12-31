# Heartwood

Desktop app for family trees in Rust, drawn with GPUI. A tree is a folder of Markdown files, described in
`docs/file-format.md`. README.md stays short: what users need to know goes into `docs/`.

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
- `src/overview.rs` is the view Research: the tree coloured by progress, what the user has to do, the requests of the AI as
  they happen, and the research per person. It has to work in half a screen, beside a chat app. `src/decide.rs` has the
  proposals in it, `src/progress.rs` says how far each person is.
- `src/log.rs` reads and writes `research/<name> - research.md`, from which the next conversation goes on, in any AI app.
  `src/activity.rs` keeps the requests for the view and for later conversations. `src/feedback.rs` keeps what the AI
  missed in Heartwood, without facts from the tree, for the user to copy.
- `src/mcp.rs` is the server that AI apps start with `--mcp`: the only way in for an AI. Nothing in it may depend on one
  provider. `src/research.rs` is all that an AI may read of a tree,
  with `src/search.rs` for words in all files and for where the families lived, `src/names.rs` knows the spellings of a
  name, and `src/proposals.rs` keeps, applies and undoes what it
  proposes. `src/skills.rs` and the texts in `src/skills/` tell it how to work: keep them short and true for any
  region. What is special to one goes into a guide that the AI opens when it needs it.
- `src/extension.rs` writes the extension for the Claude desktop app, and the setup for other apps. The extension holds no
  program: `src/extension.js`, run by the Node.js in the Claude app, starts the Heartwood that was opened last or the
  installed one. The Claude app imports it with a stand-in for its input and output, so it copies them.
  It works on the tree that is open in the window (`choose` in `src/mcp.rs`), and tools that write name their tree.
  A second one is for trees that are not in Heartwood: `--mcp --documents=folder`. `ONLY_IN_HEARTWOOD` in `src/mcp.rs` lists
  the tools that it lacks, so a new tool is in both unless it is named there. `skills/rules.md` and `skills/web.md` are for both,
  `skills/project.md` and `skills/elsewhere.md` for one each.
  The steps for installing it are under Integrations in `src/preferences.rs`; one more app gets a line in `PROGRAMS`.
- `src/notice.rs` says once what an AI sees and where it goes. There is no choice in it: living people are treated like all
  others, here and in the export.
- `src/attach.rs` takes in the files and folders that the user gives to the AI.
- `src/web.rs` fetches scans and books for the AI and keeps them, following robots.txt for its own requests. It does not
  classify sites as anti-AI or tell the AI to skip a site: `skills/web.md` has the agent try its fetch tool and then a
  browser before asking the user. Web pages are not its business: the AI opens them with its own tools. It also shows
  documents, with `src/convert.rs`, which turns
  saved web pages and office files into Markdown, and `src/pdf.rs`, which reads and draws PDF pages.
- `vendor/djvu-jb2` is a published crate with a higher size limit; its README says when it can go.
- `src/settings.rs` keeps the settings and says where local data goes, `src/preferences.rs` is the popup where all of them are changed, by category.
- `src/kin.rs` (who is related and who is shown), `src/layout.rs` (where) and `src/dates.rs` know nothing of the screen.
- `src/broken.rs` tests damaged files, broken links and changes by other programs. A new way to fail gets a case there.
- `src/themes.json` has the themes, `src/theme.rs` applies them and mixes the tree's colours from them.

GPUI comes through `gpui-kit`, which re-exports it and adds buttons, text boxes and Markdown. Both are young and change
between versions: read their source in `~/.cargo/registry/src` rather than guess an API.

## Rules

- Keep it small and simple. Prefer deleting code to adding options, and think twice before adding a dependency.
- The files on disk are the only state of a tree. No database, cache or index; the folder is read again on focus.
  Proposals, the AI's requests and the pages that it fetched are not part of the tree and stay in the computer's local data.
- The files belong to the user. When saving, change only the properties that were edited and keep everything else
  byte for byte, unknown properties and line ends included. Never write to a file that could not be parsed.
- The format has to stay readable in Obsidian and give small diffs in git.
- The id of a person, a source or a resource is the file name without `.md`, unique over all, and `[[id]]` refers to it.
  Compare names with `project::key`: case and accents differ between systems.
- Files may come from other people: pictures load only from inside the project, never from the internet.
- An AI never writes to the tree by itself, except in `research/`: a change is a proposal that the user
  accepts. Whatever it reads of a tree goes through `research::Reader`.
- Heartwood starts no AI and knows no accounts or keys. Names, logos and mascots of AI apps may not be used as ours.
- Windows is the main platform. Its release build needs Windows (`fxc.exe` compiles GPUI's shaders); elsewhere only
  `cargo check --target x86_64-pc-windows-gnu` works. `.github/workflows/release.yml`, started by hand, tests and
  builds for Windows, macOS and Linux. `windows/installer.nsi` is the installer for Windows (NSIS), for one user, in a fixed
  folder that `src/extension.js` knows. From main it also makes a draft release with the version in `Cargo.toml`.
- Never commit real family data. `tests/data/oakley.ged` is an invented family; the `maximal*.ged` files are the
  public samples from gedcom.io.
