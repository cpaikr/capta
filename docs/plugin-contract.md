# Writing a capta plugin

**Status:** proposed, not built. [plugins.md](plugins.md) has the reasons.

capta is a screenshot tool for Windows 11 with an editor. A plugin is a folder with a
program in it. capta lists it in the editor's Plugins menu, and starts the program
with the finished image when the user clicks it there. Nothing starts by itself.

Any language will do that runs on the user's PC. Windows PowerShell 5.1
(`powershell`) is on every one. Check that anything else, such as Python, is there.

## The folder

Make a folder for the plugin in `%LOCALAPPDATA%\capta\plugins`, with a
`plugin.toml`:

```toml
capta = 1
name = "Read text"
run = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "read-text.ps1"]
timeout_seconds = 30
```

| Key | |
| --- | --- |
| `capta` | The version of this contract, 1 |
| `name` | What the menu shows, up to 40 characters |
| `run` | The program and its arguments. The program is looked for in the plugin's folder, then on `PATH` |
| `timeout_seconds` | Optional, 1 to 300, 30 if left out. After that capta ends the program and everything it started |

Any other key is an error. The menu reads the folders each time it opens, so a new
plugin needs no restart. To remove a plugin, delete its folder.

## What the program gets

It starts in the plugin's folder, without a console window, and reads one JSON
object from standard input:

```json
{
  "capta": 1,
  "image": "C:\\Temp\\capta\\7f3a\\image.png",
  "width": 1280,
  "height": 720,
  "taken": "2026-12-24T15:21:06+09:00",
  "folder": "C:\\Temp\\capta\\7f3a",
  "check": false
}
```

| Field | |
| --- | --- |
| `image` | The finished image as a PNG file, the same as Copy gives. The user's marks are part of it |
| `width`, `height` | Its size in pixels |
| `taken` | When the image was captured or first pasted |
| `folder` | A folder for this run, which the program may write to. capta deletes it when the program ends, so save what is to be kept somewhere else |
| `check` | `true` when `capta-cli check` started the program. Leave the user's own folders alone then |

Characters other than ASCII arrive as `\uXXXX`, so any JSON parser reads Korean paths
correctly.

While the program runs, the user can go on editing, and can stop it.

## What it answers

One JSON object on standard output, or nothing. Every field can be left out:

```json
{"text": "Total 1,234", "image": "band.png", "message": "Copied 3 lines"}
```

| Field | capta then |
| --- | --- |
| `text` | puts it on the clipboard. An empty one leaves the clipboard alone |
| `image` | adds this PNG or JPEG file from `folder` below what is there, as a pasted picture. The user can move it and undo it. It is not added if another image was opened meanwhile |
| `message` | shows it in the status line. One line in the user's language, cut after 200 characters |

Any other field is an error. A plugin cannot change or replace what is already in the
image.

An exit code other than 0 means that the plugin failed. capta then changes nothing
and shows the last line of standard error, so write there what the user should know.

Write both outputs in UTF-8. Many programs, Windows PowerShell among them, use the
PC's own code page unless told otherwise, which breaks Korean text.

## Trying it

```text
capta-cli check FOLDER
```

This runs the plugin on a sample image with Korean and English text, without the
editor, and prints as JSON what capta would do.

A passed check means that capta understands the answer, not that the answer is right.
Try the plugin on images like the user's own, in the size of their screen. If it reads
figures, compare them with the image, and have `message` tell the user to do the same.
