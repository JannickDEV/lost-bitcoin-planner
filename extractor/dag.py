"""Build upgrade DAG table + cost tables + sanity checks from upgrades.json.
usage: python -I dag.py <data/raw dir> <out.md>
"""
import json, sys, math, struct, collections
raw, out = sys.argv[1], sys.argv[2]
ups = json.load(open(raw + '/upgrades.json', encoding='utf-8'))
en = json.load(open(raw + '/enums.json', encoding='utf-8'))
stat = {int(k): v for k, v in en['StatId'].items()}
cat = {int(k): v for k, v in en['UpgradeCategory'].items()}
OPS = {0: 'Add', 1: 'Percent', 2: 'Multiply', 3: 'Table'}
bal = json.load(open(raw + '/Balance.json', encoding='utf-8'))
base = {b['stat']: b['value'] for b in bal['baseStats']}

def f32(x):
    return struct.unpack('<f', struct.pack('<f', x))[0]

def round_price(p):
    if 1000.0 > p:
        return float(round(p))  # Python round() on float = banker's, like Math.Round(double)
    m = 10.0 ** (math.floor(math.log10(p)) - 2.0)
    return float(round(p / m)) * m

def cost_at(u, level):
    c = u.get('costs') or []
    if c:
        i = max(0, min(level, len(c) - 1))
        return round_price(c[i])
    return round_price(u['baseCost'] * (f32(u['costGrowth']) ** float(level)))

def eff_str(e):
    s = f"{stat.get(e['stat'], e['stat'])} {OPS.get(e['op'], e['op'])}"
    if e['op'] == 3:
        s += ' ' + json.dumps(e.get('levels') or [])
    else:
        s += f" {e['perLevel']:g}"
    return s

byid = {u['id']: u for u in ups}
L = []
L.append('| # | id | cat | max | requires@lvl | alsoRequires | flags | effects | costs per level (pricePercent=100) |')
L.append('|---|---|---|---|---|---|---|---|---|')
problems = []
for i, u in enumerate(ups):
    flags = [f for f in ('needsRobot', 'needsVehicle', 'needsFactory', 'needsSchlund', 'forFun') if u.get(f)]
    req = f"{u['requires']}@{u['requiresLevel']}" if u.get('requires') else '-'
    costs = [cost_at(u, l) for l in range(u['maxLevel'])]
    cs = ', '.join(f'{c:g}' for c in costs)
    src = 'tbl' if (u.get('costs') or []) else f"{u['baseCost']:g}x{f32(u['costGrowth']):.6g}^l"
    L.append(f"| {i} | {u['id']} | {cat[u['category']]} | {u['maxLevel']} | {req} | {u.get('alsoRequires') or '-'} | {' '.join(flags) or '-'} | "
             + '; '.join(eff_str(e) for e in u['effects']) + f" | {src}: {cs} |")
    r = u.get('requires')
    if r:
        if r not in byid:
            problems.append(f"{u['id']}: requires unknown '{r}'")
        elif u['requiresLevel'] > byid[r]['maxLevel']:
            problems.append(f"{u['id']}: requiresLevel {u['requiresLevel']} > {r}.maxLevel {byid[r]['maxLevel']} (unreachable)")
        elif byid[r]['category'] != u['category']:
            problems.append(f"{u['id']}: requires '{r}' in other category ({cat[byid[r]['category']]}) -> drawn under its category hub in the shop tree")
    a = u.get('alsoRequires')
    if a and a not in byid:
        problems.append(f"{u['id']}: alsoRequires unknown '{a}'")
    c = u.get('costs') or []
    if c and len(c) < u['maxLevel']:
        problems.append(f"{u['id']}: costs[] has {len(c)} entries < maxLevel {u['maxLevel']} -> later levels reuse last entry {c[-1]:g}")
    for e in u['effects']:
        if e['op'] == 3 and len(e.get('levels') or []) < u['maxLevel']:
            problems.append(f"{u['id']}: Table effect on {stat[e['stat']]} has {len(e.get('levels') or [])} levels < maxLevel {u['maxLevel']} -> clamps to last")
        if e['op'] != 3 and e.get('levels'):
            problems.append(f"{u['id']}: non-Table effect has levels[] (ignored)")

# cycle check over requires+alsoRequires
def deps(u):
    return [x for x in (u.get('requires'), u.get('alsoRequires')) if x]
state = {}
def dfs(x, stack):
    if state.get(x) == 1:
        problems.append('cycle: ' + ' -> '.join(stack + [x])); return
    if state.get(x) == 2 or x not in byid:
        return
    state[x] = 1
    for d in deps(byid[x]):
        dfs(d, stack + [x])
    state[x] = 2
for u in ups:
    dfs(u['id'], [])

# stat -> upgrades
by_stat = collections.defaultdict(list)
for u in ups:
    for e in u['effects']:
        by_stat[e['stat']].append(f"{u['id']}({OPS[e['op']]})")

# max-out stat values (all upgrades at maxLevel) using the exact Compute order
adds = collections.defaultdict(float); pct = collections.defaultdict(float); mul = collections.defaultdict(lambda: 1.0)
for u in ups:
    lv = u['maxLevel']
    for e in u['effects']:
        s = e['stat']
        if e['op'] == 0: adds[s] = f32(f32(lv * f32(e['perLevel'])) + adds[s])
        elif e['op'] == 1: pct[s] = f32(f32(lv * f32(e['perLevel'])) + pct[s])
        elif e['op'] == 2: mul[s] = f32(f32(f32(e['perLevel']) ** lv) * mul[s])
        elif e['op'] == 3:
            lv_ = e.get('levels') or []
            v = f32(lv_[min(lv, len(lv_)) - 1]) if (lv > 0 and lv_) else 0.0
            adds[s] = f32(v + adds[s])
S = []
S.append('| StatId | name | base | upgrades touching it | value with ALL upgrades maxed |')
S.append('|---|---|---|---|---|')
for s in sorted(stat):
    if stat[s] == 'Count':
        continue
    b = f32(base.get(s, 0.0))
    v = f32(f32(f32(f32(b + adds[s]) * f32(pct[s] + 1.0)) * mul[s]))
    S.append(f"| {s} | {stat[s]} | {b:g} | {', '.join(by_stat.get(s, [])) or '-'} | {v:g} |")

with open(out, 'w', encoding='utf-8') as fh:
    fh.write('\n'.join(L) + '\n\n### Data sanity checks\n\n' + ('\n'.join('- ' + p for p in problems) or '- none') + '\n\n### Stats: base, contributing upgrades, max value\n\n' + '\n'.join(S) + '\n')
print(len(ups), 'upgrades;', len(problems), 'notes')
