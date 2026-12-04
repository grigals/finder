# Swiftfind

A very fast file and folder search for Windows: a million names in a few milliseconds, as you type.
Written in Rust with [egui](https://github.com/emilk/egui), inspired by [Everything](https://www.voidtools.com/)
and not affiliated with voidtools.

![Typing a search in the main window](docs/screenshots/main.gif)

## Features

- Searches names and paths as you type, across all fixed drives or chosen folders
- Filters, wildcards, regex, sizes, dates, duplicates and file contents
- Glance, a quick search over any program, on a hotkey of your choice
- Glass windows on Windows 11, as see-through as you like, in light and dark, with a colour of your choice
- A list of categories and bookmarks at the side, which collapses to symbols; compact rows and text size
- Keeps the index up to date while it runs, and catches up quickly at the next start (NTFS change journal)
- Picks up USB drives when they are plugged in, and lets go of them when you eject them
- Finds duplicate files in chosen folders, and moves the ones you select to the Recycle Bin (`Ctrl+Shift+D`)
- Shows what takes up space, folder by folder, as a list or a map (`Ctrl+Shift+S`)
- Preview pane, and drag and drop to other programs
- Command line search (`sfind`) and a built-in MCP server, so AI tools can search your files
- Works without administrator rights; with them, it reads NTFS drives directly

## Glance

`Ctrl+Alt+Space` opens Glance from any program. Installed apps come first, then files and folders.

![Opening Glance and typing a search](docs/screenshots/glance.gif)

| Keys | Do |
|---|---|
| `Enter` | open |
| `Ctrl+Enter` | show in folder |
| `Alt+Enter` | all results in the main window |

Right-click a result for more. The hotkey, the number of results and the glass are under **Settings > Glance**
(`Ctrl+,` in the main window). Closing the main window leaves Swiftfind in the notification area, so that the hotkey
keeps working; that can be changed under **Settings > General**.

## Searching

Terms can be combined. `*.exe path:program wordc` finds the programs with `wordc` in their name that are somewhere under
a path containing `program`:

![Results for *.exe path:program wordc](docs/screenshots/search.png)

| Search | Finds |
|---|---|
| `report 2024` | names with both words |
| `jpg\|png` | either one |
| `report !draft` | `report` without `draft` |
| `*.pdf` | wildcards |
| `ext:png;jpg` | by extension |
| `size:>10mb` | by size |
| `dm:last7days` | by date modified |
| `folder:` / `file:` | only folders / only files |
| `path:photos` | anywhere in the path |
| `pic:` `video:` `audio:` `doc:` `zip:` `exe:` | by kind |
| `regex:^img.*\.png$` | regular expression |
| `content:todo` | text inside files (slow) |
| `dupe:` | repeated names |
| `dupecontent:` | files with the same contents (slow) |

`F1` lists everything.

## Duplicates

Files with the same contents, in the folders you choose, of any kind or only the file types you name. Select copies
by date, folder or name, such as every `photo (1).jpg` beside its `photo.jpg`, then move them to the Recycle Bin all at
once or one group at a time. One copy always stays, unless you confirm, each time, that you want every copy gone.

![Duplicates found in a folder of photos](docs/screenshots/duplicates.png)

## Space

What takes up space, starting at your drives: the largest folders and files first, as a list or as blocks. Click a
folder to look inside. The sizes come from the index, so there is nothing to scan. Online-only files aren't counted.

## Settings

![The Appearance page in dark](docs/screenshots/options.png)

## Speed

The index is kept in memory, so searches don't touch the disk (except `content:` and `dupecontent:`).
With a million made-up files and folders, on one PC:

| Search | Hits | Time |
|---|---:|---:|
| `report` | 81,067 | 2.4 ms |
| `holiday jpg !draft` | 5,806 | 3.5 ms |
| `dm:2019` | 157,744 | 5.3 ms |
| `ext:png;jpg size:>1mb` | 127,708 | 10.7 ms |
| `path:system report` | 35,716 | 11.0 ms |
| `regex:^img.*9\.png$` | 296 | 32.5 ms |
| `dupe:` | 1,422 | 92.1 ms |

Those are means of repeated runs. Loading the saved index took 70 ms, and sorting everything by another column
about 24 ms at best. The index takes 71 MB. To measure your own PC, run `swiftfind --bench`.

## Command line

```powershell
sfind -n 20 --sort size "ext:pdf dm:thisyear"
```

`sfind --help` lists the options. It needs `swiftfind.exe` in the same folder and is fastest while Swiftfind runs.

`swiftfind.exe` has options too:

| Option | Does |
|---|---|
| `--search <text>` | starts with a search |
| `--root <folder>` | indexes only this folder (can be repeated) |
| `--new` | opens another window |
| `--mcp` | runs the MCP server |
| `--background` | starts in the notification area |
| `--bench` | measures speed |

## AI tools

To add Swiftfind to Claude Code, use the full path to the program:

```powershell
claude mcp add --scope user swiftfind -- "C:\path\to\swiftfind.exe" --mcp
```

## Settings and privacy

- Settings are in `%APPDATA%\Swiftfind\settings.json`, a text file that can be edited. Changes count within a few
  seconds while Swiftfind runs.
- The index is in `%LOCALAPPDATA%\Swiftfind`.
- Once a day Swiftfind asks github.com whether there is a newer release, and tells you if so. It downloads nothing.
  You can turn this off under **Settings > Updates**, and also choose to hear about test versions.
- If Swiftfind crashes, it tries to write a small report to `%LOCALAPPDATA%\Swiftfind\logs`. Reports stay on your PC;
  at most 10 are kept, for up to 30 days and 512 KB in total. A report can contain file names, so check it before
  sharing.

## Building

Windows only. You need Rust 1.95 or newer with the MSVC toolchain, and the Visual Studio C++ Build Tools.
Run these in `app/`:

```powershell
cargo build --release
```

```powershell
cargo test
```

```powershell
cargo clippy --all-targets -- -D warnings
```

The first makes `swiftfind.exe` and `sfind.exe` in `app/target/release`.

To try a change before CI runs, run this from the repository folder. Give a branch name to build that branch from GitHub
in a folder of its own beside this one, and `-Check` to also run formatting, lints and tests. It starts the new build in
place of the running Swiftfind and tidies `app/target` once it grows past 8 GB.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\try.ps1 some-branch
```

GitHub Actions checks, builds and tests every push, and builds the installer. To publish a release, set the version in
`app/Cargo.toml`, commit the updated `Cargo.lock`, and push a matching tag such as `v0.1.0`. Releases are not
code-signed, so Windows may show a warning.

## Licence

[MIT](LICENSE). Bundled libraries and fonts keep their own licences.
