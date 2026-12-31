# The files of a tree

A tree is a folder of Markdown files. You can edit them with any editor, and Obsidian can open the folder too.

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

No two files of a tree, people, sources or resources, should have the same name.

## A person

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

In `## Evidence` of a person, a line that begins with what it proves counts towards verification: `- born: [[Kaunas 1902]], page 12`.

To cite a source, link to it from a person's text: `**Source:** [[Kaunas 1902]], page 12`. The app then shows that
person under the source.

## A source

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

## A place to search

With `login: true` it needs your account, and an AI can use it only in your browser:

```markdown
---
title: Genmetrika
url: https://genmetrika.eu
covers: births, marriages, deaths
---

Registers by parish and year. Choose the parish first.
```

## The research about a person

It is in `research/Jonas Petraitis - research.md`. The AI adds lines, and so can you:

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

## When files change

The app reads the folder again whenever its window gets the focus, so changes from git, a sync or
another editor show up by themselves. Files it cannot read, links to people who have no
file and people who are their own ancestors are listed behind the warning sign at the bottom left. Everyone else is
still shown, and the app never writes to a file that it could not read.
