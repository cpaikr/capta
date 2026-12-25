# Plugins

**Status:** proposed on 2026-12-24. Nothing here is decided or built.

capta does what every capture needs. What only one person needs, such as filing
captures by client or reading the text in them, that person has their own AI agent
write as a plugin. capta stays small, and each user gets what fits their work.

The general preference behind this is a draft in the mytech repository,
`draft/architecture/small-cores-and-user-written-extensions.md`.

## For the user

1. A Plugins menu in the editor lists the plugins. A click starts one with the
   finished image. It answers with text for the clipboard, a picture to add, or a
   message.
2. The menu ends with "Make a plugin", which copies the
   [contract](plugin-contract.md) to the clipboard. The user pastes it into any AI
   agent and says what the plugin should do.
3. The agent writes a folder, and the plugin is in the menu the next time it opens.

The contract is one page and built into capta, so what the user copies matches the
version they have. ShareX works in a similar way: its
[Actions](https://getsharex.com/actions) pass the captured file to an outside program.

## What stays in capta

| Part | Why plugins stay out |
| --- | --- |
| Capture mode | It swallows mouse input. Code that hangs there takes the mouse away from every program |
| Black-out, and everything that moves pictures | What was hidden must stay hidden |
| Marks, tools and undo | Every mark must survive being moved, cut, undone and opened again |
| The library | It holds window titles, and originals without their black-outs |

A plugin gets the finished image that Copy gives, its size and its time, and nothing
else. It answers with data, which capta applies by its own rules: an added picture is
an ordinary picture that can be moved and undone.

## What was left out of capta

`PLAN.md` leaves these out. Some would come back as plugins:

| Left out | As a plugin |
| --- | --- |
| Export to a folder | Yes. Worked in the trial below |
| Reading text (OCR) | Yes, but amounts need checking. Worked in the trial on a Mac, where a few amounts lost a digit. On Windows, [PowerShell can use the built-in recognition](https://www.powershellgallery.com/packages/psocr), with Korean as a separate download. Not tried |
| Pinning a capture on screen | Only if a plugin's window may stay open past the time limit |
| Saved tool styles, stamps | No. They are data, and need a file or a folder of pictures instead of a program |
| Video and GIF recording | No. It needs capture mode, so it is a program of its own |

## Not proposed

- **Plugin code inside capta,** as a DLL, a script or WebAssembly. A fault in a DLL
  takes the editor down. WebAssembly reaches only what capta hands it, while the
  plugins wanted so far need folders and text recognition. Each of them would turn
  capta's own types into a promise to others while they still change.
- **Starting after every capture.** Nothing is blacked out yet at that moment, and
  nobody has looked at the image.
- **Listing plugins in `settings.toml`.** One mistake there, and capta uses the
  defaults for all settings.

## Limits

- A plugin is an ordinary program with the user's rights. capta cannot stop it from
  sending an image somewhere, and "Make a plugin" has to say so.
- A plugin can be wrong without anyone noticing. capta checks the form of an answer
  and shows which plugin it came from. Only the user can check the content.
- What a plugin prints may be text from a capture, so capta never logs it.

## Trial on 2026-12-24

A new agent got the contract page and a request in Korean, as a colleague would write
it, and nothing else. It was to save into monthly folders and copy the path, read
tables as text, and add a band with the date and 대외비. A stand-in for
`capta-cli check` took the place of capta, on a Mac.

- All three plugins passed their first check, the first within two minutes. The
  whole run took 49 minutes, about 43 of them on the plugin that reads text.
- Passing said nothing about the figures. In three made-up tables between 1280 x 720
  and 1920 x 1080, the finished plugin lost a digit in 4 of 1,483 cells: 71,300,201
  became 7,300,201. One table of 3840 x 2160 came back with too many or too few cells
  in 34 of its 96 rows.
- The page left out where plugins are kept, where an added picture goes, when the
  image was taken, and that a check runs the plugin for real. It now says so. The
  corrected page has not been tried.

## Where the code would go

| Crate | Part |
| --- | --- |
| `capta-core` | A `plugin` module that reads `plugin.toml`, builds the request and checks the answer |
| `capta-editor` | The menu, and what happens with an answer. It asks for a run through `Host` and hears back through `Ask`, as with the file dialogs. A late picture is added only if the same image is still open, as with files today |
| `capta` | Starts the program, ends it and everything it started when the time is up, and deletes the folder of the run |
| `capta-cli`, new | `check`. It is a program of its own because `capta.exe` has no console |

The tray process does not change.

## Open questions

| Question | Proposal |
| --- | --- |
| Which two plugins would the owner use every day? | Filing by client and month, and reading text. Without two, do not build this |
| May a plugin get the window title and the app's name? | Not at first. A title can name a client, and today it never leaves the library |
| May a plugin start after every capture? | Not at first. Later only if the user turns it on for one plugin, and the tray menu shows that it is on |
| May agents fetch captures through a command, as with aitasks? | Later, through `capta-cli`, and only finished images |
| May an answer name areas to black out, such as ID numbers it found? | Later. capta would add ordinary black-outs, and the user still has to look for missed ones |

## Order of work

1. Finish "Waiting for Windows" and milestone 5 in `PLAN.md`. They do not depend on
   this.
2. Settle the first question above.
3. Build the running of a plugin and `capta-cli check`, then the menu.
4. Repeat the trial on Windows, with a new agent and only the contract page.
