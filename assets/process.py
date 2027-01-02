"""Run one bounded command in the owner's VM, or inspect its durable handle."""
import base64, json, os, pathlib, signal, stat, subprocess, sys, time

request = json.loads(base64.b64decode(sys.argv[1]))
base = pathlib.Path.home().resolve()
work = base / request["folder"]
work.mkdir(mode=0o700, parents=True, exist_ok=True)
if work.resolve() != work or not work.is_relative_to(base / "breezy-work"):
    raise ValueError("invalid workspace")
os.chdir(work)
op = request["op"]
if op == "artifact":
    path = work / request["path"]
    if path.resolve() != path or not path.is_relative_to(work) or any(part.startswith(".") for part in path.relative_to(work).parts):
        raise ValueError("invalid artifact")
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as f:
        info = os.fstat(f.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or not 0 < info.st_size <= 640000:
            raise ValueError("invalid size or type")
        print(json.dumps({"data":base64.b64encode(f.read(640001)).decode()}))
    sys.exit()

root = base / ".breezy-processes"
root.mkdir(mode=0o700, exist_ok=True)
job = root / request["id"]
if job.resolve() != job or job.parent != root:
    raise ValueError("invalid process")
log, done, handle = job / "output", job / "exit", job / "pid"
def identity(pid):
    try:
        return pathlib.Path(f"/proc/{pid}/stat").read_text().rsplit(")",1)[1].split()[19]
    except (OSError, IndexError):
        return None
if op == "start":
    job.mkdir(mode=0o700)
    for old in list(root.iterdir())[:128]:
        if old.is_symlink() or not old.is_dir() or old.stat().st_mtime > time.time()-86400:
            continue
        for leaf in ("output","exit","pid"):
            (old / leaf).unlink(missing_ok=True)
        try:
            old.rmdir()
        except OSError:
            pass
    with log.open("xb") as out:
        proc = subprocess.Popen(["/bin/bash","-c",
            'ulimit -f 8192; timeout -k 3 300 /bin/bash -c "$1"; echo "$?" >"$2"',
            "breezy",request["command"],str(done)], stdin=subprocess.DEVNULL,
            stdout=out, stderr=out, close_fds=True, start_new_session=True)
    handle.write_text(json.dumps([proc.pid,identity(proc.pid)]))
    try:
        proc.wait(timeout=6)
    except subprocess.TimeoutExpired:
        pass
pid, started = json.loads(handle.read_text())
running = bool(started and identity(pid)==started and not done.exists())
if op == "stop" and running:
    # timeout creates a new process group. Signal only this session's children.
    for p in pathlib.Path("/proc").glob("[0-9]*"):
        try:
            if os.getsid(int(p.name))==pid:
                os.kill(int(p.name),signal.SIGKILL)
        except (OSError,ValueError):
            pass
    running=False
    done.write_text("137")
with log.open("rb") as f:
    f.seek(max(0,log.stat().st_size-3500))
    output=f.read(3500).decode(errors="replace")
print(json.dumps({"id":job.name,"running":running,"exit":done.read_text().strip()[:8] if done.exists() else None,"output":output}))
