# trm

A macOS terminal with one window per process, a login shell and 10,000 lines of scrollback. Written in Rust with no third-party crates. The terminal runs on the main AppKit event loop. There are no tabs, panes, plugins or background services.

## Build and run

Install Rust and the Xcode command line tools. Run `make` to build and ad-hoc sign `Trm.app` with the hardened runtime. Use `make run` to launch it. `make install` replaces `/Applications/Trm.app`.

## Controls

| Key | Action |
| --- | --- |
| ⌘A | Select the active screen and its scrollback |
| ⌘C | Copy the selection, or accept a pending clipboard request when nothing is selected |
| ⌘V | Paste filtered text |
| ⌘N | Open a separate window in the foreground process's directory |
| ⌘+ or ⌘= / ⌘− | Increase or decrease font size |
| ⌘0 | Restore the default font size |
| ⌘[ / ⌘] | Darken or brighten phosphor text |
| ⌘P | Cycle through amber, green, white and full color |
| ⌘W / ⌘Q | Close this window with confirmation for a foreground job |
| Option+key | Send Meta+key to the program |
| Ctrl+C | Interrupt the foreground program |

Drag to select. Double-click selects a word and triple-click selects a line. Hold Shift to select when an application captures the mouse. Dragging beyond the edge scrolls through history. Drop files to insert quoted paths. A keypress returns to the live screen.

Font size, gamma and display mode are saved in `~/.config/trm/config`. New windows inherit the current settings. Full color preserves the application’s RGB values, which is useful for diffs. Amber is the default.

## Codex

Run `codex` normally. Shift+Enter inserts a newline in the composer. Use `codex --no-alt-screen` for inline mode with terminal scrollback.

The terminal reports `xterm-256color` and true color. It supports the first three [Kitty keyboard enhancements](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) with independent stacks for the two screens, focus events, SGR mouse motion, alternate scrolling, synchronized output, bracketed paste, cursor shapes, mode reports and default color queries. The parser accepts fragmented UTF-8, CSI and OSC sequences across PTY reads.

## Architecture

| Module | Responsibility |
| --- | --- |
| `main.rs`, `view.rs` | App state, AppKit callbacks, clipboard, scheduling |
| `pty.rs` | Login shell, nonblocking I/O, terminal size, foreground job |
| `vt.rs`, `vt/protocol.rs` | Grid, scrollback, cursor, character widths, escape sequences and replies |
| `input.rs` | Keys, mouse reports, selection, paste and file drops |
| `render.rs`, `font.rs` | Software rendering, embedded 3270 Nerd Font, glyph and color caches |
| `fallback.rs` | Cached system glyph coverage for missing characters and combined text |
| `surface.rs`, `ffi.rs` | IOSurface buffers and macOS bindings |
| `settings.rs` | Bounded settings and atomic writes |

Each visible row tracks which of two surfaces needs repainting. A new edit marks both. Presenting a frame clears only the bit for the surface drawn. A stale back buffer alone never schedules a frame. Updates coalesce for 8 ms. Synchronized output defers drawing for up to about 150 ms.

The embedded font handles the common path. Box drawing, blocks and Braille use procedural masks. Other glyphs use AppKit on cache misses. Emoji render as shaded masks. Unicode cluster support is bounded and does not implement full text shaping. Height changes can move rows into and out of scrollback. Width changes resize the grid without reflowing history. There is no marked-text preview for input methods.

## Trust boundaries

The terminal parser, input encoder, renderer, embedded font parser and settings module forbid unsafe Rust. The platform modules bridge to macOS. Terminal output cannot set the window title, execute a local action through a hyperlink, or read the clipboard. The title follows the foreground working directory.

OSC 52 may offer UTF-8 text for copying. Trm ignores read queries, invalid Base64, unsupported targets and oversized messages. A pending request expires after ten seconds. Copying an existing selection takes priority. Paste strips escape sequences' control bytes, DEL and encoded C1 controls. Tabs and line breaks are preserved. In shells without bracketed paste, a line break can run a command.

## Verification

Run `make test` for the release suite. The PTY tests use Python, IPython when installed, and the macOS process tools. The suite also checks fragmented terminal input, malformed messages, selection, glyph coverage, idle frames and pixel equality between incremental and full redraws.

Run `cargo test --release codex_offline -- --ignored` with Codex CLI installed to test the composer in both screen modes using a temporary home and a loopback provider. It does not submit a prompt. Run `cargo test --release bench -- --nocapture --test-threads=1` for parser and rendering timings.
