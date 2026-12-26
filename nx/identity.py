#!/usr/bin/env python3
"""Nitro Explorer: puts the fork's own identity on the working tree. Run again after every rebase.

    python nx/identity.py            apply every rule
    python nx/identity.py --check    count only, write nothing
    python identity.py --root DIR    work on DIR instead of this repo (nx/sync.py runs the newest copy this way)

Each rule names files (fnmatch globs on the repo-relative path; `*` also crosses folders), an old text (exact, or a regex),
a new text and the expected number of matches ("3" exact, "3+" at least 3). All rules are counted first, in order, on
an in-memory copy; files are written only when every count holds. Otherwise nothing is written, every rule is listed
with expected and actual counts, and the exit code is 1. A rule whose old text is gone and whose new text is present is
"already applied", so a second run changes nothing and exits 0. Files are read and written as bytes: only the replaced
text changes, CRLF and LF lines both stay as they are.

A `code` rule works on Rust code only: it skips lines that start a comment, lines with a translated text (t!, T!, tx(,
td(, t_tip(: the i18n hook shows those) and include_str!/include_bytes! lines, and ignores a trailing `// comment`.
"""
import fnmatch
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SKIP_DIRS = {".git", "target", "node_modules", "vendor", "nx"}

SKIP_LINE = re.compile(rb"^\s*//|\bt!\(|\bT!\(|\b(?:tx|td|t_tip)\(|include_str!|include_bytes!")
TRAILING_COMMENT = re.compile(rb"\s//")

# What the generic rules leave alone: sample data of other crates, the translation tables and the i18n hook itself, and
# dock/parts.rs, whose only such lines are tests of translated text (a test build keeps upstream's texts: i18n.rs nx_named).
# (upstream 19697ff4 moved the lookup and its hook into a crate of their own, rf-i18n; the English table stays in rf-app)
GENERIC_EXCLUDE = ("crates/rf-core/*", "crates/rf-mac/*", "crates/rf-i18n/src/lib.rs", "crates/rf-app/src/i18n_en.rs",
                   "crates/rf-app/src/dock/parts.rs",
                   # (Quick Jump, upstream 1.2: the name stands only in its tests' sample paths and in comments)
                   "crates/rf-app/src/quick_jump.rs")


class Rule:
    def __init__(self, name, globs, old, new, count, regex=False, code=False, exclude=()):
        self.name, self.globs, self.new, self.code, self.exclude = name, [globs] if isinstance(globs, str) else list(globs), new, code, tuple(exclude)
        self.minimum = str(count).endswith("+")
        self.expected = int(str(count).rstrip("+"))
        if not regex and old in new:
            raise ValueError(f"rule {name!r}: the new text contains the old one, a second run would apply it again")
        # MULTILINE: a code rule first searches the whole file, where ^ and $ must still mean a line's start and end.
        self.pattern = re.compile(old.encode(), re.MULTILINE) if regex else re.compile(re.escape(old.encode()))
        self.replacement = new.encode()

    def sub(self, data):
        """(new bytes, number of matches)."""
        if not self.code:
            return self.pattern.subn(lambda m: self.replacement, data)
        if not self.pattern.search(data):
            return data, 0
        lines, total = data.split(b"\n"), 0
        for i, line in enumerate(lines):
            if not self.pattern.search(line) or SKIP_LINE.search(line):
                continue
            cut = TRAILING_COMMENT.search(line)
            head, tail = (line[: cut.start()], line[cut.start():]) if cut else (line, b"")
            head, n = self.pattern.subn(lambda m: self.replacement, head)
            if n:
                lines[i], total = head + tail, total + n
        return b"\n".join(lines), total

    def holds(self, actual):
        return actual >= self.expected if self.minimum else actual == self.expected

    def wanted(self):
        return f"{self.expected}{'+' if self.minimum else ''}"


def code(name, old, new, count, globs="crates/*.rs", regex=False, exclude=GENERIC_EXCLUDE):
    return Rule(name, globs, old, new, count, regex=regex, code=True, exclude=exclude)


def text(name, globs, old, new, count):
    return Rule(name, globs, old, new, count)


def list_files(root):
    found = []
    for folder, dirs, names in os.walk(root):
        dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
        found += [os.path.relpath(os.path.join(folder, n), root).replace(os.sep, "/") for n in names]
    return sorted(found)


def evaluate(root, rules):
    """Runs every rule in order on in-memory copies. Returns (report rows, changed files {path: bytes}, all counts hold)."""
    files, content, changed, rows, ok = list_files(root), {}, {}, [], True
    for rule in rules:
        total, hit, present = 0, {}, False
        for rel in files:
            if not any(fnmatch.fnmatch(rel, g) for g in rule.globs) or any(fnmatch.fnmatch(rel, x) for x in rule.exclude):
                continue
            if rel not in content:
                with open(os.path.join(root, rel), "rb") as f:
                    content[rel] = f.read()
            data, n = rule.sub(content[rel])
            total += n
            present = present or rule.replacement in content[rel]
            if n:
                hit[rel] = data
        if rule.holds(total) and (total or rule.expected == 0):
            status = "apply" if total else "applied"
            for rel, data in hit.items():
                content[rel] = changed[rel] = data
        elif total == 0 and present:
            status = "applied"
        else:
            status, ok = "MISMATCH", False
        rows.append((status, rule.name, rule.wanted(), total, len(hit)))
    return rows, changed, ok


def run(root, rules, check=False, out=sys.stdout):
    rows, changed, ok = evaluate(root, rules)
    for status, name, wanted, total, nfiles in rows:
        print(f"{status:9} | {name} | expected {wanted} | actual {total} | files {nfiles}", file=out)
    if not ok:
        print("some count does not hold: nothing was written", file=out)
        return 1
    if not check:
        for rel, data in changed.items():
            with open(os.path.join(root, rel), "wb") as f:
                f.write(data)
    print(f"{len(rows)} rules, {len(changed)} files {'would change' if check else 'changed'}", file=out)
    return 0


# ---- the rules -------------------------------------------------------------------------------------------------------
# Names (Joi, 4 Dec 2026): program nitro-explorer, display name "Nitro Explorer", env prefix NITRO_EXPLORER_.
RS = "crates/*.rs"
DLG = "crates/rf-dialog/Cargo.toml"
APP_TOML = "crates/rf-app/Cargo.toml"
LAUNCHER_TOML = "crates/rf-launcher/Cargo.toml"
LAUNCHER_BUILD = "crates/rf-launcher/build.rs"
RULES = [
    # --- program, companions, resources
    text("bin name: rf-app", APP_TOML, 'name = "rustyfiles"', 'name = "nitro-explorer"', 1),
    # (since upstream e72bac69's sync DirectLook runs inside the exe (`--directlook`); directlook.exe is rf-launcher's small stub)
    text("bin name: directlook", LAUNCHER_TOML, 'name = "directlook"', 'name = "nitro-explorer-directlook"', 1),
    # (rf-launcher's build.rs names its bins for their resources, and "name with a dash" renames them there: the bins follow)
    text("bin name: launcher", LAUNCHER_TOML, 'name = "rustyfiles-launcher"', 'name = "nitro-explorer-launcher"', 1),
    text("bin name: Store launcher", LAUNCHER_TOML, 'name = "rustyfiles-open"', 'name = "nitro-explorer-open"', 1),
    text("bin name: admin helper", "crates/rf-elevate/Cargo.toml", 'name = "rustyfiles-elevated"', 'name = "nitro-explorer-elevated"', 1),
    text("bin name: shellguard", "crates/rf-shellguard/Cargo.toml", 'name = "rustyfiles-shellguard"', 'name = "nitro-explorer-shellguard"', 1),
    text("lib name: dialog DLL", DLG, 'name = "rustyfiles_dialog"', 'name = "nitro_explorer_dialog"', 1),
    code("dialog crate path and DLL file", "rustyfiles_dialog", "nitro_explorer_dialog", "8+"),
    text("build.rs: resource of the exe", "crates/rf-app/build.rs", '("rustyfiles.rc", "rustyfiles")', '("rustyfiles.rc", "nitro-explorer")', 1),
    text("build.rs: resource of directlook", LAUNCHER_BUILD, 'compile_for(&dl_path, ["directlook"]', 'compile_for(&dl_path, ["nitro-explorer-directlook"]', 1),
    text("build.rs: linker options of the exe", "crates/rf-app/build.rs", "rustc-link-arg-bin=rustyfiles=", "rustc-link-arg-bin=nitro-explorer=", 3),
    text("icon: file copied into the resource", "crates/rf-app/build.rs", 'dir.join("assets/rustyfiles.ico")', 'dir.join("../../nx/assets/icon.ico")', 1),
    text("icon: rebuild when it changes", "crates/rf-app/build.rs", "cargo:rerun-if-changed=assets/rustyfiles.ico", "cargo:rerun-if-changed=../../nx/assets/icon.ico", 1),
    text("rc: exe description", "crates/rf-app/rustyfiles.rc", 'VALUE "FileDescription", "rustyfiles"', 'VALUE "FileDescription", "Nitro Explorer"', 1),
    text("rc: product name", "crates/rf-app/*.rc", 'VALUE "ProductName", "rustyfiles"', 'VALUE "ProductName", "Nitro Explorer"', 1),
    text("rc: exe file name", "crates/rf-app/rustyfiles.rc", 'VALUE "OriginalFilename", "rustyfiles.exe"', 'VALUE "OriginalFilename", "nitro-explorer.exe"', 1),
    text("rc: exe internal name", "crates/rf-app/rustyfiles.rc", 'VALUE "InternalName", "rustyfiles"', 'VALUE "InternalName", "nitro-explorer"', 1),
    # (the stub's resource is written by rf-launcher's build.rs and has no InternalName)
    text("rc: directlook file name", LAUNCHER_BUILD, r'\"OriginalFilename\", \"directlook.exe\"', r'\"OriginalFilename\", \"nitro-explorer-directlook.exe\"', 1),
    code("directlook.exe file name", '"directlook.exe"', '"nitro-explorer-directlook.exe"', "2+"),
    # (since upstream 8709937d the name is put together with the platform's ending, for its Linux build)
    code("directlook file name without its ending", 'format!("directlook{}"', 'format!("nitro-explorer-directlook{}"', 1, globs="crates/rf-app/src/look/ipc.rs"),
    code("directlook single-instance name", 'pub const APP: &str = "directlook";', 'pub const APP: &str = "nitro-explorer-directlook";', 1, globs="crates/rf-app/src/look/ipc.rs"),
    code("directlook start-with-Windows value", r'(?<=_with_windows_as\()"DirectLook"', '"nitro-explorer-directlook"', "4+", regex=True),
    # --- environment variables
    code("env prefix", "RUSTYFILES_", "NITRO_EXPLORER_", "100+"),
    # a test's misspelt variable: the typo rule looks for names like ours (NITRO_EXPLORER_DESKTOP...), case ignored
    code("env typo in the desktop guard test", '"rustyfiles_desktop_folder"', '"nitro_explorer_desktop_folder"', 1,
         globs="crates/rf-app/src/shell/cover.rs"),
    # --- display text that bypasses the i18n lookup (the lookup's own hook handles the rest)
    code("display: tray tooltip", 'tooltip: "rustyfiles"', 'tooltip: "Nitro Explorer"', 1),
    code("display: speed test label", 'AppKind::Rustyfiles => "rustyfiles"', 'AppKind::Rustyfiles => "Nitro Explorer"', 1, globs="crates/rf-app/src/bench_view.rs"),
    code("display: speed test chip", '"bench-app-rf", "rustyfiles"', '"bench-app-rf", "Nitro Explorer"', 1),
    code("display: About card title", r'"rustyfiles",(?=\r?$)', '"Nitro Explorer",', 1, globs="crates/rf-app/src/settings_view.rs", regex=True),
    text("display: About copy version", "crates/rf-app/src/settings_view.rs", 'format!("rustyfiles {ver}")', 'format!("Nitro Explorer {ver}")', 1),
    # (upstream 1.3.4: the title is built in one place, window_title_for, and its test reads it back in 5 lines)
    code("display: window title", ' - rustyfiles"', ' - Nitro Explorer"', 6, globs="crates/rf-app/src/workspace.rs"),
    code("display: hyperdownload's card for the browsers", "the download manager of rustyfiles", "the download manager of Nitro Explorer", 1, globs="crates/rf-app/src/hyperdownload.rs"),
    code("display: bar preview title", '"rustyfiles bar (preview)"', '"Nitro Explorer bar (preview)"', 1),
    code("display: notification title", 'ensure_icon(hwnd, "rustyfiles")', 'ensure_icon(hwnd, "Nitro Explorer")', 1),
    code("display: relaunch name", 'PROPVARIANT::from("rustyfiles")', 'PROPVARIANT::from("Nitro Explorer")', 1),
    code("display: shell window name", 'BSTR::from("rustyfiles")', 'BSTR::from("Nitro Explorer")', 1),
    code("display: default apps name", 'set_string("ApplicationName", "rustyfiles")', 'set_string("ApplicationName", "Nitro Explorer")', 2),
    code("display: default apps company", 'set_string("ApplicationCompany", "rustyfiles")', 'set_string("ApplicationCompany", "Nitro Explorer")', 1),
    code("display: shellguard message title", 'pub const TITLE: &str = "rustyfiles";', 'pub const TITLE: &str = "Nitro Explorer";', 1),
    code("display: shellguard message (en)", '"rustyfiles could not remove', '"Nitro Explorer could not remove', 1),
    code("display: shellguard message (tr)", '"rustyfiles Kabuk', '"Nitro Explorer Kabuk', 1),
    code("display: state api errors", r'\"error\":\"rustyfiles ', r'\"error\":\"Nitro Explorer ', 3),
    code("display: sign-in task description", "Starts rustyfiles when", "Starts Nitro Explorer when", 1),
    code("display: dialog DLL description", 'version_resource("rustyfiles Open and Save dialogs"', 'version_resource("Nitro Explorer Open and Save dialogs"', 1),
    code("display: shellguard description", 'version_resource("rustyfiles shell guard"', 'version_resource("Nitro Explorer shell guard"', 1),
    # (the launcher since upstream 49f2f907: rf-launcher, the release's root exe in place of Velopack's stub)
    code("display: DLL, guard, helper, launcher and directlook stub product name", r'\"ProductName\", \"rustyfiles\"', r'\"ProductName\", \"Nitro Explorer\"', 5),
    code("display: launcher description", r'\"FileDescription\", \"rustyfiles launcher\"', r'\"FileDescription\", \"Nitro Explorer launcher\"', 1),
    code("display: helper description", 'version_resource("rustyfiles helper for', 'version_resource("Nitro Explorer helper for', 1),
    code("display: helper task description", "<Description>rustyfiles:", "<Description>Nitro Explorer:", 1),
    # (since upstream e72bac69's sync the helper's USB prompts carry the same titles: 4 each)
    code("display: helper file description (en)", '"rustyfiles administrator helper"', '"Nitro Explorer administrator helper"', 4, globs="crates/rf-elevate/src/win.rs"),
    code("display: helper file description (tr)", '"rustyfiles yönetici yardımcısı"', '"Nitro Explorer yönetici yardımcısı"', 4, globs="crates/rf-elevate/src/win.rs"),
    # (upstream c9b1d6f6: the helper's dialogs speak Russian on a Russian Windows; 3e65efcb: HyperSearch's badge has a tooltip)
    code("display: helper file description (ru)", '"rustyfiles — помощник администратора"', '"Nitro Explorer — помощник администратора"', 4, globs="crates/rf-elevate/src/win.rs"),
    code("display: HyperSearch badge tooltip", '"rustyfiles HyperSearch"', '"Nitro Explorer HyperSearch"', 1, globs="crates/rf-app/src/quick_search.rs"),
    code("display: converter's usage line", "usage: rustyfiles convert", "usage: nitro-explorer convert", 1),
    code("display: converter's workbook error", "not a workbook rustyfiles can read", "not a workbook Nitro Explorer can read", 1),
    code("display: PDF producer", "/Producer (rustyfiles) /Creator (rustyfiles)", "/Producer (Nitro Explorer) /Creator (Nitro Explorer)", 2),
    code("display: sign-in task text", "in rustyfiles (Start with Windows)", "in Nitro Explorer (Start with Windows)", 1),
    # --- file names, pipes, locks, events, classes, registry
    code("program file name", "rustyfiles.exe", "nitro-explorer.exe", "20+"),
    # the installed copy's id, and since upstream 2fc82c26 the portable copy's ("velopack.rustyfiles.portable"); since
    # upstream 1e174627 the dock's test reads "its own" id back from process bytes (rf-win dock/identity.rs): renamed in
    # both of its lines, it stays true and names the id our installed copy really has
    code("AppUserModelID", "velopack.rustyfiles", "velopack.nitro-explorer", 4),
    code("shell guard file name, any case", r"(?i)rustyfiles-shellguard\.exe", "nitro-explorer-shellguard.exe", "4+", regex=True),
    code("git stash message", '"-m", "rustyfiles checkout"', '"-m", "nitro-explorer checkout"', 3),
    code("speed test env", "RF_BENCH_RUSTYFILES", "RF_BENCH_NITRO_EXPLORER", 2),
    code("GPUI action namespace", r"(?<=^    )rustyfiles(?=,\r?$)", "nitro_explorer", 1, globs="crates/rf-app/src/actions.rs", regex=True),
    code("GPUI action namespace (desktop)", "actions!(rustyfiles_desktop,", "actions!(nitro_explorer_desktop,", 1),
    # (upstream 1.3.4: the key editor's test names one of the desktop's actions; DirectLook's window says whose it is)
    code("action names (desktop)", '"rustyfiles_desktop::', '"nitro_explorer_desktop::', 1, globs="crates/rf-app/src/actions.rs"),
    code("directlook's window id", '"com.rustyfiles.directlook"', '"com.nitro-explorer.directlook"', 1, globs="crates/rf-app/src/look/mod.rs"),
    code("action names and log targets", "rustyfiles::", "nitro_explorer::", "8+"),
    code("name with a dash", "rustyfiles-", "nitro-explorer-", "60+"),
    code("admin helper task name", '"rustyfiles helper ', '"nitro-explorer helper ', 2),
    code("sign-in task name", "rustyfiles start (", "nitro-explorer start (", 3),
    code("window class (lower case)", 'w!("rustyfiles', 'w!("nitro-explorer', "10+"),
    code("window class (Pascal case)", 'w!("Rustyfiles', 'w!("NitroExplorer', "5+"),
    # (not in the command palette: its only such paths are a test's sample visits, searched for by typing "rusty")
    code("folder under a path", r"(?i)\\rustyfiles(?![\w.-])", r"\nitro-explorer", "10+", regex=True,
         exclude=GENERIC_EXCLUDE + ("crates/rf-app/src/command_palette.rs",)),
    # a raw path that starts with the install folder: r"rustyfiles\current\rustyfiles.exe" (upstream 2fc82c26, lib.rs); since
    # upstream cae4d269 also the Store launcher's (rf-launcher/src/open.rs: the same check and its own store folder)
    code("install folder at a raw path's start", r'(?<=r")rustyfiles(?=\\)', "nitro-explorer", 3, regex=True),
    code("shortcut file", "rustyfiles.lnk", "nitro-explorer.lnk", "3+"),
    text("folder under a path (forward slashes)", "crates/rf-win/src/ownfolder.rs", "Local/rustyfiles/", "Local/nitro-explorer/", 1),
    code("log file", "rustyfiles.log", "nitro-explorer.log", 2),
    code("archive ProgID", '"rustyfiles.Archive"', '"nitro-explorer.Archive"', 1),
    code("pairing: mDNS service", "_rustyfiles._udp.local.", "_nitro-explorer._udp.local.", 1),
    code("pairing: key label", 'b"rustyfiles nearby pairing"', 'b"nitro-explorer nearby pairing"', 1),
    code("internal location tags", r'"rustyfiles:downloads"', '"nitro-explorer:downloads"', 1, globs="crates/rf-app/src/workspace.rs"),
    code("internal location tags (core)", r'"rustyfiles:downloads"', '"nitro-explorer:downloads"', 1, globs="crates/rf-core/src/history.rs", exclude=()),
    # (upstream e72bac69's sync: Settings is a place of its own, with the same pair of lines as Downloads)
    code("internal location tags: settings", r'"rustyfiles:settings"', '"nitro-explorer:settings"', 1, globs="crates/rf-app/src/workspace.rs"),
    code("internal location tags: settings (core)", r'"rustyfiles:settings"', '"nitro-explorer:settings"', 1, globs="crates/rf-core/src/history.rs", exclude=()),
    # (DirectLook runs inside the exe since upstream e72bac69's sync: the program it starts is ours)
    code("directlook's program", 'format!("rustyfiles{}", std::env::consts::EXE_SUFFIX)', 'format!("nitro-explorer{}", std::env::consts::EXE_SUFFIX)', 1, globs="crates/rf-app/src/look/ipc.rs"),
    code("display: What's new card version", 'format!("rustyfiles {}", release.version)', 'format!("Nitro Explorer {}", release.version)', 1, globs="crates/rf-app/src/whats_new.rs"),
    code("exact name (folders, keys, groups)", '"rustyfiles"', '"nitro-explorer"', "20+", exclude=GENERIC_EXCLUDE + ("crates/rf-app/src/hyperdownload.rs",
         # (who made an add-on is data from addons.json, and its badge is upstream's credit: both stay theirs)
         "crates/rf-app/src/addons.rs", "crates/rf-app/src/addons_page.rs")),
    # --- updates and add-ons
    Rule("updates: never ask upstream", "crates/rf-app/src/installer.rs", r"fn manager\(\) -> Option<UpdateManager> \{(?! if true)", "fn manager() -> Option<UpdateManager> { if true { return None; } /* nx: Nitro Explorer never asks upstream for updates */", 1, regex=True),
    # (both lists are read from our own branch: the fork's `main` is never moved, its copy stays as old as the fork)
    text("add-ons: our list", "crates/rf-app/src/addons.rs", "https://raw.githubusercontent.com/gelenmedya/rustyfiles/main/addons.json", "https://raw.githubusercontent.com/joeyxd/rustyfiles/refs/heads/nitro/main/addons.json", 1),
    text("themes market: our list", "crates/rf-app/src/themes_market.rs", 'MANIFEST_URL: &str = "https://raw.githubusercontent.com/gelenmedya/rustyfiles/main/themes.json"', 'MANIFEST_URL: &str = "https://raw.githubusercontent.com/joeyxd/rustyfiles/refs/heads/nitro/main/themes.json"', 1),
]


def main(argv=None, rules=None, root=ROOT):
    args = sys.argv[1:] if argv is None else list(argv)
    if len(args) >= 2 and args[-2] == "--root":
        root, args = args[-1], args[:-2]
    if args not in ([], ["--check"]):
        print(__doc__)
        return 2
    return run(root, RULES if rules is None else rules, check=args == ["--check"])


if __name__ == "__main__":
    sys.exit(main())
