# Heartwood

A desktop app for family trees kept as Markdown files. Open a folder and see the tree, much as
Obsidian opens a folder of notes. There is no database: a tree is plain text that you can put in git,
Google Drive or any other storage, and edit with any editor. If you like, Claude searches archives for
records and proposes what to add, and you decide.

![The tree with one person open beside it](docs/window.png)

## Install

Download the file for your computer from [Releases](https://github.com/aegis-dev/heartwood/releases) and unpack it. There is no
installer. The programs are not signed yet, so Windows and macOS warn the first time.

- **Windows** (`windows-x64.zip`): put `Heartwood.exe` in any folder and start it. If Windows says that it protected
  your PC, click "More info", then "Run anyway".
- **macOS 12 or later** (`macos.zip`): move Heartwood to Applications and open it. macOS refuses. Then open System
  Settings, "Privacy & Security", and click "Open Anyway" near the bottom.
- **Linux** (`linux-x64.tar.gz`): run `heartwood`. It needs glibc 2.35, as in Ubuntu 22.04 or Debian 12,
  `libxkbcommon-x11-0` and a Vulkan driver.

The last folder and what you choose in Preferences are kept in `heartwood/settings.json` in the user's configuration
folder (`%APPDATA%` on Windows, `~/.config` elsewhere).

## Build it yourself

You need [Rust](https://rustup.rs). On Windows, its installer also offers the Visual Studio build tools with
the Windows SDK, which are needed too. On a Mac, install Xcode's command line tools. On Debian or Ubuntu, first install
`libxkbcommon-x11-dev`, `libwayland-dev`, `libfontconfig-dev` and a Vulkan driver.

```sh
cargo run --release                  # reopens the last folder
cargo run --release -- path/to/tree  # opens this one
```

The first build takes some minutes. The program is the single file `target/release/heartwood`.

## Start a tree

Choose "New project" in the menu, then add the first person or import a GEDCOM file (`.ged`, or `.gdz` with pictures; versions 5.5 to 7.0).
Email addresses are left out of the import. Everything else in the file ends up in the Markdown, except record ids and
change dates, which stay in `Imported.ged`.

## Export a tree

"Export…" in the menu asks for a format, what to include and a folder, and writes a file there that other programs can
import. It never replaces a file. What you did not touch goes out as it came in,
because the import keeps the records of the original file, without email addresses, in `Imported.ged` in the project. Leave
that file there.

- Names, dates, places and relations go out as they are in the tree now. Texts that you or Claude added go out as notes,
  with links to their sources.
- An imported event whose text you rewrote or deleted, such as an occupation, goes out as it was imported, and your new
  text as a note beside it.
- With pictures and documents, a `.ged` file comes in a folder together with them. A `.gdz` file has them inside, but few
  programs read it.
- "Hide people who may be alive" is for sharing a tree. Each of them stays in it as "Living", without dates, notes or
  pictures, and their full names are taken out of the texts about others. A nickname in a text can remain, so read the file
  before you publish it.
- `resources/`, `research/` and `.trash/` stay out.
- For a tree that was imported before Heartwood could export, put the original file into the project as `Imported.ged`.
  This works as long as you have not renamed the files of people and sources.

## Change a tree

Click someone to open them in the panel on the right.

- The "+" beside parents, partners, children and siblings adds one: type a name, then choose someone who is in the
  tree already or make a new person.
- The "×" that appears beside a relative ends that relation. Both people stay in the tree. Partners who have a child
  together stay partners, and siblings follow from their parents.
- "Edit" changes names, dates and notes. "Remove", at its bottom, moves the file to `.trash/` in the project and
  takes the person out of the properties of their relatives. To undo it, move the file back to `people/` and link the
  relatives again.
- "New person" in the menu adds someone who is not related to anyone yet.
- Sources, and resources where records can be searched, are in the second view on the left.

Someone whose facts were checked can be marked as verified and gets a badge in the tree. That needs evidence in the
file: a heading `## Evidence` and below it at least one link to a source. When a name, a birth or death date or a parent
changes, the badge goes away. A proposal of Claude's says so before you accept it.

## Work with Claude

The third view, "Research", lets Claude check the tree and search for records. You need
[Claude Code](https://code.claude.com/docs/en/setup) on the computer, signed in with your own Claude account. Heartwood
starts it and never sees the account. Claude gets no shell and no files there, only Heartwood's tools.

**Claude changes nothing.** It proposes changes, each with its reason and its evidence, and you accept or reject them one
by one. An accepted one can be undone as long as nobody has edited the files since.

What it can do:

- "Verify and grow the tree" is the first thing to do after an import. Claude goes from person to person on its own, from
  the first ancestors who have died, and proposes evidence and missing parents. You choose if it stops after ten people
  or when your Claude plan runs low. It lists what only you can answer or open, and goes on from there the next time.
- "Check the tree" looks for impossible dates, people who are in the tree twice and facts without a source.
- "Verify a person" and "Find relatives" search for the records of one person. Click the person in the tree, then the
  robot above the name.
- "Read a document" reads what you attach below the chat or drop on it, files or whole folders: photos and scans, PDF,
  DjVu and TIFF, Word, Excel and OpenDocument files, saved web pages, texts, and zip files with any of these. Claude reads
  old handwriting letter by letter from enlarged slices of the picture.
- You can also just ask something.

Claude Opus does the work, because it reads old handwriting best. Long searches go to Claude Sonnet, which costs less, and
Opus reads again each entry that was found.

Living people:

- What Claude reads is sent to Anthropic. People who may be alive are hidden: no death, and born less than 110 years ago
  or at an unknown time. Claude sees neither their names nor their files. The dates of relatives count too: the husband
  of someone who died in 1910 is not alive. Nicknames in the notes of others are not recognised.
- Below the chat you see how many are hidden. Click there to see who and why, to say that someone has died, or to show
  them to Claude.

Websites:

- Claude opens only the websites that you list as resources: indexes of births and marriages, death records, photos of
  graves. It asks for some if there are none, and can propose more.
- It keeps to a site's `robots.txt` and waits between pages. A page that works only with scripts is opened in the Edge or
  Chrome of the computer, without a window and without your sign-ins.
- Sites that forbid AI, such as metrikai.lt, stay closed. Sites whose terms forbid programs, such as FamilySearch, are for
  you to open: download the page and attach it.
- For a resource that needs your account, Claude can use your own browser, where you are signed in, through Anthropic's
  extension [Claude in Chrome](https://claude.ai/chrome). It works in tabs that you can watch, and is told to stay on that
  site and only read. Preferences, "Claude", switches this on and off.

What is kept:

- The chat, the proposals and what Claude looked at stay on the computer, in `heartwood/trees` in the local application
  data (`%LOCALAPPDATA%` on Windows). Preferences, "Storage", shows how much was fetched and clears it.
- A scan that proves an accepted fact is copied into the tree, and of a book only the page. Claude's research notes go to
  `research/` in the tree.

The fourth view, "Usage", shows how much of your plan's limits is used and which tasks, tools, websites and pages cost the
most. The totals come from Claude Code, and how they are divided is an estimate. Dollars are API prices, which a plan does
not bill. Work in the Claude desktop app is not counted.

### In the Claude desktop app

Claude can also work with your tree from its own app. It then proposes changes from there, and you decide about them in
Heartwood.

1. In Heartwood, open Preferences, "Integrations", and save the extension beside "My tree is in Heartwood" where you find
   it again, such as on the desktop.
2. In the Claude app, open Settings, then Desktop app, and click "Manage" beside Extensions. In older versions: Settings,
   then Extensions.
3. Click "Advanced settings", then "Install Extension…", and choose the file that you saved.
4. It asks for a folder: choose the folder of your tree.
5. Start a new chat and write: "Check my family tree for mistakes."

If the window closes and nothing was installed, which some versions of the app on Windows do, rename the file so that it
ends in `.zip`, extract it, and choose the extracted folder with "Install Unpacked Extension" in the same place.

### For a tree that is not in Heartwood

Your tree can stay where it is, in another program or on a website, and Claude still works with Heartwood's method and
tools. No project is needed. Follow the steps above, but save the extension beside "My tree is somewhere else" and choose
a folder for scans and exported trees. "Other apps" in the same place copies the setup for other programs that run MCP servers on the computer. For Claude Code:

```sh
claude mcp add heartwood-research -- path/to/heartwood --mcp --documents=path/to/folder
```

- The folder is for scans, books, saved web pages and exported trees. Claude can read what is in it and nothing else on
  the computer, and changes nothing there.
- Export the tree as GEDCOM (`.ged` or `.gdz`) into that folder, and Claude can search it, check it for mistakes and see
  whom to verify next. People who may be alive are hidden in it, unless you switch that off in the extension or add
  `--living`. In other files of the folder nothing is hidden.
- Claude tells you what to change, with the evidence, and you enter it into your tree. MyHeritage and Geni forbid AI in
  an account, your own included, so Claude does not open them. On MyHeritage the export is under "Family tree", "Manage
  Trees".
- There is no list of resources, so Claude can open any public website that its `robots.txt` leaves open to programs and
  AI. Sites whose terms forbid programs stay for you to open. Your Claude program asks you before it uses a tool, as you
  have set it there.
- What was fetched, and a converted copy of an exported tree, stay on the computer. Preferences, "Storage", clears them
  under "Without a project".

## Files

```
my-family/
  people/Jonas Petraitis.md    one file per person
  sources/Kaunas 1902.md       one file per source: a register, a book, a letter, a website
  resources/Genmetrika.md      one file per place to search
  media/Jonas Petraitis.jpg    pictures and documents
  About.md                     everything else that belongs to no one person
  Imported.ged                 the records of the GEDCOM file that was imported, for the export
  research/                    what Claude looked for
  .trash/                      people who were removed
```

A person:

```markdown
---
name: Jonas Petraitis
sex: M
born: 12 MAR 1902
birthplace: Kaunas
died: ABT 1970
photo: media/Jonas Petraitis.jpg
parents:
  - "[[Petras Petraitis]]"
  - "[[Ona Kazlauskaitė]]"
partners:
  - "[[Marija Jonaitė]]"
---

Anything you like, in Markdown, with links to [[Marija Jonaitė|his wife]].
```

- Links use the file name, so two people of the same name need different file names.
  Obsidian understands them too, and updates them when you rename a file there.
- To add a person by hand, add a file. To connect people, list `parents` on the child and `partners` on
  either partner. Children and siblings follow from that.
- All properties are optional. The others are `married_name`, `deathplace` and `deceased: true` for
  someone whose date of death is not known, and `verified: 2026-12-27` for the day the facts were checked. `sex` is `M`, `F`, `X` or `U`.
- Dates are best written as in GEDCOM (`4 MAY 1985`, `ABT 1902`, `BET 1890 AND 1899`) or as `1985-05-04`.
- `gedcom`, in people and sources, is the record in `Imported.ged` that the file came from.
- Your own properties are left alone.

A source:

```markdown
---
title: "Kaunas: births in 1902"
author: Kaunas parish
published: 1902
repository: Lithuanian State Historical Archives
url: https://example.org/kaunas-1902
file: media/Kaunas 1902.pdf
---

Page 12, entry 48. The ink is faded.
```

A place to search. With `login: true` it needs your account, and Claude opens it only in your browser and if you allow that:

```markdown
---
title: Genmetrika
url: https://genmetrika.eu
covers: births, marriages, deaths
---

Registers by parish and year. Choose the parish first.
```

To cite a source, link to it from a person's text: `**Source:** [[Kaunas 1902]], page 12`. The app then shows that
person under the source. No two files of a tree, people, sources or resources, should have the same name.

The app reads the folder again whenever its window gets the focus, so changes from git, a sync or
another editor show up by themselves. Files it cannot read, links to people who have no
file and people who are their own ancestors are listed behind the warning sign at the bottom left. Everyone else is
still shown, and the app never writes to a file that it could not read.

## License

Copyright 2026 [aegis-dev](https://github.com/aegis-dev). Heartwood is free software under the [GNU AGPL 3.0](LICENSE). Anyone may use it, also
for paid work. Whoever distributes a program made from its code, or offers one over a network, must publish that program's
source under the same license. To use the code in a closed program, ask for a separate license.

The libraries, the font Source Sans 3 and the code in `vendor/` keep their own licenses, which come with every release in
`LICENSES.txt`.

The themes Ayu, Catppuccin, Everforest, Flexoki, Gruvbox, Solarized and Tokyo Night are the work of their authors,
as adapted by [gpui-component](https://github.com/longbridge/gpui-kit).
