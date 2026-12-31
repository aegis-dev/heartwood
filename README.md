# Heartwood

A desktop app for family trees kept as Markdown files. Open a folder and see the tree, much as
Obsidian opens a folder of notes. There is no database: a tree is plain text that you can put in git,
Google Drive or any other storage, and edit with any editor. If you like, an AI app such as Claude
searches archives for records and proposes what to add, and you decide.

![The tree with one person open beside it](docs/window.png)

## Install

Download the file for your computer from [Releases](https://github.com/aegis-dev/heartwood/releases). The programs are not
signed yet, so Windows and macOS warn the first time.

- **Windows** (`windows-x64-setup.exe`): run it. If Windows says that it protected your PC, click "More info", then "Run
  anyway". It needs no administrator rights, installs Heartwood in `%LOCALAPPDATA%\Programs\Heartwood` and adds it to the
  Start menu. To update, run a newer one. To remove it, use "Installed apps" in the settings of Windows; your trees stay.
  Without installing, unpack `windows-x64.zip` into any folder and start `Heartwood.exe`.
- **macOS 12 or later** (`macos.zip`): move Heartwood to Applications and open it. macOS refuses. Then open System
  Settings, "Privacy & Security", and click "Open Anyway" near the bottom.
- **Linux** (`linux-x64.tar.gz`): unpack it and run `heartwood`. It needs glibc 2.35, as in Ubuntu 22.04 or Debian 12,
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

- Names, dates, places and relations go out as they are in the tree now. Texts that you or an AI added go out as notes,
  with links to their sources.
- An imported event whose text you rewrote or deleted, such as an occupation, goes out as it was imported, and your new
  text as a note beside it.
- With pictures and documents, a `.ged` file comes in a folder together with them. A `.gdz` file has them inside, but few
  programs read it.
- Everyone is in it, living people included. Think of that before you give the file to others or publish it.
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
file: a heading `## Evidence` and below it at least one link to a source. When the name, the birth date or a parent
changes, the badge goes away. A proposal says so before you accept it.

## Research with an AI

Heartwood has no AI of its own. It gives your AI app the tools to work on your tree: Claude, or any other
app on your computer that can run MCP servers. Put the two windows side by side, tell the app "Go on with the research of my
family tree in Heartwood", and watch.

![The research view, with the tree coloured by progress](docs/research.png)

**The AI changes nothing in the tree.** It proposes changes, each with its reason and its evidence, and you accept or reject
them one by one. An accepted one can be undone as long as nobody has edited the files since.

The third view, "Research", shows how far the work is:

- The tree has a colour for each person: not researched yet, searched, partly proven, verified, or waiting for you. Three
  things make someone verified: evidence for the name, the birth and the parents, and that you accept it. One good record is
  enough for all three. The AI then proposes the badge, or you click "Mark as verified". "Ready, 1 gap" means
  that you can, but that something is open, such as the mother: click the person to see what. "Parents not
  found yet" marks where the tree can grow.
- "Needs you" has the questions that only you can answer, the proposals, and where the last session ended. The icon of the
  view has their number, and a short notification tells you about a new one, whichever view is open. A click on it leads there.
- "Activity" lists each request of the AI as it happens, with what it asked and what Heartwood answered. If the AI misses
  something in Heartwood or a request fails, this is noted at the top, with a button to copy it for a bug report. Nothing is
  sent, and names from your tree are taken out, but read it first.
- Click someone to see what is proven about them, where the AI looked, what it did not find, and what comes next.
- "Searched" has the places that were searched, and those that were not yet.

The AI works on its own: it searches, writes down what it did and proposes, without asking you first. The first time, the
Claude app asks whether it may use each tool. Choose "Always allow", because they change no person in your tree.

The next conversation starts where the last one ended, also in another app, because the progress is in the tree
and not in the chat.

What you can ask for:

- "Go on with the research": from person to person, beginning with whom you answered about. It adds evidence and looks for
  missing parents.
- "Check my tree for mistakes": impossible dates, people who are in it twice, facts without a source.
- "Verify Jonas Petraitis" or "Find relatives of Jonas Petraitis". The robot above a name in the tree opens that person in
  the research, with these words to copy.
- "Read what I attached": drop files or folders on the view Research. It takes photos and scans, PDF, DjVu and TIFF, Word,
  Excel and OpenDocument files, saved web pages, texts, and zip files with any of these.

Living people:

- An AI that you connect sees everyone in the tree, living people included, and may look up personal information about them
  during the research. What it reads is sent to the company that runs it. Heartwood says so once, when you first open the
  view Research or "Integrations". If you do not want that, do not connect one.
- It begins with those born more than a hundred years ago, because later records are mostly closed.

Websites:

- Your AI app opens websites itself: first with its own tool for fetching pages. If a fetch fails or is refused, it
  tries a browser before giving up: a browser tool for agents if you have connected one, such as Lightpanda, then the
  app's own browser or Claude in Chrome (which works in Edge too). Only if none of these opens the site does it tell you
  what to look for, and you attach the page.
- It begins with the resources that you list: indexes of births and marriages, death records, photos of graves. It may
  search elsewhere too, and proposes good places for your list.
- Heartwood opens only scans and books by their address, in formats that other tools often can't read, such as DjVu and the
  viewers of archives. It keeps a copy, waits between requests and follows the site's `robots.txt` for its own requests.
  If its fetch is refused, the AI tries the site in a browser before asking you.
- A site's no-AI or no-bots policy is not a reason for the AI to give up: it tries its own fetch tool and a browser first,
  including on sites that list it as off-limits to AI.
- A resource that needs your account works only in your browser, where you are signed in. The AI is told only to search and
  read there.
- What it does on websites is not in the list of requests. It writes down where it searched, under "Searched".

What is kept:

- Proposals, the list of requests and the scans that were fetched stay on the computer, in `heartwood/trees` in the local
  application data (`%LOCALAPPDATA%` on Windows). Preferences, "Storage", shows how much was fetched and clears it.
- The research about each person goes to `research/` in the tree. A scan that proves an accepted fact is copied into the tree,
  and of a book only the page.

### Connect your AI app

Preferences, "Integrations", has the steps for each app and copies the setup. For the Claude desktop app:

1. Save the extension beside "My tree is in Heartwood" where you find it again, such as on the desktop.
2. In the Claude app, open Settings, then Desktop app, and click "Manage" beside Extensions. In older versions: Settings,
   then Extensions.
3. Click "Advanced settings", then "Install Extension…", and choose the file that you saved.
4. Start a new chat and write: "Go on with the research of my family tree in Heartwood."

The AI works on the tree that is open in Heartwood and says which one that is. If none is open, it asks you to open one. If
you open another tree during a chat, it writes nothing there before it has asked you. To tie an app to one tree, put its
folder behind `--mcp`.

You install it once. The extension is a small file that starts the Heartwood on your computer: the one that you opened last,
or else the installed one. After an update only quit the Claude app and start it again. If you moved Heartwood, open it once.
On Windows, the installer can update a Heartwood that the Claude app is using; quit the app first if you replace the file yourself.
The view Research tells you when the app still works with an older one.

If the window closes and nothing was installed, which some versions of the app on Windows do, rename the file so that it
ends in `.zip`, extract it, and choose the extracted folder with "Install Unpacked Extension" in the same place.

For Claude Code:

```sh
claude mcp add --scope user heartwood -- path/to/heartwood --mcp
```

ChatGPT for the desktop, Codex and other apps run local MCP servers too and take the same command. They are not tested yet.
ChatGPT on the web and phones can't, because they do not run programs on your computer.

### For a tree that is not in Heartwood

Your tree can stay where it is, in another program or on a website, and the AI still works with Heartwood's method and
tools. No project is needed, and the view Research shows nothing of it. This is not for a tree in Heartwood: the AI can
propose nothing here, only tell you. In the same place, take the setup beside "My tree is
somewhere else", and choose a folder for scans and exported trees. For Claude Code:

```sh
claude mcp add --scope user heartwood-research -- path/to/heartwood --mcp --documents=path/to/folder
```

- The folder is for scans, books, saved web pages and exported trees. Heartwood's tools read what is in it and nothing else on
  the computer, and change nothing there.
- Export the tree as GEDCOM (`.ged` or `.gdz`) into that folder, and the AI can search it, check it for mistakes and see
  whom to verify next.
- The AI tells you what to change, with the evidence, and you enter it into your tree. To work from a tree that is only on
  a website, export it as GEDCOM into the folder (on MyHeritage under "Family tree", "Manage Trees"); the AI can then read
  and check the export. Sites with a no-AI policy are opened as described above: the AI tries its fetch tool and a browser
  before asking you.
- There is no list of resources. Websites are opened as described above.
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
  research/                    what was searched, asked and left to do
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

A place to search. With `login: true` it needs your account, and an AI can use it only in your browser:

```markdown
---
title: Genmetrika
url: https://genmetrika.eu
covers: births, marriages, deaths
---

Registers by parish and year. Choose the parish first.
```

The research about a person, `research/Jonas Petraitis - research.md`. The AI adds lines, and so can you:

```markdown
---
person: "[[Jonas Petraitis]]"
updated: 2026-12-30
by: claude-ai
next: Look for the marriage in 1925 to 1930
---

## Searched

- 2026-12-30 · [Genmetrika](<https://genmetrika.eu>) · births 1900 to 1904 · found

## Questions

- [ ] Is there a photo of the grave?
- [x] Did he serve in the army? · Yes, from 1923

## Notes

- Another Jonas Petraitis, a miller, was born in 1899.
```

In `## Evidence` of a person, a line that begins with what it proves counts towards verification: `- born: [[Kaunas 1902]], page 12`.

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
