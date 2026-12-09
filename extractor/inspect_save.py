"""Structural summary of a Scrap Fortune / Lost Bitcoin save.json (read-only).

Usage: python -I inspect_save.py [path-to-save.json] [--full SECTION ...]

Prints:
  * every top-level key with its JSON type (arrays: length + element type / element key set),
  * nested object key sets (one level deep for objects, element schema for arrays of objects),
  * the factory-relevant sections in full: upgrades, lowered, buildings (compact), deck/economy scalars.
World item coordinates (pieces, backpack, chunks, ...) are NOT printed.
"""
import json
import os
import sys
from collections import Counter, OrderedDict

DEFAULT = os.path.join(os.environ.get("USERPROFILE", ""), "AppData", "LocalLow",
                       "DefaultCompany", "Scrap Fortune", "save.json")

ECONOMY_KEYS = ["version", "savedAt", "seed", "coins", "totalEarned", "playSeconds",
                "pricePercent", "deckDepth", "deckOrder", "deepest", "vehiclesFound",
                "yardCleared", "factoryGuide", "factoryGuideSteps", "factoryGuideSold",
                "factoryGuideLayout", "dronesParked", "excavatorParked", "keys",
                "tool", "toolOrder", "buildBar", "toolColorsSaved", "toolColors", "toolLights",
                "wrecks", "wreckLift", "wreckPhantom", "hulkPrint", "oil",
                "factorySoldCount", "factorySoldValue", "factorySoldCoins",
                "burnedCount", "burnedValue", "sticksRead", "stickFound", "sticksBurned",
                "cratesOpened", "safesOpened", "goldBurned", "cubesPressed",
                "heapGone", "heapOilCredit", "heapWrittenOff", "heapOriginal",
                "minerPlaced", "minerCount", "minerWorth", "achievements", "radioUnlocked",
                "buddyParts", "buddyStays", "buddyWithYou", "blastFriendsOff", "shipSorted",
                "trophiesPlaced", "trophiesBurned"]


def jtype(v):
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "bool"
    if isinstance(v, int):
        return "int"
    if isinstance(v, float):
        return "float"
    if isinstance(v, str):
        return "string"
    if isinstance(v, list):
        return "array"
    return "object"


def describe(v, depth=0):
    t = jtype(v)
    if t == "array":
        if not v:
            return "array[0]"
        kinds = Counter(jtype(e) for e in v)
        if len(kinds) == 1 and "object" in kinds:
            keys = OrderedDict()
            for e in v:
                for k, x in e.items():
                    keys.setdefault(k, Counter())[jtype(x)] += 1
            inner = ", ".join(f"{k}:{'/'.join(c)}" for k, c in keys.items())
            return f"array[{len(v)}] of object{{{inner}}}"
        return f"array[{len(v)}] of {'/'.join(kinds)}"
    if t == "object":
        inner = ", ".join(f"{k}:{describe(x, depth + 1) if jtype(x) in ('object',) and depth < 1 else jtype(x)}"
                          for k, x in v.items())
        return f"object{{{inner}}}"
    if t == "string":
        return f"string(len={len(v)})"
    return t


def load_summary(ld):
    if not ld.get("has"):
        return "-"
    return f"{ld.get('scrap')!s}:s{ld.get('stage')}g{ld.get('group')}v{ld.get('variant')}={ld.get('value')}"


def main(argv):
    path = DEFAULT
    args = [a for a in argv if not a.startswith("--")]
    if args:
        path = args[0]
    with open(path, "rb") as fh:
        raw = fh.read()
    has_bom = raw[:3] == b"\xef\xbb\xbf"
    print(f"file: {path}  bytes={len(raw)}  bom={has_bom}")
    data = json.loads(raw.decode("utf-8-sig"))

    print("\n== top-level keys (in file order) ==")
    for k, v in data.items():
        print(f"  {k}: {describe(v)}")

    print("\n== economy / progress scalars ==")
    for k in ECONOMY_KEYS:
        if k in data:
            v = data[k]
            print(f"  {k} = {json.dumps(v)}")

    for sect in ("upgrades", "lowered"):
        print(f"\n== {sect} ({len(data.get(sect, []))}) ==")
        for u in data.get(sect, []):
            print(f"  {u['id']:<28} {u['level']}")

    for sect in ("forge", "colossusForge"):
        print(f"\n== {sect} ==\n  {json.dumps(data.get(sect))}")

    b = data.get("buildings", [])
    print(f"\n== buildings ({len(b)}) ==")
    print("  type counts:", dict(Counter(x["type"] for x in b)))
    nondefault = Counter()
    for x in b:
        for k, val in x.items():
            if val not in (0, 0.0, False, "", [], None) and not (isinstance(val, dict) and (not val.get("has", True) or set(val.values()) <= {0, 0.0})):
                nondefault[k] += 1
    print("  fields that are ever non-default:", dict(nondefault))
    print("  type                  id    x    z  rot setting turn reach  paid      in/in2/in3/out | progress from extras")
    for x in b:
        extras = []
        for k in ("kept", "lifts", "droneLoads", "span"):
            if x.get(k):
                extras.append(f"{k}[{len(x[k])}]")
        for k in ("liftKinds",):
            if x.get(k):
                extras.append(f"{k}={x[k]!r}")
        for k in ("fuel", "droneRate", "phase", "partsHulk", "partsLeft", "holding", "aside", "progress2", "from2"):
            if x.get(k):
                extras.append(f"{k}={x[k]}")
        print(f"  {x['type']:<20} {x['id']:>4} {x['x']:>4} {x['z']:>4} {x['rot']:>4} {x['setting']:>7} {x['turn']:>4} {x['reach']:>5} {x['paid']:>9}  "
              f"{load_summary(x['input'])}/{load_summary(x['input2'])}/{load_summary(x['input3'])}/{load_summary(x['output'])}"
              f" | {x['progress']:.3f} {x['from']} {' '.join(extras)}")

    if "--full" in argv:
        i = argv.index("--full")
        for name in argv[i + 1:]:
            print(f"\n== full: {name} ==")
            print(json.dumps(data.get(name), indent=1))


if __name__ == "__main__":
    main(sys.argv[1:])
