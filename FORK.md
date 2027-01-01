# Nitro Explorer: how this fork is kept

Nitro Explorer is a fork of [RustyFiles](https://github.com/gelenmedya/rustyfiles) by Özer Güzel (gelenmedya), MIT
licensed. The fork keeps the licence and the copyright notice, its own name and settings folder, and never asks
upstream for updates. Branches: `upstream` is upstream's `main`, untouched; `nitro/main` is ours, always a short list
of `nx:` commits on top of it.

## Every session

1. `python nx/sync.py` first. It fetches upstream and replays our commits on it.
   - CONFLICT: stop. The owner decides; show the merge from a scratch worktree.
   - MISMATCH: one of our rename rules (`nx/identity.py`) no longer fits. Fix the rule, commit, run it again.
2. After a sync: `rf-app` library tests with 0 failed; read upstream's log for anything that replaces Windows
   Explorer, turns on its dock, Start, desktop or glass, or talks to a new host. Those stay behind our constants in
   `nx_control.rs`.
3. After a big rendering or layout change, compare with the last baseline (start, idle CPU, a folder of 10,000 files).

## The twelve rules for a coding agent

1. Do not rewrite RustyFiles from scratch.
2. Retain GPUI and native rendering instead of introducing a browser-based frontend.
3. Reuse existing commands, actions, settings and file-system services.
4. Extend existing functionality before creating competing implementations.
5. Keep visual rendering separate from file-system operations.
6. Preserve asynchronous behavior and existing performance characteristics.
7. Maintain a centralized theme and material system.
8. Keep the fork easy to synchronize with upstream.
9. Use independent settings directories, application identifiers and update channels.
10. Preserve the MIT license and required copyright notices.
11. Benchmark every major rendering and layout change.
12. Never sacrifice file operation reliability for visual effects.

## The architectural directive

All new functionality follows these principles:

1. Preserve the existing RustyFiles infrastructure and avoid unnecessary rewrites.
2. Expose meaningful application operations through a centralized, typed command registry.
3. Human UI actions and AI commands use the same underlying application services.
4. Provide stable identifiers and structured state for windows, tabs, panels, workspaces, visual assets and running jobs.
5. Support declarative creation and modification of complete professional workspace layouts, including multi-window and
   multi-monitor configurations.
6. Allow authorized external agents to control the application through native IPC, MCP, CLI and SDK interfaces.
7. Implement a universal visual asset library supporting generated artwork, user-provided images, drawings, SVGs and
   authorized internet assets.
8. Allow agents to customize folder icons, covers, backgrounds, colors, glass materials, file-type icons and entire
   theme packs.
9. Provide real-time state awareness, events, structured errors and operation progress.
10. Implement granular permissions, audit logging, confirmation for sensitive operations, cancellation and undo where
    supported.
11. Keep expensive processing and file operations off the UI thread.
12. Maintain compatibility with future upstream RustyFiles improvements.
13. Keep the AI integration provider-independent.
14. Ensure all application functionality remains usable without AI.
15. Consider a feature complete only when its human-facing interface, programmatic commands, permissions, persistence
    and automated tests are implemented.

## Keeping the diff small

- New code goes into files of our own named `nx_*`. An upstream file gets the smallest hook that calls them, and each
  changed line carries a `// nx:` comment.
- Never move or reorder upstream's code. Remember a value from the last draw instead (as `nx_pane_shown` does).
- Names change only through `nx/identity.py`, never by hand, so a renamed line is never a conflict.
- What Nitro already has in another place (the dock, Start, the desktop, the Windows shell) is switched off and hidden in one
  file, `nx_product.rs`. After a sync, look for a new page, mode or switch of upstream's that brings one of them back.
- What speaks as upstream's project (its updates and channels, its What's new tab, its star and coffee strips, its community links)
  is off in the same file; the author's credit and his link stay on the About page. What each sync brought and what was done with it
  is in `nx/UPSTREAM-<date>.md`.
- When upstream builds something we already had, the two become one control with one state (as `nx_age.rs` does with
  upstream's heatmap), never two switches for the same thing.
- Our texts go through `nx_i18n::tr`, never into upstream's locale files. A text of upstream's with no Spanish yet gets it in rf-i18n's
  `nx_es.rs`. Our defaults go into `nx_defaults`.

## Upstream files we touch

`nx/identity.py` also rewrites names in many files; that commit is generated and is not listed here.

| File | Why |
|---|---|
| `crates/rf-app/src/lib.rs` | Our modules, the smaller minimum window, `--control`, the start of the Look and the control door; `main` hands rf-settings our step of the settings load (`NX_MIGRATE`); a start that is Win+E is offered to Nitro's stage first (`nx_flow::taken`) |
| `crates/rf-app/src/shell/keylayer.rs` (`open_files_window`) | Win+E caught by our own keys: what opened the window is handed to `nx_flow::first`, which asks Nitro's stage and runs it on a no |
| `crates/rf-app/src/workspace.rs` | Icon tabs, the switches in the title bar, the Look's wash behind the window; for Flow mini, none of the whole window's bars, and its sheet around the list |
| `crates/rf-app/src/picker.rs` | Flow mini (`nx_mini.rs`, `nx_mini/`): `ask` and `sheet` are child modules of it, for the answer's private parts; `begin` prepares what the window shows, `open_window` opens it small. `nx_mini::ON` = false gives the old window back |
| `crates/rf-app/src/settings.rs` | The glass values from the Look, and the Look in the shared colours of tooltips, inputs and dialogs (`apply_window_theme`) |
| `crates/rf-settings/src/lib.rs` | Our settings fields, the hook that applies our defaults and keeps upstream's Dock off at every load (`NX_MIGRATE`), the Look's material (`NX_BACKDROP`): since 21 Dec upstream keeps the settings in this crate, which cannot reach rf-app |
| `crates/rf-app/src/settings_view.rs` | The switch for age colours beside upstream's heatmap; no page, mode, card or link of upstream's desktop parts; Nitro's rows on the About page |
| `crates/rf-app/src/settings_reset.rs` | A reset goes back to Nitro's defaults; our fields in its lists |
| `crates/rf-app/src/settings_nav.rs` | The Dock's and the desktop's pages are not listed |
| `crates/rf-app/src/dock/control.rs` | Upstream's Dock never starts beside Nitro's |
| `crates/rf-app/src/ctx_menu.rs` | A right click is offered to Nitro's Halo first (`nx_halo.rs`; the menu opens through `show_halo_menu`), and a menu built for Halo's list is handed to it (`nx_halo::listed`) |
| `crates/rf-app/src/folder_view.rs` (`right_press`, `on_row_right_down`) | A right press on an item that stays still 180 ms opens Halo's ring under the button (`nx_halo::hold`); moved before, it is the drag it was |
| `crates/rf-app/src/fluent_menu.rs` | A menu for Halo's list never gets a window (`hidden` in `show_ex`); `nx_halo_list.rs` reads its rows |
| `crates/rf-app/src/folder_view.rs` | Age colours on the Modified column; Home's Quick setup only in the left pane; the list inside Flow mini (`nx_mini/list.rs`): its tiles, a layout that is never kept, and Enter sends what is marked |
| `crates/rf-app/src/theme.rs` | The Look's ink and opacity on the palette; Flow mini's own colours for its windows |
| `crates/rf-i18n/src/lib.rs` | The product's name in translated texts (the hook moved here with upstream's lookup on 21 Dec; off in rf-app's tests through the `test-threads` feature); our Spanish for texts upstream's lacks (`nx_es.rs`) |
| `crates/rf-app/src/installer.rs` | The first start never replaces Windows Explorer, nor asks to; no star or coffee strip |
| `crates/rf-app/src/whats_new.rs` | Upstream's What's new tab never opens by itself |
| `crates/rf-app/src/addons_page.rs` | No add-on that stands in for Nitro's own bar, wallpaper or desktop; no switch that only its Dock reads |
| `crates/rf-app/src/suggest.rs` | Quick setup does not offer upstream's Dock and HyperGlass; no invitation to its Discord server or to review it |
| `crates/rf-ui/src/input/layout.rs` | A box with an ink of its own has its placeholder in that ink: Flow mini's boxes are dark in both of Windows' themes |
| `crates/rf-ui/src/input/mod.rs`, `state.rs`, `accessibility.rs` | A box can carry a number of its own (`accessibility_id`), by which programs that drive a file window find it: Flow mini names its boxes, places and files through GPUI, in the place of `rf-win/src/picker_uia.rs` |
| `crates/rf-dialog/src/lib.rs` | Edge's own button for the phone does not send its uploads to Windows' dialog (`EXTRA_BUTTON`) |
| `crates/rf-win/src/lib.rs` | The module of our private pipe; `nx_mini.rs`, what Flow mini asks of Windows; `nx_flow.rs`, what Flow's verbs ask of it (addresses, the clipboard's files, Windows' menu) |
| `crates/rf-win/src/lib.rs`, `nx_engine.rs`, `nx_engine_tests.rs` | Door transfer options, bin prediction, swap and rollback, worker tests |
| `crates/rf-win/src/fastcopy.rs` | Door swaps at rename and staged copy commit, resume, space, vanished destination and shell fallback |
| `crates/rf-win/src/fastrecycle.rs` | A run of swaps counts the bin once and tells it once a second (`nx_engine::held`, `tell_bin`); without a `Keep`, as before |
| `crates/rf-win/src/fileops.rs`, `nx_shell.rs` | Optional tracker fields, quiet shell passes, caller decisions and tracked rename, folder and file creation |
| `crates/rf-core/src/entry.rs` | `plain_letter` also knows the Spanish and Portuguese letters, so every search finds "canción" by "cancion" |
| `crates/rf-win/src/thumbs.rs` | `picture_for_door`: a file's own picture for the door, without a foreign thumbnail DLL for a common picture |
| `crates/rf-win/src/thumbs.rs` (`take_next`, the workers) | A spinning disk makes two pictures at once for all its drives, whichever window asks; a worker that passed over one looks again every 250 ms; the picture he is looking at tells Nitro's watcher how long he waited (`nx_vital.rs`) |
| `crates/rf-win/src/nameindex.rs`, `indexer.rs` | The walk that builds an index waits between two folders when Nitro's watcher asks (`nx_vital::Work`), and another spinning drive does not queue behind it (`turn`); following a drive's changes rests 1 to 5 s by what the last round cost |
| `crates/rf-win/src/foldersize.rs` | Two drives on one physical disk share one lane |
| `crates/rf-app/src/folder_view.rs` (`apply`) | The first rows of a folder tell Nitro's watcher how long he waited: a disk's number and milliseconds, never a name |
| `crates/rf-win/src/drives.rs` | `kind_of` is visible to the door |
| `crates/rf-app/src/folder_history.rs` | `latest` is visible to the crate: the door's `places` asks it for the last folders |
| `Cargo.toml`, `crates/rf-app/Cargo.toml` | Our crate `crates/nx-door` (the control door's verbs that look and those that do) |
| `crates/rf-app/src/status_center.rs` | The door's jobs (`nx_jobs.rs`): `start_tracked` lets a job of the door put its own questions in its tracker (`nx_jobs::fit`), and `Ops::nx_jobs` lists every operation for `jobs` |
| `crates/rf-app/src/undo.rs` | `nx_records`, `nx_take`: the door reads the one undo list and takes one job's record out of it wherever it is, as `forget_organized` does |
