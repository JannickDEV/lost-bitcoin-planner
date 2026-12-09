"""Scan annotated ISIL for PlayerStats stat reads; resolve the StatId argument.
usage: python -I stat_consumers.py <isil_annotated_dir> <enums.json> <out.json>
"""
import json, os, re, sys, collections

root, enums_path, out_path = sys.argv[1], sys.argv[2], sys.argv[3]
enums = json.load(open(enums_path, encoding='utf-8'))

def find_enum(e, name):
    # enums.json layout unknown: search recursively for a dict keyed by name
    if isinstance(e, dict):
        for k, v in e.items():
            if k.endswith(name) and isinstance(v, (dict, list)):
                return v
            r = find_enum(v, name)
            if r is not None:
                return r
    return None

st = find_enum(enums, 'StatId')
if isinstance(st, dict):
    # either name->value or value->name
    k0 = next(iter(st))
    if isinstance(st[k0], int):
        stat_names = {v: k for k, v in st.items()}
    else:
        stat_names = {int(k): v for k, v in st.items()}
else:
    stat_names = {i: n for i, n in enumerate(st)}

NAMED = {
    'get_WalkSpeed': [0], 'get_SprintMultiplier': [1], 'get_JumpHeight': [2], 'get_Reach': [7],
    'get_CarryKg': [8, 9], 'get_ThrowSpeed': [10], 'get_ThrowChargeSeconds': [11],
    'get_CanCutCompacted': [18], 'get_VacuumMaxKg': [16, 68, 120], 'get_VacuumBlackHole': [120],
    'get_MagnetTakesNonFerrous': [67], 'get_FurnaceEfficiency': [20], 'get_FurnaceMouthRadius': [21],
}

line_re = re.compile(r'^\s*\d+\s+(.*)$')
mov_re = re.compile(r'^Move (\w+), (.+)$')
call_re = re.compile(r'^Call PlayerStats\.(\w+)')

def resolve(lines, idx, reg, depth=0):
    if depth > 4:
        return None
    for j in range(idx - 1, max(-1, idx - 60), -1):
        m = mov_re.match(lines[j])
        if m and m.group(1) == reg:
            src = m.group(2).strip()
            if re.fullmatch(r'-?\d+', src):
                return int(src)
            if re.fullmatch(r'0x[0-9A-Fa-f]+', src):
                return int(src, 16)
            if re.fullmatch(r'r\w+', src):
                return resolve(lines, j, src, depth + 1)
            return ('dyn', src)
        if lines[j].startswith('Call ') and reg in ('rax',):
            return ('dyn', 'call-result')
    return None

out = collections.defaultdict(set)
unresolved = []
total_calls = 0
for dp, dn, fn in os.walk(root):
    for f in fn:
        if not f.endswith('.txt'):
            continue
        ns = os.path.basename(dp)
        cls = f[:-4]
        method = None
        mode = None
        isil = []
        def flush():
            global total_calls
            if method is None:
                return
            for i, l in enumerate(isil):
                cm = call_re.match(l)
                if not cm:
                    continue
                g = cm.group(1)
                total_calls += 1
                who = f'{ns}.{cls}.{method}'
                if g == 'get_Item':
                    v = resolve(isil, i, 'rdx')
                    if isinstance(v, int):
                        out[stat_names.get(v, str(v))].add(who)
                    else:
                        unresolved.append((who, str(v)))
                elif g in NAMED:
                    for s in NAMED[g]:
                        out[stat_names[s]].add(who + f' (via PlayerStats.{g})')
        with open(os.path.join(dp, f), encoding='utf-8', errors='replace') as fh:
            for raw in fh:
                raw = raw.rstrip('\n')
                if raw.startswith('Method: '):
                    flush()
                    sig = raw[8:]
                    mm = re.search(r'([\w<>|$`.]+)\(', sig)
                    method = mm.group(1) if mm else sig
                    mode = None
                    isil = []
                elif raw.startswith('ISIL:'):
                    mode = 'isil'
                elif raw.startswith('Disassembly:'):
                    mode = 'dis'
                elif mode == 'isil':
                    lm = line_re.match(raw)
                    if lm:
                        isil.append(lm.group(1).split('    ;')[0].strip())
            flush()

res = {k: sorted(v) for k, v in sorted(out.items(), key=lambda kv: [n for n, s in stat_names.items() if s == kv[0]][:1] or [999])}
res['_unresolved_get_Item_calls'] = sorted(set(f'{w} <- rdx={v}' for w, v in unresolved))
json.dump(res, open(out_path, 'w', encoding='utf-8'), indent=1, ensure_ascii=False)
print('calls', total_calls, 'stats', len(out), 'unresolved', len(unresolved))
