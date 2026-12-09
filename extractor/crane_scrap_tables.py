"""Per-layer spawn tables for the junk heap, as JunkGrid.TypeAt builds them.

Run with:  python -I crane_scrap_tables.py [path-to-data/raw]
Prints markdown tables to stdout. Reads only scrap.json, materials.json and Balance.json.

Model (recovered from JunkGrid.TypeAt / BuildLayerTables / ctor):
  * cell layer L = LayerAt(x,y,z)  (1..8)
  * rare draws of layer L are tested first, in order Group(usb/other=0, safe=1, crate=2, cat=4, music=5);
    each hits with probability 1/oneInCells (hash assumed uniform and independent)
  * otherwise h = CellHash(seed); b = h & 0xFF
      L>1 : if b < 8, or (b < 32 and GoldDraw) -> use the layer below
      L==1: if b < 8 and not GoldDraw          -> use layer 2
  * share = ((h >> 8) & 0xFFFF) / 65536 ; weighted pick in the layer table (layer==L, spawnWeight>0)
  * if picked mass > 400 and GoldDraw: re-pick with the same share from the gold table (mass <= 400)
  GoldDraw probability = 1 / goldenOneInCells (6000).
Probabilities are approximate: they assume the integer hashes behave uniformly and independently,
and the 16-bit share quantisation is ignored.
"""
import json
import os
import sys

RAW = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "..", "data", "raw")


def load(name):
    with open(os.path.join(RAW, name), encoding="utf-8") as f:
        return json.load(f)


scrap = load("scrap.json")
mats = {m["id"]: m for m in load("materials.json")}
bal = load("Balance.json")
GOLD_ONE_IN = bal.get("goldenOneInCells", 6000) or 0
PG = 1.0 / GOLD_ONE_IN if GOLD_ONE_IN > 0 else 0.0
GOLD_FACTOR = bal.get("goldenValueByLayer") or [35, 80, 120, 120, 120, 120, 120, 120]
CAT_NAMES = {0: "Plastic", 1: "Paper", 2: "Glass", 3: "Rubber", 4: "Wood",
             5: "Metal", 6: "Electronics", 7: "Precious", 8: "Stone"}


def mcat(t):
    m = mats.get(t["material"])
    return None if m is None else m["category"]


def base_value(t):
    m = mats.get(t["material"])
    return float(t["mass"]) * (float(m["valuePerKg"]) if m else 0.0) * float(t["valueMultiplier"])


def crane_group(t):
    """Cargo.GroupOf -> Category.Of: 0 Metal, 1 Plastic, 2 Rest."""
    c = mcat(t)
    if c in (0, 3):
        return 1
    if c in (1, 2, 4, 8):
        return 2
    return 0  # Metal, Electronics, Precious, or null material


def hands_only(t):
    return bool(t["dataCarrier"] or t["container"] != 0 or t["robotPart"] > 0 or t["catItem"] > 0
                or t["musicTrack"] > 0 or t["minerCube"] or t["trophy"] > 0 or t["oilDrum"])


def not_for_cranes(t):
    return bool(t["robotPart"] > 0 or t["catItem"] > 0 or t["musicTrack"] > 0 or t["minerCube"]
                or t["trophy"] > 0 or t["oilDrum"])


def gold_factor(t):
    return GOLD_FACTOR[min(max(t["layer"] - 1, 0), len(GOLD_FACTOR) - 1)]


def table(L, gold=False):
    rows = [t for t in scrap if t["layer"] == L and t["spawnWeight"] > 0
            and (not gold or t["mass"] <= 400)]
    tot = sum(t["spawnWeight"] for t in rows)
    return rows, tot


def rare_draws(L):
    out = []
    for t in scrap:
        if t["oneInCells"] > 0 and t["layer"] == L and t["robotPart"] <= 0 \
                and not (1 <= t["catItem"] <= 5):
            if t["musicTrack"] > 0:
                g = 5
            elif t["catItem"] > 0:
                g = 4
            elif t["container"] == 2:
                g = 1
            elif t["container"] == 1:
                g = 2
            else:
                g = 0
            out.append((g, t))
    out.sort(key=lambda x: x[0])  # within a group the game sorts by type index (db order)
    return [t for _, t in out]


def pick_probs(L, gold):
    """P(type) from a weighted pick in table L, including the >400 kg gold re-pick when gold."""
    rows, tot = table(L)
    res = {}
    if tot <= 0:
        return res
    grows, gtot = table(L, gold=True)
    # cumulative intervals on share in [0,1)
    acc = 0.0
    for t in rows:
        lo, hi = acc / tot, (acc + t["spawnWeight"]) / tot
        acc += t["spawnWeight"]
        if gold and t["mass"] > 400 and gtot > 0:
            # re-pick from gold table with the same share over [lo,hi)
            gacc = 0.0
            for g in grows:
                glo, ghi = gacc / gtot, (gacc + g["spawnWeight"]) / gtot
                gacc += g["spawnWeight"]
                ov = max(0.0, min(hi, ghi) - max(lo, glo))
                if ov > 0:
                    res[g["id"]] = res.get(g["id"], 0.0) + ov
        else:
            res[t["id"]] = res.get(t["id"], 0.0) + (hi - lo)
    return res


def cell_probs(L):
    """Full distribution of TypeAt for an ordinary cell of layer L (no wreck/hulk/seal/trophy)."""
    probs = {}
    miss = 1.0
    for t in rare_draws(L):
        p = miss / t["oneInCells"]
        probs[t["id"]] = probs.get(t["id"], 0.0) + p
        miss -= p
    below = L + 1 if L < 8 else None
    if below:
        if L > 1:
            p_below_g = 32 / 256  # given GoldDraw
            p_below_n = 8 / 256
        else:
            p_below_g = 0.0
            p_below_n = 8 / 256
    else:
        p_below_g = p_below_n = 0.0
    for gold, pg in ((True, PG), (False, 1 - PG)):
        pb = p_below_g if gold else p_below_n
        for lay, pl in ((L, 1 - pb), (below, pb)):
            if not lay or pl <= 0:
                continue
            for tid, p in pick_probs(lay, gold).items():
                probs[tid] = probs.get(tid, 0.0) + miss * pg * pl * p
    return probs, 1.0 - miss


BY_ID = {t["id"]: t for t in scrap}


def main():
    print("## Generated per-layer spawn tables\n")
    print(f"goldenOneInCells = {GOLD_ONE_IN}; goldenValueByLayer = {GOLD_FACTOR}\n")
    print("### Summary per cell layer (ordinary heap cells)\n")
    print("| Layer | types in table | sum weight | P(rare draw) | P(type from layer below) "
          "| crane cat Metal | Plastic | Rest (incl. finds) | P(HandsOnly) | P(NotForCranes, set aside) "
          "| E[BaseValue] per cell | P(golden) approx |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    details = []
    for L in range(1, 9):
        rows, tot = table(L)
        probs, prare = cell_probs(L)
        cat = [0.0, 0.0, 0.0]
        ph = pn = ev = 0.0
        for tid, p in probs.items():
            t = BY_ID[tid]
            h = hands_only(t)
            cat[2 if h else crane_group(t)] += p
            ph += p if h else 0
            pn += p if not_for_cranes(t) else 0
            ev += p * base_value(t)
        pnon_hands = 1 - ph
        pb = (8 / 256) if L < 8 else 0.0
        print(f"| {L} | {len(rows)} | {tot:g} | {prare:.4%} | {pb*(1-prare):.3%} | {cat[0]:.2%} | "
              f"{cat[1]:.2%} | {cat[2]:.2%} | {ph:.3%} | {pn:.3%} | {ev:.2f} | "
              f"{PG*pnon_hands:.5%} |")
        details.append((L, rows, tot, probs))
    print("\nP(golden) approx = 1/6000 x P(type not HandsOnly); golden cells become Find cargo "
          "(Category Rest) for cranes.\n")
    for L, rows, tot, probs in details:
        print(f"### Layer {L}\n")
        print("| type | material (category) | crane cat | weight | P in own table | P per L%d cell "
              "| mass kg | BaseValue | gold factor | flags |" % L)
        print("|---|---|---|---|---|---|---|---|---|---|")
        for tid, p in sorted(probs.items(), key=lambda kv: -kv[1]):
            t = BY_ID[tid]
            c = mcat(t)
            w = t["spawnWeight"]
            flags = []
            if t["layer"] != L:
                flags.append(f"from L{t['layer']}")
            if t["oneInCells"] > 0:
                flags.append(f"rare 1/{t['oneInCells']}")
            if t["mass"] > 400:
                flags.append(">400kg")
            if hands_only(t):
                flags.append("HandsOnly")
            if not_for_cranes(t):
                flags.append("NotForCranes")
            cg = 2 if hands_only(t) else crane_group(t)
            own = (w / tot) if (t["layer"] == L and w > 0 and tot > 0) else 0.0
            print(f"| {tid} | {t['material']} ({CAT_NAMES.get(c, c)}) | "
                  f"{['Metal','Plastic','Rest'][cg]} | {w:g} | {own:.2%} | {p:.4%} | {t['mass']:g} | "
                  f"{base_value(t):.2f} | {gold_factor(t)} | {', '.join(flags)} |")
        print()


if __name__ == "__main__":
    main()
