"""Run only inside Instabox. Read Git objects without checking out or running project files."""
import base64
import hashlib
import heapq
import json
import os
from pathlib import Path
import re
import resource
import shutil
import subprocess
import sys
import tempfile

GIT = ["git", "-c", "core.hooksPath=/dev/null", "-c", "protocol.allow=never",
       "-c", "protocol.https.allow=always", "-c", "http.followRedirects=false",
       "-c", "credential.helper=", "-c", "gc.auto=0"]
ENV = dict(PATH="/usr/bin:/bin", HOME="/nonexistent", GIT_CONFIG_NOSYSTEM="1",
           GIT_TERMINAL_PROMPT="0", GIT_NO_REPLACE_OBJECTS="1")


def git(cwd, *args):
    return subprocess.check_output(GIT + list(args), cwd=cwd, env=ENV,
                                   stderr=subprocess.DEVNULL, timeout=45)


def checkout(root, name, pinned):
    if not re.fullmatch(r"[\w-][\w.-]{0,38}/[\w-][\w.-]{0,99}", name, re.ASCII):
        raise ValueError("bad repo")
    if pinned and not re.fullmatch("[a-f0-9]{40}", pinned):
        raise ValueError("bad revision")
    url = f"https://github.com/{name}.git"
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    if root.is_symlink():
        raise ValueError("unsafe cache")
    dest = root / hashlib.sha256(name.lower().encode()).hexdigest()
    # Evict only caches created by this reader. Keep at most three repositories.
    others = [p for p in root.iterdir() if p != dest and not p.is_symlink()
              and re.fullmatch("[a-f0-9]{64}", p.name) and (p / "breezy-cache").is_file()]
    for old in sorted(others, key=lambda p: p.stat().st_mtime, reverse=True)[2:]:
        shutil.rmtree(old)
    if shutil.disk_usage(root).free < 768 * 1024**2:
        raise RuntimeError("low disk")
    reused = dest.exists()
    if reused and not dest.is_symlink() and (dest / "breezy-cache").is_file():
        if sum(f.stat().st_size for f in (dest / "objects").rglob("*") if f.is_file()) > 512 * 1024**2:
            shutil.rmtree(dest)
            reused = False
    if reused:
        if dest.is_symlink() or not (dest / "breezy-cache").is_file():
            raise ValueError("unexpected directory")
        # Recheck anonymous access even when the revision is already local.
        head = git(root, "ls-remote", "--exit-code", url, "HEAD").split()[0].decode()
        rev = pinned or head
        if not re.fullmatch("[a-f0-9]{40}", rev):
            raise ValueError("bad head")
        try:
            git(dest, "cat-file", "-e", rev + "^{commit}")
        except subprocess.CalledProcessError:
            git(dest, "fetch", "--no-tags", "--depth=1", url, rev)
    else:
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            git(root, "clone", "--bare", "--no-tags", "--depth=1", "--single-branch", url, tmp)
            Path(tmp, "breezy-cache").touch()
            os.rename(tmp, dest)
        rev = git(dest, "rev-parse", "HEAD").decode().strip()
        if pinned and rev != pinned:
            git(dest, "fetch", "--no-tags", "--depth=1", url, pinned)
            rev = pinned
    os.utime(dest)
    return dest, rev, reused


def scan(repo, rev, terms, offset):
    entries = git(repo, "ls-tree", "-rlz", rev).split(b"\0")
    if len(entries) > 100001:
        raise ValueError("large tree")
    # Search the entire eligible tree, then rank the evidence, not the files to scan.
    candidates = []
    for entry in entries:
        if not entry:
            continue
        meta, raw = entry.split(b"\t", 1)
        mode, kind, oid, size = meta.split()
        path = raw.decode("utf8", "replace")
        if (mode not in (b"100644", b"100755") or int(size) > 2_000_000
                or len(path) > 250 or not re.fullmatch(r"[\w-][\w.-]*(?:/[\w-][\w.-]*)*", path, re.ASCII)
                or re.search(r"credential|secret|id_rsa|id_ed25519|\.pem|\.p12|\.key", path, re.I)):
            continue
        candidates.append((path, oid))
    terms = [t.lower() for t in terms if t]
    paths, hits, names = [], [], []
    count = scanned = total = 0
    with subprocess.Popen(GIT + ["cat-file", "--batch"], cwd=repo, env=ENV,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        for path, oid in candidates:
            proc.stdin.write(oid + b"\n")
            proc.stdin.flush()
            header = proc.stdout.readline().split()
            if header[:2] != [oid, b"blob"]:
                raise ValueError("invalid object")
            buf = proc.stdout.read(int(header[2]))
            proc.stdout.read(1)
            total += len(buf)
            if total > 160 * 1024**2:
                break
            if b"\0" in buf:
                continue
            scanned += 1
            p = path.lower()
            score = sum(t in p or ("_" in t and t.replace("_", "/") in p) for t in terms)
            if score:
                names.append((-score, len(path), path))
            priority = 2 if p in ("readme.md", "package.json", "cargo.toml", "pyproject.toml") else 0
            best = 0
            for n, line in enumerate(buf.decode("utf8", "replace").splitlines(), 1):
                low = line.lower()
                matches = sum(1 + int("_" in t) for t in terms if t in low)
                if not matches:
                    continue
                count += 1
                best = max(best, matches)
                # Bounded memory even for common names. Preserve complete normal lines.
                rank = matches * 10 + score + int(len(line) <= 240)
                item = (rank, -n, path, line[:500])
                if len(hits) < offset + 36:
                    heapq.heappush(hits, item)
                else:
                    heapq.heappushpop(hits, item)
            paths.append((-(score * 4 + best + priority), len(path), path))
        proc.stdin.close()
    rows = []
    for _, n, path, line in sorted(hits, reverse=True)[offset:]:
        rows.append([path, -n, line])
    # Include the surrounding implementation for the strongest matches in the
    # same VM run, so the model can answer without another search or file call.
    nearby = []
    emitted = set()
    for path, line_no, _ in rows[:4]:
        lines = git(repo, "show", "--no-textconv", f"{rev}:{path}").decode("utf8", "replace").splitlines()
        for n in range(max(1, line_no - 4), min(len(lines), line_no + 5) + 1):
            if n != line_no and (path, n) not in emitted and len(lines[n - 1]) <= 500:
                nearby.append([path, n, lines[n - 1]])
                emitted.add((path, n))
    return dict(revision=rev, tracked=len(entries)-1, searched=scanned, matches=count, context=nearby,
                paths=[p for _, _, p in sorted(paths)[:60]],
                path_matches=[p for _, _, p in sorted(names)[:12]], rows=rows)


if __name__ == "__main__":
    os.umask(0o077)
    resource.setrlimit(resource.RLIMIT_FSIZE, (256 * 1024**2,) * 2)
    resource.setrlimit(resource.RLIMIT_AS, (640 * 1024**2,) * 2)
    name, pin, terms, offset = json.loads(base64.b64decode(sys.argv[1]))
    root = Path.home() / ".cache" / "breezy-public-v1"
    repo, rev, reused = checkout(root, name, pin)
    result = scan(repo, rev, terms, offset)
    result["reused"] = reused
    # Fit one structured CLI response. Further matches can be paged by offset.
    while True:
        data = json.dumps(result, separators=(",", ":"))
        if len(data) <= 22000:
            print(data)
            break
        if len(result["rows"])>6:
            result["rows"].pop()
        elif result["context"]:
            result["context"].pop()
        elif result["paths"]:
            result["paths"].pop()
        else:
            result["rows"].pop()
