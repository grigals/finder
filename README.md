> [!IMPORTANT]
> **DEVELOPER NOTE**
>
> This is my attempt to re-write a modern vibe coded alternative to a combination of tools I've used for over 10 years. Fast file search, duplicate file finding and locating what is filling up the disk.
>
> Feel free to submit ideas or a PR.


<div align="center">

<img src="docs/screenshots/icon.png" width="96" height="96" alt="">

# Finder

**Every file on your PC, as fast as you can type.**

*Formerly Swiftfind*

A very fast file and folder search for Windows: a million names in a few milliseconds, as you type.

[![MIT licence](https://img.shields.io/badge/licence-MIT-5B8CFF)](LICENSE)
[![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-5B8CFF)](#install)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-5B8CFF)](app/Cargo.toml)

<img src="docs/screenshots/main.gif" alt="Typing a search in the main window">

</div>

## What it does

- **Searches as you type:** names and paths across all fixed drives or the folders you choose
- **Finds anything:** filters, wildcards, regex, sizes, dates, duplicates and text inside files
- **Glance:** a quick search over any program, on a hotkey of your choice
- **Duplicates:** finds copies in chosen folders and moves the ones you pick to the Recycle Bin (`Ctrl+Shift+D`)
- **Disk Space:** what takes up room, folder by folder, as a list or as blocks (`Ctrl+Shift+S`)
- **Always up to date:** follows changes while it runs and catches up quickly at the next start (NTFS change journal)
- **USB drives:** picked up when plugged in, let go when you eject them
- **Preview pane,** and drag and drop to other programs
- **Command line and AI tools:** `sfind`, and a built-in MCP server so AI tools can search your files
- **Looks at home on Windows:** light and dark, your accent colour, and Acrylic or Mica glass on Windows 11
- **No administrator needed;** with administrator rights it reads NTFS drives directly
- **Private:** nothing leaves your PC except the update check, which can be turned off

## Glance

`Ctrl+Alt+Space` opens Glance from any program. Installed apps come first, then files and folders.

<img src="docs/screenshots/glance.gif" alt="Opening Glance and typing a search">

| Keys | Action |
| --- | --- |
| `Enter` | Open |
| `Ctrl+Enter` | Open file location |
| `Alt+Enter` | All results in the main window |

Right-click a result for more. The hotkey, the number of results and the glass are under Settings > Glance
(`Ctrl+,` in the main window). Closing the main window leaves Finder in the notification area, so that the hotkey
keeps working; that can be changed under Settings > General.

## Searching

Terms can be combined. `*.exe path:program wordc` finds the programs with `wordc` in their name that are somewhere under
a path containing `program`:

<img src="docs/screenshots/search.png" alt="Results for a search with a wildcard and a path">

<details><summary>Dark theme</summary>

<img src="docs/screenshots/search-dark.png" alt="Results for a search with a wildcard and a path">

</details>

| Search | Finds |
| --- | --- |
| `report 2024` | names with both words |
| `jpg\|png` | either one |
| `report !draft` | `report` without `draft` |
| `*.pdf` | wildcards |
| `ext:png;jpg` | by extension |
| `size:>10mb` | by size |
| `dm:last7days` | by date modified |
| `folder:` / `file:` | only folders / only files |
| `path:photos` | anywhere in the path |
| `in:c:\photos` | anywhere inside a folder; `parent:` for directly inside |
| `pic:` `video:` `audio:` `doc:` `zip:` `exe:` | by kind |
| `regex:^img.*\.png$` | regular expression |
| `content:todo` | text inside files (slow) |
| `child:package.json` | folders that contain it |
| `empty:` | empty folders |
| `dupe:` | repeated names |
| `dupecontent:` | files with the same contents (slow) |

`F1` lists everything.

| Keys | Action |
| --- | --- |
| `Enter` / `Ctrl+Enter` | open / open file location |
| `Ctrl+Shift+C` | copy the full name |
| `F2` / `Del` | rename / move to the Recycle Bin |
| `Alt+P` | preview pane |
| `Ctrl+D` | bookmark this search |
| `Ctrl+S` | export the results as CSV, EFU or text |
| `Ctrl+N` / `Ctrl+T` | new window / keep on top |

## Duplicates

Files with the same contents, in the folders you choose, of any kind or only the file types you name. Select copies
by date, folder or name, such as every `photo (1).jpg`, `photo - Copy.jpg` or `photo copy 2.jpg` beside its
`photo.jpg`, then move them to the Recycle Bin all at once or one group at a time. Each is compared byte by byte with
one that stays before it goes. One copy always stays, unless you confirm, each time, that you want every copy gone.

<img src="docs/screenshots/duplicates.png" alt="Duplicates found in a folder of photos and downloads">

<details><summary>Dark theme</summary>

<img src="docs/screenshots/duplicates-dark.png" alt="Duplicates found in a folder of photos and downloads">

</details>

## Disk Space

What takes up room, starting at your drives: the largest folders and files first, as a list or as blocks. Click a
folder to look inside. The sizes come from the index, so there is nothing to scan. Online-only files aren't counted.

<img src="docs/screenshots/space.png" alt="Disk Space listing the largest folders of a drive">

<details><summary>Dark theme</summary>

<img src="docs/screenshots/space-dark.png" alt="Disk Space listing the largest folders of a drive">

</details>

## Make it yours

<img src="docs/screenshots/options.png" alt="The Appearance settings">

<details><summary>Dark theme</summary>

<img src="docs/screenshots/options-dark.png" alt="The Appearance settings">

</details>

Settings apply at once. They live in `%APPDATA%\Swiftfind\settings.json`, a text file you can edit; changes count
within a few seconds while Finder runs. The index is kept in `%LOCALAPPDATA%\Swiftfind`. Settings > Backup and
files opens both, and resets the settings while keeping where Finder looks, bookmarks and recent searches.

## Speed

The index is kept in memory, so searches don't touch the disk (except `content:` and `dupecontent:`).
With a million made-up files and folders, on one PC:

| Search | Hits | Time |
| --- | ---: | ---: |
| `report` | 81,067 | 2.4 ms |
| `holiday jpg !draft` | 5,806 | 3.5 ms |
| `dm:2019` | 157,744 | 5.3 ms |
| `ext:png;jpg size:>1mb` | 127,708 | 10.7 ms |
| `path:system report` | 35,716 | 11.0 ms |
| `regex:^img.*9\.png$` | 296 | 32.5 ms |
| `dupe:` | 1,422 | 92.1 ms |

Those are means of repeated runs. Loading the saved index took 70 ms, and sorting everything by another column
about 24 ms at best. The index takes 71 MB. To measure your own PC, run `Finder --bench`.

## Command line

```powershell
sfind -n 20 --sort size "ext:pdf dm:thisyear"
```

`sfind --help` lists the options. It needs `Finder.exe` in the same folder and is fastest while Finder runs.

`Finder.exe` has options too:

| Option | Does |
| --- | --- |
| `--search <text>` | starts with a search |
| `--root <folder>` | indexes only this folder (can be repeated) |
| `--new` | opens another window |
| `--mcp` | runs the MCP server |
| `--background` | starts in the notification area |
| `--bench` | measures speed |
| `--install` / `--uninstall` | installs or removes the program; `--silent` asks nothing |

## AI tools

To add Finder to Claude Code, use the full path to the program:

```powershell
claude mcp add --scope user finder -- "C:\path\to\Finder.exe" --mcp
```

## Install

Run `Finder-Setup-x.y.z.exe` from the [newest release](https://github.com/grigals/finder/releases). It installs
for the current user and needs no administrator rights; remove it again in Windows Settings > Apps. Updating from
Swiftfind, as it was called before, moves the program to `%LOCALAPPDATA%\Programs\Finder`. Its shortcuts and start
with Windows carry over, and settings and the index stay in their `Swiftfind` folders. If you added it to an AI tool
by hand, change the path there to `Finder.exe`. The installer is not code-signed, so Windows SmartScreen may warn
about it.

If Finder ever crashes, it writes a short report to `%LOCALAPPDATA%\Swiftfind\logs`. Reports stay on your PC; at
most 10 are kept, for up to 30 days. A report can contain file names, so check it before sharing.

## Updates

Finder looks for a new release once a day and only tells you. When you press **Update**, it downloads the setup,
checks it against GitHub's SHA-256 checksum, closes, installs the new version and opens again. In Settings > Updates
you can switch the check off or include test versions. Releases from another GitHub address are shown there but never
installed.

## Build

Windows only. Needs Rust 1.95 or newer and the Visual Studio C++ build tools.

```powershell
cd app
cargo build --release --locked
```

That makes `Finder.exe` in `app/target/release`. It is also the installer: under a name with "setup" in it, or
started with `--install`, it installs itself together with `sfind.exe`, which it carries inside. Before pushing, run
`python ..\app-standards\scripts\appkit.py check` (formatting, lints and tests, the same as CI). CI, releases and
the rules for contributors come from [app-standards](https://github.com/grigals/app-standards).

<details>
<summary>Trying a change, pictures and releases</summary>

`scripts\try.ps1` builds a branch on this PC and starts it in place of the running Finder, so a change can be tried
before CI runs. Give it a branch name to build that branch from GitHub in a folder of its own beside this one, and
`-Check` to also run formatting, lints and tests. It tidies `app/target` once it grows past 8 GB.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\try.ps1 some-branch
```

`python scripts/pictures.py` redraws the pictures on this page from a build in `app/target/debug`, in light and dark.
It uses the program's `--screenshot` mode, which lists only Windows' own folders and invented files.

GitHub Actions checks, builds and tests every push, and builds the installer. To publish a release, run
`python ..\app-standards\scripts\appkit.py release x.y.z` on a commit of main whose CI passed, then push main and the
tag. The release workflow publishes the installer that CI on main built, with `SHA256SUMS.txt`.

</details>

## Disclaimer

Finder is provided as is, without warranty of any kind. Moving duplicates to the Recycle Bin is your choice; check
what you selected first. Finder is inspired by [Everything](https://www.voidtools.com/) and is not affiliated with
or endorsed by voidtools, Apple, Microsoft, Google or any other company.

## Licence

[MIT](LICENSE). Built with [egui](https://github.com/emilk/egui); bundled libraries and fonts keep their own licences.
