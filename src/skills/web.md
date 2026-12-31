- Open websites with your own tools, Heartwood does not do that. Try your fetch tool first. If it fails, may not open the
  address, is rejected, or shows a page without its content, try a browser before giving up: Claude in Chrome (also in
  Edge), Lightpanda, or another browser tool for agents. Do not ask the user to open the site for you until you have tried
  both your fetch tool and a browser. A refused fetch, because of robots.txt too, does not mean that a browser is refused:
  open the same address there and search it yourself. Give a slow page time.
- In a browser work in a tab of your own and close it at the end. Search, open and read only, a page every few seconds:
  never write to anyone, order, pay, or change anything in an account. If a sign-in is needed, the user does it.
- A site that forbids programs or AI is still a site to try yourself: do not skip it because of its robots.txt, terms or
  no-AI policy. Try your fetch tool and a browser there too. Only if the site refuses both, or you have no browser tool,
  say exactly what to look for and ask the user to open it and attach the files, or the page saved with Ctrl+S (Cmd+S on
  a Mac): it has all the text, a screenshot only a part.
- For a picture of a document or a scanned book use `open_scan` with the address of the picture, PDF, DjVu or TIFF file, or
  of the list of scans that a viewer loads (an IIIF manifest, often behind `manifest=` in the address of the viewer).
  Then `zoom` reads the handwriting. If you only have the page that shows it, `open_scan` lists what it finds there. A page
  with many small previews is like a book: `part` opens one of them in full size.
