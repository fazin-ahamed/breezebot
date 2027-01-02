"""Single-instance systemd timer, installed outside the application checkout."""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path
from policy import BEHAVIOR, FORMULAS, check, validate

ROOT=Path("/opt/breezy")
SRC=ROOT/"source"
LIVE=ROOT/"mastra/breezy.js"
BUN=ROOT/"mastra/bun"
BACKUP=ROOT/"last-good.js"
STATE=ROOT/"release-state.json"
REPO="fazin-ahamed/breezebot"
ENV={"PATH":"/usr/sbin:/usr/bin:/bin:/opt/breezy/mastra","HOME":"/root","GIT_TERMINAL_PROMPT":"0","LC_ALL":"C.UTF-8"}


def run(*cmd,timeout=90,**opts):
    return subprocess.run(cmd,env=ENV,check=True,timeout=timeout,stdout=subprocess.PIPE,text=True,**opts).stdout.strip()


def git(*args):
    return run("git","-C",SRC,*args)


def api(path,body=None):
    req=urllib.request.Request("https://api.github.com/repos/"+REPO+path,
        data=None if body is None else json.dumps(body).encode(),
        headers={"Authorization":"Bearer "+(os.environ.get("BREEZY_RELEASE_TOKEN") or os.environ["GITHUB_TOKEN"]),"User-Agent":"Breezy-Nest-release","Content-Type":"application/json"},
        method="GET" if body is None else "PUT")
    with urllib.request.urlopen(req,timeout=20) as res:
        return json.load(res)


def save(state,**fields):
    state.update(fields,updated=int(time.time()*1000))
    tmp=STATE.with_suffix(".tmp")
    tmp.write_text(json.dumps(state)+"\n")
    tmp.chmod(0o644)
    os.replace(tmp,STATE)
    print(state["status"],state["live"],flush=True)


def records():
    # The root service never opens the application user's database itself.
    script="""import sqlite3,json
db=sqlite3.connect('file:/var/lib/breezy/breezy.db?mode=ro',uri=True)
print(json.dumps({k:json.loads(v) for k,v in db.execute("SELECT key,value FROM kv WHERE key IN ('release:request','release:off','auto_fix:off','paused') AND length(value)<1024")}))"""
    return json.loads(run("runuser","-u","breezy","--","python3","-I","-c",script))


def requested():
    r=records()
    if any(r.get(k) for k in ("release:off","auto_fix:off","paused")):return None
    job=r.get("release:request")
    if not job or not 0<=time.time()*1000-job["at"]<=1800000:return None
    check(type(job["pr"]) is int and job["pr"]>0 and all(re.fullmatch("[a-f0-9]{40}",job[k]) for k in ("base","head","tree")),"invalid release request")
    return job


def check_pr(j):
    p=api("/pulls/"+str(j["pr"]))
    check(p["state"]=="open" and not p["draft"] and p["head"]["repo"]["full_name"]==REPO and
        p["head"]["ref"]=="breezy/self-fix-"+j["head"][:8] and p["head"]["sha"]==j["head"] and
        p["base"]["ref"]=="main" and p["base"]["sha"]==j["base"],"stale or ineligible PR")
    check(p.get("mergeable") is not False and p.get("mergeable_state") not in ("blocked","dirty","behind","unstable"),"GitHub checks not clear")


def validate_tree(j):
    base,head=j["base"],j["head"]
    check(git("rev-parse","HEAD")==base and git("show","-s","--format=%P",head)==base,"wrong parent")
    check(git("rev-parse",head+"^{tree}")==j["tree"],"tree mismatch")
    changes=git("diff","--no-renames","--name-status",base,head).splitlines()
    check(changes and set(changes)<={"M\t"+BEHAVIOR,"M\t"+FORMULAS},"owner review required")
    files={}
    for path in (BEHAVIOR,FORMULAS):
        check(git("ls-tree",head,"--",path).startswith("100644 blob "),"invalid file mode")
        check(int(git("cat-file","-s",head+":"+path))<10000,"file too large")
        files[path]=git("show",head+":"+path)
    validate(files)


def check_build(j):
    with tempfile.TemporaryDirectory(dir=ROOT,prefix="stage-") as tmp:
        stage=Path(tmp)
        stage.chmod(0o755)
        # Only an allowlisted tree rooted at our pinned checkout gets this far.
        run("git","-C",SRC,"archive","--output="+tmp+"/candidate.tar",j["head"])
        run("tar","-xf",stage/"candidate.tar","-C",stage,"--no-same-owner")
        (stage/"node_modules").symlink_to(ROOT/"build/node_modules")
        out=stage/"dist"
        out.mkdir()
        shutil.chown(out,"breezy-build")
        script="""set -eu
export PATH=/opt/breezy/mastra:/usr/bin:/bin HOME=/tmp
bun --no-env-file test >/dev/null
bun --no-env-file --smol scripts/quality.ts
bun --no-env-file run build
bun --no-env-file --smol dist/breezy.js --check-runtime"""
        run("systemd-run","--wait","--collect","--pipe","--quiet","-p","User=breezy-build",
            "-p","WorkingDirectory="+tmp,"-p","PrivateNetwork=yes","-p","PrivateTmp=yes","-p","ProtectHome=yes",
            "-p","NoNewPrivileges=yes","-p","ProtectSystem=strict","-p","ReadWritePaths="+str(out),
            "-p","MemoryMax=500M","-p","TasksMax=96","-p","RuntimeMaxSec=120",
            "/usr/bin/env","-i","BUN_JSC_useJIT=false","TOKIO_WORKER_THREADS=2","UV_THREADPOOL_SIZE=2",
            "BUN_JSC_numberOfGCMarkers=2","MASTRA_TELEMETRY_DISABLED=1","/bin/bash","-c",script,timeout=150)
        artifact=out/"breezy.js"
        check(artifact.is_file() and not artifact.is_symlink() and 100000<artifact.stat().st_size<16000000,"invalid bundle")
        copy(artifact,ROOT/"candidate.js")


def copy(src,dst):
    temp=dst.with_suffix(".next")
    shutil.copyfile(src,temp)
    temp.chmod(0o644)
    os.replace(temp,dst)


def health():
    try:
        with urllib.request.urlopen("http://127.0.0.1:8083/healthz",timeout=3) as r:
            return r.read(12)==b"ok" and run("systemctl","is-active","breezy")=="active"
    except Exception:
        return False


def degraded(state):
    if not health():return True
    if int(run("systemctl","show","breezy","-p","MemoryCurrent","--value"))>220*1048576:return True
    if int(run("systemctl","show","breezy","-p","NRestarts","--value"))>0:return True
    query="""import sqlite3,sys,json
db=sqlite3.connect('file:/var/lib/breezy/breezy.db?mode=ro',uri=True)
print(json.dumps(db.execute("select count(*),coalesce(sum(status in ('error','timeout')),0) from turns where at>=?",(int(sys.argv[1]),)).fetchone()))"""
    count,bad=json.loads(run("runuser","-u","breezy","--","python3","-I","-c",query,str(state["since"])))
    return bad>=3 and bad*4>=count


def rollback(state):
    copy(BACKUP,LIVE)
    git("checkout","-q","--detach",state["previous"])
    run("systemctl","restart","breezy")
    save(state,status="rolled back",live=state["previous"],hold=True)
    check(any(health() or time.sleep(1) for _ in range(20)),"rollback health failed")


def tick(state):
    if state.get("hold"):return
    if state["status"]=="switching":
        rollback(state)
        return
    if state["status"]=="monitoring":
        if degraded(state):rollback(state)
        elif time.time()*1000-state["since"]>15*60000:save(state,status="healthy")
        return
    j=requested()
    if not j or j["head"]==state.get("processed"):return
    check(j["base"]==state["live"],"base is not deployed")
    if state.get("attempt")!=j["head"]:
        save(state,attempt=j["head"],tries=0,pr=j["pr"])
    save(state,status="checking",tries=state["tries"]+1)
    try:
        check_pr(j)
        git("fetch","-q","--no-tags","origin","refs/pull/%s/head"%j["pr"])
        validate_tree(j)
        check_build(j)
        check_pr(j)
        check(requested()==j and health(),"request cancelled or unhealthy baseline")
        result=api("/pulls/%s/merge"%j["pr"],{"sha":j["head"],"merge_method":"merge"})
        check(result["merged"],"merge refused")
        sha=result["sha"]
        git("fetch","-q","--no-tags","origin","main")
        check(git("rev-parse","FETCH_HEAD")==sha and git("rev-parse",sha+"^{tree}")==j["tree"] and git("rev-parse",sha+"^1")==j["base"],"merged tree or parent changed")
        copy(LIVE,BACKUP)
        save(state,status="switching",previous=state["live"],processed=j["head"],since=int(time.time()*1000))
        git("checkout","-q","--detach",sha)
        os.replace(ROOT/"candidate.js",LIVE)
        run("systemctl","restart","breezy")
        check(any(health() or time.sleep(1) for _ in range(25)),"startup failed")
        for _ in range(3):
            time.sleep(3)
            check(not degraded(state),"canary failed")
        save(state,status="monitoring",live=sha)
    except Exception:
        if state["status"]=="switching":rollback(state)
        elif state["tries"]>=3:save(state,status="review required",processed=j["head"])
        else:save(state,status="retry pending")
        raise


if __name__=="__main__":
    if sys.argv[1:]==["pin"]:
        check(health(),"service offline")
        save({},status="healthy",live=git("rev-parse","HEAD"))
    elif sys.argv[1:]==["rollback"]:
        rollback(json.loads(STATE.read_text()))
    else:
        tick(json.loads(STATE.read_text()))
