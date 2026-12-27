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
copied anywhere: there is nothing to install. It remembers the last folder and the colours in
`heartwood/settings.txt` in the user's configuration folder (`%APPDATA%` on Windows).

## Start a tree

Open an empty folder and import a GEDCOM file (`.ged`, or `.gdz` with pictures; versions 5.5 to 7.0).
Email addresses, record ids and change dates are left out of the import. Everything else in
the file ends up in the Markdown.

There is no export back to GEDCOM, so keep the original file.

## Files

```
my-family/
  people/Jonas Petraitis.md    one file per person
  media/Jonas Petraitis.jpg    pictures
  About.md                     sources and other records that belong to no one person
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
- To add a person, add a file. To connect people, list `parents` on the child and `partners` on
  either partner. Children and siblings follow from that.
- All properties are optional. The others are `married_name`, `deathplace` and `deceased: true` for
  someone whose date of death is not known. `sex` is `M`, `F`, `X` or `U`.
- Dates are best written as in GEDCOM (`4 MAY 1985`, `ABT 1902`, `BET 1890 AND 1899`) or as `1985-05-04`.
- Your own properties are left alone.

The app reads the folder again whenever its window gets the focus, so changes from git, a sync or
another editor show up by themselves. Files it cannot read are listed under "problems" at the top.
