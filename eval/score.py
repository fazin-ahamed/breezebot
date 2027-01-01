"""Score one or more independent JSON captures in the order of cases.tsv."""
import json
import math
import sys
from pathlib import Path

cases = [line.split("\t") for line in Path(__file__).with_name("cases.tsv").read_text().splitlines()]
for filename in sys.argv[1:]:
    rows = json.loads(Path(filename).read_text())
    if sorted(r["id"] for r in rows) != list(range(1, len(cases) + 1)):
        raise ValueError("Each case must have one result")
    print(filename)
    for name in ("reply", "route", "answer", "all"):
        times = []
        misses = []
        cost = 0
        for row in rows:
            kind, prompt, expected = cases[row["id"] - 1]
            if name not in (kind, "all"):
                continue
            actual = row["output"].casefold().strip()
            if kind == "answer":
                hit = any(part.casefold() in actual for part in expected.split("|"))
            else:
                hit = expected.casefold() == actual
            if not hit:
                misses.append(row["id"])
            cost += row["microdollars"]
            times.append(row["ms"])
        times.sort()
        n = len(times)
        passed = n - len(misses)
        per_pass = f"${cost/1e6/passed:.5f}" if passed else "n/a"
        print(f"{name} {passed}/{n}, p50 {times[math.ceil(.5*n)-1]} ms, p95 {times[math.ceil(.95*n)-1]} ms, {per_pass} per pass, misses {misses}")
