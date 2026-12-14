import difflib
import html
import json
import re
import sys
from pathlib import Path


def results(dom):
    m = re.search(r'<pre id="out">(.*?)</pre>', Path(dom).read_text(encoding="utf-8"), re.S)
    text = html.unescape(m.group(1)) if m else ""
    return json.loads(text) if text else []


def main(posts, dom, show):
    src = {p["name"]: p["md"] for p in json.loads(Path(posts).read_text(encoding="utf-8"))}
    got = results(dom)
    print(f"{len(got)}/{len(src)} posts returned")
    for r in got:
        a = src[r["name"]].splitlines()
        b = r["md"].rstrip("\n").splitlines()
        diff = [l for l in difflib.unified_diff(a, b, lineterm="", n=0) if l[:1] in "+-" and l[:3] not in ("+++", "---")]
        removed = sum(1 for l in diff if l.startswith("-"))
        print(f"{r['name']}: {removed}/{len(a)} source lines changed")
        for l in diff[:show]:
            print("   ", l[:140])


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], int(sys.argv[3]) if len(sys.argv) > 3 else 0)
