# Research with an AI

Heartwood has no AI of its own. It gives your AI app the tools to work on your tree: Claude, or any other
app on your computer that can run MCP servers. Put the two windows side by side, tell the app "Go on with the research of my
family tree in Heartwood", and watch.

![The research view, with the tree coloured by progress](research.png)

**The AI changes nothing in the tree.** It proposes changes, each with its reason and its evidence, and you accept or reject
them one by one. An accepted one can be undone as long as nobody has edited the files since.

## Connect your AI app

Preferences, "Integrations", has the steps for each app and copies the setup.

![Integrations in Preferences, with the steps for the Claude app](integrations.png)

For the Claude desktop app:

1. Save the extension beside "My tree is in Heartwood" where you find it again, such as on the desktop.
2. In the Claude app, open Settings, then Desktop app, and click "Manage" beside Extensions. In older versions: Settings,
   then Extensions.

   ![The page Extensions in the settings of the Claude app](claude-extensions.png)

3. Click "Advanced settings", then "Install Extension…", and choose the file that you saved. Or drag the file onto this page.
4. Click "Install". The warning says what an extension could do, because it runs a program on your computer. Heartwood's
   tools give the AI the open tree and the files that you attach, and write only proposals and research notes.

   ![Claude asks whether to install Heartwood](claude-install.png)

   Heartwood is then in the list:

   ![Heartwood among the installed extensions](claude-installed.png)

5. Start a new chat and write: "Go on with the research of my family tree in Heartwood."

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

## The view Research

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

## What you can ask for

- "Go on with the research": from person to person, beginning with whom you answered about. It adds evidence and looks for
  missing parents.
- "Check my tree for mistakes": impossible dates, people who are in it twice, facts without a source.
- "Verify Jonas Petraitis" or "Find relatives of Jonas Petraitis". The robot above a name in the tree opens that person in
  the research, with these words to copy.
- "Read what I attached": drop files or folders on the view Research. It takes photos and scans, PDF, DjVu and TIFF, Word,
  Excel and OpenDocument files, saved web pages, texts, and zip files with any of these.

## Living people

- An AI that you connect sees everyone in the tree, living people included, and may look up personal information about them
  during the research. What it reads is sent to the company that runs it. Heartwood says so once, when you first open the
  view Research or "Integrations". If you do not want that, do not connect one.
- It begins with those born more than a hundred years ago, because later records are mostly closed.

## Websites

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

## What is kept

- Proposals, the list of requests and the scans that were fetched stay on the computer, in `heartwood/trees` in the local
  application data (`%LOCALAPPDATA%` on Windows). Preferences, "Storage", shows how much was fetched and clears it.
- The research about each person goes to `research/` in the tree. A scan that proves an accepted fact is copied into the tree,
  and of a book only the page.

## For a tree that is not in Heartwood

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
