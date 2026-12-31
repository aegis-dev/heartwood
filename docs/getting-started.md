# Getting started

## Install

Download the file for your computer from [Releases](https://github.com/aegis-dev/heartwood/releases). The programs are not
signed yet, so Windows and macOS warn the first time.

- **Windows** (`windows-x64-setup.exe`, from version 0.2 on): run it. If Windows says that it protected your
  PC, click "More info", then "Run anyway". It needs no administrator rights, installs Heartwood in `%LOCALAPPDATA%\Programs\Heartwood` and adds it to the
  Start menu. To update, run a newer one. To remove it, use "Installed apps" in the settings of Windows; your trees stay.
  Without installing, unpack `windows-x64.zip` into any folder and start `Heartwood.exe`.
- **macOS 12 or later** (`macos.zip`): move Heartwood to Applications and open it. macOS refuses. Then open System
  Settings, "Privacy & Security", and click "Open Anyway" near the bottom.
- **Linux** (`linux-x64.tar.gz`): unpack it and run `heartwood`. It needs glibc 2.35, as in Ubuntu 22.04 or Debian 12,
  `libxkbcommon-x11-0` and a Vulkan driver.

## Start a tree

Choose "New project" in the menu, then add the first person or import a GEDCOM file (`.ged`, or `.gdz` with pictures; versions 5.5 to 7.0).
Email addresses are left out of the import. Everything else in the file ends up in the Markdown, except record ids and
change dates, which stay in `Imported.ged`.

To look around without a tree of your own, import [the invented family Oakley](../tests/data/oakley.ged).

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

Heartwood can work together with an AI app such as Claude, which searches for records and proposes what to add. See
[Research with an AI](research-with-ai.md).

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

## Where things are kept

A tree is the folder that you chose. [The files of a tree](file-format.md) says what is in it and how to edit it by hand.
The last folder and what you choose in Preferences are kept in `heartwood/settings.json` in the user's configuration
folder (`%APPDATA%` on Windows, `~/.config` elsewhere).
