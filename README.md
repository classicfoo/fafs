# Search

<p align="center"><img src="assets/logo/search-app-icon.svg" width="112" alt="Search squared S app icon"></p>

Search is a desktop file and folder finder built with Rust and egui. It runs on Linux and Windows.

## Windows download

Download the latest portable [Search.exe](https://github.com/classicfoo/fafs/releases/latest/download/search.exe) from the [GitHub Releases page](https://github.com/classicfoo/fafs/releases).

## Features

- Debounced, case-insensitive filename search across nested folders. Separate words match independently, and results are sorted by modification time with the newest first.
- All, Folders, and Files filters.
- Keyboard-first result navigation with the arrow keys and Enter to open the selected item.
- Open an item with its default application by double-clicking or pressing Enter.
- Right-click actions for copying a path or quoted filename, opening an item's directory in the file manager, opening a text file with an editor, touching its modification time, renaming, converting spaces to lowercase underscores, archiving, and moving it to the system recycle bin/trash.
- Copy a file or folder directly to the clipboard on Windows.
- Multiple search roots with per-directory inclusion controls, plus archive folder, editor, and result type settings saved in the operating system's per-user configuration directory.
- F2 renames the selected item. Ctrl+Backspace removes the previous word from the search field.

## Build

Install Rust with Cargo, then run:

```sh
cargo check --locked
cargo test --locked
cargo build --release
```

On Linux, the window system development packages for X11/Wayland and OpenGL are required. On Windows, run the same Cargo commands from a Rust toolchain prompt. GitHub Actions runs `cargo check` and `cargo test` on pushes, pull requests, and manual CI runs using standard GitHub-hosted Ubuntu runners.

## Releases

Push a version tag such as `v1.0.0` to start an optimized Windows x64 build on a standard GitHub-hosted Windows runner:

```sh
git tag v1.0.0
git push origin v1.0.0
```

GitHub Actions publishes `search.exe` to a GitHub Release with generated release notes. Existing releases are retained. You can also run **Windows Release** manually from the Actions tab; the executable is then available as a workflow artifact for seven days, without creating a release. Cargo dependencies and build files are cached between runs. Release compilation runs in GitHub Actions rather than on the VPS.

## Settings

Add, remove, and enable search locations from the location popover. Directory choices and inclusion checkboxes are saved automatically. Existing settings with a single `search_directory` are migrated to a one-directory list. Open **Settings** to choose the archive directory and optional editor application or script. Choose All, Folders, or Files from the filter tabs below the search field. The first launch uses the Documents folder when available, otherwise the home folder. An empty editor setting opens text files with the system's default application.

The bundled `config.example.json` shows the settings format. User settings are stored under the platform's standard configuration directory and are not written into the source checkout.

## License

This project is licensed under GPL-3.0-or-later. See [LICENSE](LICENSE).
