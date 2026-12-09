"""Reconstruct StatInfo.Build() entries from ISIL (inlined Set/Unlock/Switch/CountOf).
Local Entry struct lives at [rbp+7] .. : Whole+7 Label+15 Unit+23 Decimals+31 AsPercent+35 Scale+39 AsUnlock+43 Of+47 AsSwitch+51
Array element store: [rdi+32+48*idx].
usage: python -I statinfo_build.py <StatInfo.txt> <enums.json> <out.json>
"""
import re, sys, json, struct
src, enums_path, out = sys.argv[1:4]
names = {int(k): v for k, v in json.load(open(enums_path, encoding='utf-8'))['StatId'].items()}
text = open(src, encoding='utf-8', errors='replace').read()
start = text.index('Method: ScrapFortune.Upgrades.StatInfo+Entry[] Build()')
end = text.index('Method: System.String Label(')
body = text[start:end]
isil = body[body.index('ISIL:'):]
lines = [re.sub(r'^\s*\d+\s+', '', l).split('    ;')[0].strip() for l in isil.splitlines()[1:]]
FIELDS = {7: 'Whole', 15: 'Label', 23: 'Unit', 31: 'Decimals', 35: 'AsPercent', 39: 'Scale', 43: 'AsUnlock', 47: 'Of', 51: 'AsSwitch'}
regs = {}
loc = {}
entries = {}
def val(s):
    s = s.strip()
    if s.startswith('"'):
        return s
    if re.fullmatch(r'-?\d+', s):
        return int(s)
    if re.fullmatch(r'0x[0-9A-Fa-f]+', s):
        return int(s, 16)
    if s in regs:
        return regs[s]
    return ('?', s)
for l in lines:
    m = re.match(r'^Move \[rbp([+-]\d+)\], (.+)$', l)
    if m:
        off = int(m.group(1)); v = val(m.group(2))
        if m.group(2).startswith('xmm') and v == 0:
            for k in FIELDS:
                if off <= k < off + 16:
                    loc[k] = 0
        elif off in FIELDS:
            loc[off] = v
            # 8-byte zero writes cover the next 4-byte field too
            if v == 0 and off + 4 in FIELDS and FIELDS[off] not in ('Label', 'Unit'):
                loc[off + 4] = 0
        continue
    m = re.match(r'^Move \[rdi\+(\d+)\], xmm0$', l)
    if m:
        n = int(m.group(1)) - 32
        if n % 48 == 0:
            idx = n // 48
            e = {}
            for k, f in FIELDS.items():
                v = loc.get(k, 0)
                if f == 'Scale' and isinstance(v, int):
                    v = struct.unpack('<f', struct.pack('<I', v & 0xffffffff))[0]
                e[f] = v
            entries[idx] = e
        continue
    m = re.match(r'^Call StatInfo\.<Build>g__(\w+)\|', l)
    if m:
        kind = m.group(1)
        idx = regs.get('rcx')
        e = {'Kind': kind, 'Label': regs.get('rdx')}
        if kind == 'CountOf':
            e['Of'] = regs.get('r8')
        if isinstance(idx, int):
            entries[idx] = e
        continue
    m = re.match(r'^(?:Move|LoadAddress) (r\w+|xmm\d+), (.+)$', l)
    if m:
        regs[m.group(1)] = val(m.group(2))
        continue
    m = re.match(r'^Xor (\w+), \1, \1$', l)
    if m:
        regs[m.group(1)] = 0
res = {names.get(i, i): entries[i] for i in sorted(entries)}
json.dump(res, open(out, 'w', encoding='utf-8'), indent=1, ensure_ascii=False)
print(len(entries))
