# Heartwood

A desktop viewer for family trees kept as Markdown files. Open a folder and see the tree, much as
Obsidian opens a folder of notes. There is no database: a tree is plain text that you can put in git,
Google Drive or any other storage, and edit with any editor.

## Run

You need [Rust](https://rustup.rs). On Windows, its installer also offers the Visual Studio build tools with
the Windows SDK, which are needed too. On Debian or Ubuntu, first install `libxkbcommon-x11-dev`,
`libwayland-dev`, `libfontconfig-dev` and a Vulkan driver.

```sh
cargo run --release                  # reopens the last folder
cargo run --release -- path/to/tree  # opens this one
```

The first build takes some minutes. The program is the single file `target/release/heartwood`, which can be
copied anywhere: there is nothing to install. The last folder and what you choose in Preferences are kept in
`heartwood/settings.json` in the user's configuration folder (`%APPDATA%` on Windows).

## Start a tree

Choose "New project" in the menu, then add the first person or import a GEDCOM file (`.ged`, or `.gdz` with pictures; versions 5.5 to 7.0).
Email addresses, record ids and change dates are left out of the import. Everything else in
the file ends up in the Markdown.

There is no export back to GEDCOM, so keep the original file.

## Change a tree

Click someone to open them in the panel on the right.

- The "+" beside parents, partners, children and siblings adds one: type a name, then choose someone who is in the
  tree already or make a new person.
- The "×" that appears beside a relative ends that relation. Both people stay in the tree. Partners who have a child
  together stay partners, and siblings follow from their parents.
- "Edit" changes names, dates and notes. "Remove person", at its bottom, moves the file to `.trash/` in the project and
  takes the person out of the properties of their relatives. To undo it, move the file back to `people/` and link the
  relatives again.
- "New person" in the menu adds someone who is not related to anyone yet.

## Files

```
my-family/
  people/Jonas Petraitis.md    one file per person
  sources/Kaunas 1902.md       one file per source: a register, a book, a letter, a website
  media/Jonas Petraitis.jpg    pictures and documents
  About.md                     everything else that belongs to no one person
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
  someone whose date of death is not known. `sex` is `M`, `F`, `X` or `U`.
- Dates are best written as in GEDCOM (`4 MAY 1985`, `ABT 1902`, `BET 1890 AND 1899`) or as `1985-05-04`.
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

To cite it, link to it from a person's text: `**Source:** [[Kaunas 1902]], page 12`. The app then shows that
person under the source. No two files of a tree, people or sources, should have the same name.

The app reads the folder again whenever its window gets the focus, so changes from git, a sync or
another editor show up by themselves. Files it cannot read, links to people who have no
file and people who are their own ancestors are listed behind the warning sign at the bottom left. Everyone else is
still shown, and the app never writes to a file that it could not read.

The themes Ayu, Catppuccin, Everforest, Flexoki, Gruvbox, Solarized and Tokyo Night are the work of their authors,
as adapted by [gpui-component](https://github.com/longbridge/gpui-kit).
