"""Trusted policy. This file is installed by the owner, never by a candidate."""
import json
import math
import re

BEHAVIOR = "src/auto/behavior.json"
FORMULAS = "src/auto/formulas.ts"
READERS = {
    "search_slack", "read_channel", "read_thread", "github", "fetch_url",
    "ysws_lookup", "ysws_check", "hackclub_info", "project_context", "recall_memory",
    "research", "code_mode", "get_member", "member_activity",
}
TIPS = {
    "Check primary sources before answering.",
    "Avoid repeating a lookup with identical arguments.",
    "Try a different source if the first lookup fails.",
    "Start with one focused lookup and reuse the evidence.",
    "Preserve dates and cite the original record.",
}


def check(ok, message):
    if not ok:
        raise ValueError(message)


def distinct(pairs):
    obj = dict(pairs)
    check(len(pairs) == len(obj), "duplicate JSON key")
    return obj


def validate(files):
    check(set(files) == {BEHAVIOR, FORMULAS}, "unexpected release file")
    check(len(files[BEHAVIOR]) <= 8192 and len(files[FORMULAS]) <= 4000, "oversized patch")
    data = json.loads(files[BEHAVIOR], object_pairs_hook=distinct)
    check(set(data) == {"recallLimit","style","radius","chart","routes","tips","skills","examples"}, "unknown setting")
    check(type(data["recallLimit"]) is int and 3 <= data["recallLimit"] <= 8, "memory bounds")
    check(data["style"] in ["casual","brief","explain"], "unsupported voice")
    check(type(data["radius"]) is int and 6 <= data["radius"] <= 20, "theme bounds")
    check(re.fullmatch(r"#[a-f0-9]{6}", data["chart"]), "invalid color")
    trigger = re.compile(r"[a-z][a-z0-9 -]{2,42}").fullmatch
    check(len(data["routes"])<=10 and len(data["tips"])<=10, "too many rules")
    for name, triggers in data["routes"].items():
        check(name in READERS and isinstance(triggers,list) and 1<=len(triggers)<=6 and all(map(trigger,triggers)), "read-only routes only")
    for key, tip in data["tips"].items():
        check(trigger(key) and tip in TIPS, "unapproved prompt")
    check(isinstance(data["skills"],list) and len(data["skills"])<=12, "skill limit")
    for s in data["skills"]:
        check(set(s)=={"name","tools"} and re.fullmatch(r"flow-[a-f0-9]{1,16}",s["name"]), "skill identity")
        check(isinstance(s["tools"],list) and 2<=len(s["tools"])<=5 and set(s["tools"])<=READERS,"read-only skills only")
    # The only executable extension is a typed numeric expression. No imports,
    # property lookups, comments, statements, strings, calls or computed names.
    names=set()
    for line in files[FORMULAS].strip().split("\n"):
        m=re.fullmatch(r"export const (recallScore|calc_[a-z][a-z0-9_]{1,40}) = \(x: number, y: number\) => ([0-9.xy +*/()%-]{1,150});",line)
        check(m and m[1] not in names,"numeric functions only")
        check(not re.search(r"//|/\*|\*/|\+\+|--|[xy]\s*\(|[xy]\s*\.|\.\s*[xy]|\.\.",m[2]), "invalid expression")
        names.add(m[1])
    check({"calc_grant_hours","recallScore"}<=names and len(names)<=18,"missing formula or tool limit")
    check(set(data["examples"])==names-{"recallScore"},"every calculator needs an example")
    for sample in data["examples"].values():
        check(isinstance(sample,list) and len(sample)==3 and all(type(n) in (int,float) and math.isfinite(n) and abs(n)<1e12 for n in sample),"bad sample")
