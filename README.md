# CloneCraft

Find the twins on every drive. CloneCraft has three modules:

| Module | Finds |
| --- | --- |
| **1. Movies** | The same film more than once (matched by title and year, and optionally by running time or exact bytes). The best copy is kept, judged by resolution, source, HDR, codec and size. It also flags names that use `.` `_` `-` `+` `~` and similar characters where spaces belong (`The.Matrix.1999.1080p.mkv`, `Inception_2010_BluRay.mp4`), and can rename them. |
| **2. TV shows** | Repeated episodes (`S01E02`, `1x02`, `Season 1/02 - Title`, multi-episode and dated shows), **ordered by series, then season and episode**. |
| **3. All files** | Any identical files of any type. It compares size first, then a quick hash, then a full BLAKE3 or SHA-256 hash, and shows how much space you can free. |

It scans every mounted drive (or the drives and folders you pick), skips system folders, and lets you exclude paths, names, file types, glob patterns, regular expressions and size ranges, either everywhere or for one module.

## Safe by default

* A scan only looks. You always see a preview of the plan first.
* **Delete** mode moves extra copies to the Recycle Bin / Trash, to a quarantine folder, or (only if you choose it) deletes them permanently.
* **Consolidate** mode moves the extra copies into a duplicates folder that mirrors where they came from. It can also file the kept films into `Movies/Title (Year)/` and episodes into `TV/Series/Season 01/`, taking subtitles and artwork along. It never overwrites anything. Moves between drives are copied, checked and only then removed.
* Nothing changes until you confirm, or pass `--yes` on the command line.
* **Hard safeguard:** just before each file goes, CloneCraft checks again that another kept, unchanged and physically separate copy from the same group is on disk. If not, the file stays. Hard links are never counted as copies, and online-only cloud files are never downloaded.
* Every run writes a log and a JSON report. You can also export CSV.

## Media servers

Once files have changed, CloneCraft can ask **Plex** (refresh the movie and TV libraries), **Radarr** (`RescanMovie`), **Sonarr** (`RescanSeries`) and **Jellyfin** (library scan) to rescan. Each one is off until you turn it on. If a server can't be reached, the log says so and the clean-up still finishes.

## Downloads

Get the latest build from [Releases](../../releases):

| System | File |
| --- | --- |
| Windows 10 / 11, 64-bit Intel/AMD | `CloneCraft-windows-x64.zip` |
| Windows 11 on ARM | `CloneCraft-windows-arm64.zip` |
| Windows 10, 32-bit | `CloneCraft-windows-x86.zip` |
| macOS, Apple silicon (M1 and later) | `CloneCraft-macos-apple-silicon.zip` |
| macOS, Intel | `CloneCraft-macos-intel.zip` |
| Linux x86_64: Debian/Ubuntu/Mint, Fedora/RHEL/openSUSE, any distro | `.deb`, `.rpm`, `.AppImage`, `.tar.gz` |
| Linux ARM64 (Raspberry Pi 4/5 64-bit, ARM servers) | `.deb`, `.rpm`, `.AppImage`, `.tar.gz` |
| Any Linux, command line only (static, includes Alpine and ARMv7) | `clonecraft-cli-linux-*-musl.tar.gz` |

The builds are not code-signed. On Windows, click *More info → Run anyway*. On macOS, right-click the app and choose *Open* the first time.

## Command line

`clonecraft` is the command-line tool and `clonecraft-gui` (or `CloneCraft.app`) is the window. `clonecraft --gui` opens the window too.

```
clonecraft --movies                          # preview duplicate films on all drives
clonecraft --tv --root "D:\TV"               # just one folder
clonecraft --movies --tv --all-files         # any combination; --all for all three
clonecraft --all-files --min-size 1MB --exclude "*.iso" --exclude-ext tmp
clonecraft --all --apply                     # do it, after asking (moves to the Recycle Bin)
clonecraft --all --mode consolidate --review-dir E:\Duplicates --organize \
           --movies-dir E:\Movies --tv-dir E:\TV --apply --yes
clonecraft --movies --rename-special --apply
clonecraft --list-drives
clonecraft --test-servers
clonecraft --all --export-json report.json --export-csv report.csv
clonecraft                                   # interactive menu
```

Run `clonecraft --help` for every option.

## Settings

Settings are stored in `clonecraft.yaml` (or `.json`) in your user settings folder (`%APPDATA%\CloneCraft`, `~/Library/Application Support/CloneCraft`, `~/.config/CloneCraft`). A `clonecraft.yaml` in the current folder takes priority, and command-line flags override both. `clonecraft --init-config clonecraft.yaml` writes a file with every option. Server keys can also come from a `.env` file or the environment: `CLONECRAFT_PLEX_URL`, `CLONECRAFT_PLEX_TOKEN`, `CLONECRAFT_RADARR_KEY`, `CLONECRAFT_SONARR_KEY`, `CLONECRAFT_JELLYFIN_KEY`.

## Building

Install Rust, then run `cargo build --release`. On Linux you also need `libgtk-3-dev libxkbcommon-dev libgl1-mesa-dev`. `cargo build --release --no-default-features` builds only the command line. `cargo test` runs the tests.

## License

GNU General Public License v3.0 or later. See [LICENSE](LICENSE).
