<div align="center">

<img src="assets/icon.png" alt="Diskobra icon" width="128" height="128">

# Diskobra

Find out what uses your disk, and free the space safely. A fast, native disk analyzer for macOS.

<a href="https://github.com/chareca/diskobra/releases"><img src="https://img.shields.io/badge/Download-for%20macOS-d9381e?style=for-the-badge&logo=apple&logoColor=white" alt="Download Diskobra for macOS"></a>

[![Latest release](https://img.shields.io/github/v/release/chareca/diskobra?label=release)](https://github.com/chareca/diskobra/releases)
[![License: GPL-3.0-only](https://img.shields.io/badge/license-GPL--3.0--only-blue)](LICENSE)
[![macOS 11+](https://img.shields.io/badge/macOS-11%2B-lightgrey?logo=apple)](https://github.com/chareca/diskobra/releases)

<img src="docs/images/diskobra.gif" alt="A purple cobra of glowing pixels with a detective hat catches files in bubbles while Diskobra scans a disk. Then it coils into a spiral that shows the folders, each with its own color" width="720">

</div>

## What it does

- **Disk map:** shows the content of a folder as a spiral of glowing pixels. The largest items are in the center, and each one has its own color. Click one to open it.
- **Clean up:** lists data that is usually safe to remove, for example Xcode and Cargo build data and app caches. The apps or tools make these files again when they need them.
- **Doubtful items:** items that Diskobra cannot judge (installers, old logs, the Trash, some cache folders) are in a separate group. They are never preselected. You open and examine each one.
- **Large files:** the largest files, with a filter for the age of the file.
- **Duplicates:** finds files with the same content (BLAKE3 hash). The list never lets you select the last copy. Copies that Finder made can share their space, so removing them can free less than their size.
- **Apps:** the installed apps with their data. **Leftovers** shows files of apps that you removed. All leftovers are doubtful.
- **Other disks:** the startup disk, internal and external disks, mounted network shares and computers over SSH, for example a Raspberry Pi or a NAS.
- **Fast:** in a test on one Apple silicon Mac, a warm-cache scan of 200,000 synthetic files took about 0.12 s. `du -sk` took 0.54 to 0.66 s on the same files. Your result depends on the disk and the cache.

<div align="center">
<img src="docs/images/map.png" alt="The map of a home folder: each folder has the same color on the spiral and in the list next to it" width="720">

<img src="docs/images/cleanup.png" alt="The Clean up view: groups of files that are usually safe to remove, and a separate group of doubtful items" width="720">
</div>

The data in the images is invented.

## Install

1. Download the `.dmg` from [GitHub Releases](https://github.com/chareca/diskobra/releases) and move Diskobra to Applications.
2. The app is not notarized. The first time, open it, then go to System Settings > Privacy & Security and click **Open Anyway**.
3. For a complete scan, give Diskobra **Full Disk Access** in System Settings > Privacy & Security. Without it, macOS hides some items, and the app tells you how many.

macOS can ask for these permissions again after an update.

To make sure that GitHub built your download from this repository, run `gh attestation verify Diskobra-<version>.dmg -R chareca/diskobra`.

Requires macOS 11 or later.

## SSH hosts

Diskobra uses the `ssh` program of macOS and your `~/.ssh/config`, so aliases and keys work as in Terminal. It uses keys only: it never asks for a password and never stores one. Diskobra can scan as `root`, but it removes files only as a normal user. Before the first scan, connect one time in Terminal to accept the key of the host.

## Safety

- Removal moves items to the Trash by default.
- Removal is permanent only for SSH hosts, network volumes and items that are already in the Trash. Diskobra asks you to confirm it first.
- Doubtful items are separate and never preselected.
- Diskobra records its actions in a local log. See [PRIVACY.md](PRIVACY.md).

## Build from source

You need a Rust toolchain (see `rust-toolchain.toml`) on macOS. `scripts/bundle.sh` also needs `jq`.

```sh
cargo run --release -- [PATH]   # PATH is optional: the app scans it at once
scripts/bundle.sh               # makes dist/Diskobra.app and a .dmg
```

## Add a language

The interface is in English. It follows the language of macOS when a translation exists.

1. Make `src/i18n/es.rs` (use your language code) with a `TEXTS` table of English text and translation pairs.
2. Declare `mod es;` in `src/i18n.rs`.
3. Add `("es", es::TEXTS)` to `LANGUAGES` in `src/i18n.rs`.

## Security and privacy

- [SECURITY.md](SECURITY.md): how to report a vulnerability.
- [PRIVACY.md](PRIVACY.md): what the app stores and what it sends.

## License

[GPL-3.0-only](LICENSE)
