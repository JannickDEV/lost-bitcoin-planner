"""Read-only exporter: AssetRipper YAML ScriptableObjects -> structured JSON in ../data/raw.

Usage:
  python -I export_defs.py <AssetRipper ExportedProject/Assets dir> <Cpp2IL DiffableCs/ScrapFortune dir> <out dir>

* Parses the Unity YAML subset AssetRipper emits (block maps, block lists, flow maps).
* Resolves `{fileID: 11400000, guid: ...}` references to the referenced asset's `id` (or m_Name).
* Drops render-only fields (meshes, poses, colliders, tints, prefab refs).
* Adds English text from Resources/localization/en.txt (the game is authored in German).
* Emits every C# enum of the game assembly to enums.json so numeric fields can be named.
"""
import json
import os
import re
import sys

DROP_KEYS = {
    'm_ObjectHideFlags', 'm_CorrespondingSourceObject', 'm_PrefabInstance', 'm_PrefabAsset',
    'm_GameObject', 'm_Enabled', 'm_EditorHideFlags', 'm_Script', 'm_EditorClassIdentifier',
    'heapPoses', 'mesh', 'midMesh', 'lodMesh', 'leanMesh', 'lean2Mesh', 'slimMesh', 'slim2Mesh',
    'colliderSize', 'colliderCenter', 'tint', 'model', 'meshLeft', 'meshRight', 'meshJoinLeft',
    'meshJoinRight', 'meshJoinBoth', 'meshInto', 'burnColor', 'icon', 'clip', 'pockets',
}


def scalar(s):
    s = s.strip()
    if s == '' or s == '[]':
        return [] if s == '[]' else ''
    if s.startswith('{') and s.endswith('}'):
        inner = s[1:-1].strip()
        out = {}
        if inner:
            for part in re.split(r',\s*(?=\w+:)', inner):
                k, _, v = part.partition(':')
                out[k.strip()] = scalar(v)
        return out
    if re.fullmatch(r'-?\d+', s):
        return int(s) if len(s) <= 18 else s  # long digit runs are serialized byte blobs
    if re.fullmatch(r'-?(\d+\.?\d*|\.\d+)([eE][-+]?\d+)?', s):
        return float(s)
    if (s.startswith("'") and s.endswith("'")) or (s.startswith('"') and s.endswith('"')):
        return s[1:-1].replace("''", "'")
    return s


def parse_block(lines, i, indent):
    """Parse a YAML block starting at line i whose items are at `indent`. Returns (value, next_i)."""
    if i >= len(lines):
        return None, i
    first = lines[i]
    stripped = first.lstrip(' ')
    if stripped.startswith('- '):
        out = []
        while i < len(lines):
            ln = lines[i]
            ind = len(ln) - len(ln.lstrip(' '))
            st = ln.lstrip(' ')
            if ind != indent or not st.startswith('- '):
                break
            body = st[2:]
            if re.match(r'^[\w]+:( |$)', body) and not body.startswith('{'):
                # map item: rewrite first line as a key at indent+2
                lines[i] = ' ' * (indent + 2) + body
                val, i = parse_block(lines, i, indent + 2)
                out.append(val)
            else:
                out.append(scalar(body))
                i += 1
        return out, i
    out = {}
    while i < len(lines):
        ln = lines[i]
        if not ln.strip():
            i += 1
            continue
        ind = len(ln) - len(ln.lstrip(' '))
        if ind < indent:
            break
        if ind > indent:
            i += 1
            continue
        st = ln.strip()
        if st.startswith('- '):
            break
        key, _, rest = st.partition(':')
        rest = rest.strip()
        i += 1
        if rest == '':
            if i < len(lines):
                nxt = lines[i]
                nind = len(nxt) - len(nxt.lstrip(' '))
                if nxt.lstrip(' ').startswith('- ') and nind >= indent:
                    val, i = parse_block(lines, i, nind)
                elif nind > indent:
                    val, i = parse_block(lines, i, nind)
                else:
                    val = None
            else:
                val = None
            out[key] = val
        else:
            # multi-line plain/quoted scalars: join continuation lines that are more indented
            while i < len(lines):
                nxt = lines[i]
                nind = len(nxt) - len(nxt.lstrip(' '))
                if nind > indent and not re.match(r'^\s*[\w]+:( |$)', nxt) and not nxt.lstrip().startswith('- '):
                    rest += ' ' + nxt.strip()
                    i += 1
                else:
                    break
            out[key] = scalar(rest)
    return out, i


def load_asset(path):
    with open(path, encoding='utf-8') as fh:
        text = fh.read()
    body = text.split('MonoBehaviour:\n', 1)
    if len(body) < 2:
        return None
    lines = body[1].split('\n')
    val, _ = parse_block(lines, 0, 2)
    return val


def load_guids(root):
    guids = {}
    for dp, _, files in os.walk(root):
        for fn in files:
            if fn.endswith('.meta'):
                p = os.path.join(dp, fn)
                with open(p, encoding='utf-8', errors='replace') as fh:
                    m = re.search(r'^guid: ([0-9a-f]+)', fh.read(), re.M)
                if m:
                    guids[m.group(1)] = p[:-5]
    return guids


def load_en(path):
    tr = {}
    rx = re.compile(r'^"((?:[^"\\]|\\.)*)"\s*=\s*"((?:[^"\\]|\\.)*)"\s*$')
    with open(path, encoding='utf-8') as fh:
        for ln in fh:
            m = rx.match(ln.strip())
            if m:
                tr[m.group(1).replace('\\"', '"').replace('\\n', '\n')] = m.group(2).replace('\\"', '"').replace('\\n', '\n')
    return tr


def load_enums(cs_root):
    enums = {}
    for dp, _, files in os.walk(cs_root):
        for fn in files:
            if not fn.endswith('.cs'):
                continue
            with open(os.path.join(dp, fn), encoding='utf-8', errors='replace') as fh:
                text = fh.read()
            for m in re.finditer(r'enum (\w+)\s*:\s*\w+\s*\{([^}]*)\}', text):
                vals = {}
                for vm in re.finditer(r'(\w+)\s*=\s*(-?\d+)', m.group(2)):
                    vals[int(vm.group(2))] = vm.group(1)
                enums[m.group(1)] = vals
    return enums


def main(assets, cs_root, out):
    os.makedirs(out, exist_ok=True)
    guids = load_guids(os.path.join(assets, 'Resources'))
    en = load_en(os.path.join(assets, 'Resources', 'localization', 'en.txt'))
    enums = load_enums(cs_root)
    with open(os.path.join(out, 'enums.json'), 'w', encoding='utf-8') as fh:
        json.dump(enums, fh, indent=1, ensure_ascii=False)

    cache = {}

    def ref_id(ref):
        if not isinstance(ref, dict) or 'guid' not in ref:
            return ref
        g = ref['guid']
        p = guids.get(g)
        if not p or not p.endswith('.asset'):
            return None
        if p not in cache:
            cache[p] = load_asset(p) or {}
        a = cache[p]
        return a.get('id') or a.get('m_Name')

    def clean(v):
        if isinstance(v, dict):
            if set(v.keys()) >= {'fileID'}:
                if v.get('fileID') == 0:
                    return None
                if 'guid' in v:
                    return ref_id(v)
            return {k: clean(x) for k, x in v.items() if k not in DROP_KEYS}
        if isinstance(v, list):
            return [clean(x) for x in v]
        if isinstance(v, str) and v in en:
            return {'de': v, 'en': en[v]}
        return v

    data_root = os.path.join(assets, 'Resources', 'data')
    summary = {}
    for dp, _, files in os.walk(data_root):
        rel = os.path.relpath(dp, data_root)
        assets_here = sorted(f for f in files if f.endswith('.asset'))
        if not assets_here:
            continue
        if rel == '.':
            for fn in assets_here:
                a = clean(load_asset(os.path.join(dp, fn)) or {})
                name = fn[:-6]
                with open(os.path.join(out, f'{name}.json'), 'w', encoding='utf-8') as fh:
                    json.dump(a, fh, indent=1, ensure_ascii=False)
                summary[name] = 1
        else:
            items = []
            for fn in assets_here:
                a = load_asset(os.path.join(dp, fn))
                if a is not None:
                    items.append(clean(a))
            with open(os.path.join(out, f'{rel.replace(os.sep, "_")}.json'), 'w', encoding='utf-8') as fh:
                json.dump(items, fh, indent=1, ensure_ascii=False)
            summary[rel] = len(items)
    print(json.dumps(summary))


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2], sys.argv[3])
