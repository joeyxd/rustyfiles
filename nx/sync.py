#!/usr/bin/env python3
"""Nitro Explorer: brings the fork up to upstream. Every session starts here (Joi's rule, 4 Dec 2026).

    python nx/sync.py          fetch upstream, move `upstream`, replay our commits on it
    python nx/sync.py --to v1.3.4   the same, but only up to that release instead of the newest commit (may go with --dry)
    python nx/sync.py --dry    fetch and say what would be replayed; change nothing else
    python nx/sync.py --again  replay and regenerate even when upstream has not moved (after an identity rule fix)

Our commits are replayed in order on top of the new upstream. A commit made by nx/identity.py (its subject starts with
"nx: identity (generated") is not replayed: identity.py runs again at that point and its result is committed with the
same message and author, so a renamed line never becomes a conflict. It is the newest identity.py, the one at the tip
of `nitro/main`, that runs: a rule fixed in a later commit already counts. Any other commit is cherry-picked.

At the first conflict nothing is resolved: the cherry-pick is aborted, `nitro/main` stays where it was, the files are
listed, and the exit code is 1. That is the moment to ask Joi. A cherry-pick git refuses with no conflicting file (an
untracked file in the way, say) is reported as a refusal, not a conflict: that one is ours to fix. `nitro/main` moves only when every commit is replayed;
its old position is kept as refs/nx/before-sync/<time> so a sync can be undone.
"""
import datetime
import os
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
GENERATED = "nx: identity (generated"


def git(root, *args, check=True):
    p = subprocess.run(["git", *args], cwd=root, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if check and p.returncode:
        raise RuntimeError(f"git {' '.join(args)} failed:\n{p.stdout}{p.stderr}")
    return p


def out(root, *args):
    return git(root, *args).stdout.strip()


def busy(root):
    gitdir = out(root, "rev-parse", "--absolute-git-dir")
    return [n for n in ("rebase-merge", "rebase-apply", "CHERRY_PICK_HEAD", "MERGE_HEAD") if os.path.exists(os.path.join(gitdir, n))]


def sync(root=ROOT, remote="upstream", branch="main", ours="nitro/main", dry=False, identity=None, say=print, again=False, to=None):
    """0 synced or up to date, 1 stopped at a conflict or a failed identity run, 2 refused to start."""
    if identity is not None:
        return _sync(root, remote, branch, ours, dry, identity, say, again, to)
    with tempfile.TemporaryDirectory(prefix="nx-identity-") as tmp:
        script = os.path.join(tmp, "identity.py")
        blob = subprocess.run(["git", "show", f"{ours}:nx/identity.py"], cwd=root, capture_output=True)
        if blob.returncode:
            say(f"refused: {ours} has no nx/identity.py")
            return 2
        with open(script, "wb") as f:
            f.write(blob.stdout)
        return _sync(root, remote, branch, ours, dry, [sys.executable, script, "--root", root], say, again, to)


def _sync(root, remote, branch, ours, dry, identity, say, again=False, to=None):
    if out(root, "rev-parse", "--abbrev-ref", "HEAD") != ours:
        say(f"refused: check out {ours} first")
        return 2
    if out(root, "status", "--porcelain", "--untracked-files=no") or busy(root):
        say(f"refused: the working tree has changes or an operation in progress {busy(root)}")
        return 2

    old_head = out(root, "rev-parse", ours)
    base = out(root, "merge-base", ours, f"refs/heads/{remote}")
    git(root, "fetch", remote)
    new = out(root, "rev-parse", f"refs/remotes/{remote}/{branch}")
    if to:
        tag = git(root, "rev-parse", "--verify", "--quiet", f"refs/tags/{to}^{{commit}}", check=False).stdout.strip()
        if not tag or git(root, "merge-base", "--is-ancestor", tag, new, check=False).returncode:
            say(f"refused: {to} is not a release of {remote}/{branch}")
            return 2
        if git(root, "merge-base", "--is-ancestor", base, tag, check=False).returncode:
            say(f"refused: {to} is older than what we stand on ({base[:8]})")
            return 2
        new = tag
    if git(root, "rev-list", "--merges", f"{base}..{ours}").stdout.strip():
        say(f"refused: {ours} holds a merge commit since {base[:8]}; replay it by hand")
        return 2
    mine = [line.split(" ", 1) for line in out(root, "log", "--reverse", "--format=%H %s", f"{base}..{ours}").splitlines() if line]
    behind = int(out(root, "rev-list", "--count", f"{base}..{new}"))
    say(f"upstream {base[:8]} -> {new[:8]}: {behind} new commits; ours: {len(mine)}")
    for sha, subject in mine:
        say(f"  {'regenerate' if subject.startswith(GENERATED) else 'replay':10} {sha[:8]} {subject}")
    if behind == 0 and not again:
        say("up to date")
        return 0
    if dry:
        return 0

    git(root, "branch", "-f", remote, new)
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    git(root, "update-ref", f"refs/nx/before-sync/{stamp}", old_head)
    git(root, "switch", "--quiet", "--detach", new)

    def back(why):
        say(why)
        git(root, "switch", "--quiet", "--force", ours)
        say(f"{ours} is unchanged at {old_head[:8]}; `{remote}` is at {new[:8]}")
        return 1

    try:
        return replay(root, mine, identity, ours, old_head, stamp, back, say)
    except Exception as e:  # leave nobody on a detached HEAD
        git(root, "cherry-pick", "--abort", check=False)
        return back(f"STOP: {e}")


def replay(root, mine, identity, ours, old_head, stamp, back, say):
    for sha, subject in mine:
        if subject.startswith(GENERATED):
            run = subprocess.run(identity, cwd=root, capture_output=True, text=True, encoding="utf-8", errors="replace")
            if run.returncode:
                mismatches = [line for line in run.stdout.splitlines() if line.startswith("MISMATCH")]
                return back(f"STOP: identity.py failed on the new upstream ({len(mismatches)} rules off):\n"
                            + "\n".join(mismatches or [run.stdout + run.stderr]))
            git(root, "add", "--update")
            git(root, "commit", "--quiet", "--allow-empty", "--reuse-message", sha)
            continue
        pick = git(root, "cherry-pick", "--allow-empty", sha, check=False)
        if pick.returncode:
            files = out(root, "diff", "--name-only", "--diff-filter=U").splitlines()
            git(root, "cherry-pick", "--abort", check=False)
            if not files:
                return back(f"STOP: git refused to replay {sha[:8]} {subject} (not a conflict, ours to fix):\n"
                            + (pick.stderr.strip() or pick.stdout.strip()))
            return back(f"CONFLICT replaying {sha[:8]} {subject}\n  in: {', '.join(files)}\n"
                        "Nothing was resolved. Ask Joi.")

    git(root, "branch", "-f", ours, "HEAD")
    git(root, "switch", "--quiet", ours)
    say(f"synced: {ours} {old_head[:8]} -> {out(root, 'rev-parse', '--short=8', ours)} "
        f"(undo: git reset --hard refs/nx/before-sync/{stamp})")
    return 0


def main(argv=None):
    args = sys.argv[1:] if argv is None else argv
    to = None
    if "--to" in args[:-1]:
        at = args.index("--to")
        to, args = args[at + 1], args[:at] + args[at + 2:]
    if args not in ([], ["--dry"], ["--again"]):
        print(__doc__)
        return 2
    try:
        return sync(dry=args == ["--dry"], again=args == ["--again"], to=to)
    except RuntimeError as e:
        print(e)
        return 1


if __name__ == "__main__":
    sys.exit(main())
