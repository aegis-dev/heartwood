<img src="icons/icon.svg" alt="" width="96" align="right">

# Heartwood

A desktop app for family trees kept as Markdown files, for Windows, macOS and Linux. Open a folder and see the tree, much as
Obsidian opens a folder of notes.

![The tree with one person open beside it](docs/window.png)

- **Your files.** No account and no database: a tree is plain text that you can put in git, Google Drive or any other
  storage, and edit with any editor.
- **GEDCOM in and out.** Bring a tree from another program or website, and take it along again.
- **Sources.** Link facts to registers, books and letters, and mark people as verified once there is evidence.
- **Research with an AI, if you like.** Your own AI app, such as Claude, searches archives and proposes what to
  add, and you accept or reject each change. What it reads of your tree, living people included, goes to the company that
  runs it. Without one, Heartwood sends nothing anywhere.

![The view Research, with the tree coloured by progress](docs/research.png)

## Install

Download the file for your computer from [Releases](https://github.com/aegis-dev/heartwood/releases). The installer for
Windows and the view Research come with version 0.2.

| Computer | File |
| --- | --- |
| Windows | `windows-x64-setup.exe`, or `windows-x64.zip` to use it without installing |
| macOS 12 or later | `macos.zip` |
| Linux | `linux-x64.tar.gz` |

The programs are not signed yet, so Windows and macOS warn the first time.
[Getting started](docs/getting-started.md#install) says what to click.

## Documentation

- [Getting started](docs/getting-started.md): install, import or start a tree, change it, export it
- [Research with an AI](docs/research-with-ai.md): connect Claude or another app, and what it sees and does
- [The files of a tree](docs/file-format.md): the Markdown format, to edit by hand or with other programs

## Build it yourself

You need [Rust](https://rustup.rs). On Windows, its installer also offers the Visual Studio build tools with
the Windows SDK, which are needed too. On a Mac, install Xcode's command line tools. On Debian or Ubuntu, first install
`libxkbcommon-x11-dev`, `libwayland-dev`, `libfontconfig-dev` and a Vulkan driver.

```sh
cargo run --release                  # reopens the last folder
cargo run --release -- path/to/tree  # opens this one
```

The first build takes some minutes. The program is the single file `target/release/heartwood`.

## License

Copyright 2026 [aegis-dev](https://github.com/aegis-dev). Heartwood is free software under the [GNU AGPL 3.0](LICENSE). Anyone may use it, also
for paid work. Whoever distributes a program made from its code, or offers one over a network, must publish that program's
source under the same license. To use the code in a closed program, ask for a separate license.

The libraries, the font Source Sans 3 and the code in `vendor/` keep their own licenses, which come with every release in
`LICENSES.txt`.

The themes Ayu, Catppuccin, Everforest, Flexoki, Gruvbox, Solarized and Tokyo Night are the work of their authors,
as adapted by [gpui-component](https://github.com/longbridge/gpui-kit).
