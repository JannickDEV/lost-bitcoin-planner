"""Read-only helper: annotate Cpp2IL ISIL dumps with resolved call targets and constants.

Usage:
  python -I annotate_isil.py build-map <diffable_cs_with_addresses_root> <out_map.json>
  python -I annotate_isil.py annotate <GameAssembly.dll> <map.json> <isil_file.txt> [method_substring]

The annotate step prints the ISIL file with:
  * `call 0000000182508170h` / `Call 0x182508170` replaced by the managed method name when known
  * memory constants `[1825FB5D0h]` / `[0x1825FB5D0]` that point into read-only data
    followed by `{f32=..., f64=...}` so float/double literals are visible.
Nothing is ever written to the game folder.
"""
import json
import os
import re
import struct
import sys

IMAGE_BASE = 0x180000000

# Native helpers identified by disassembling their bodies with capstone .
KNOWN_NATIVE = {
    '0x182508170': 'crt.log10',
    '0x182504bc0': 'crt.floor',
    '0x1821abe70': 'System.Math.Round(double) [banker\'s rounding: modf + odd check]',
    '0x18247c7e0': 'il2cpp_codegen_initialize_runtime_metadata',
    '0x18247cb10': 'il2cpp_runtime_class_init',
}


def build_map(root, out):
    addr_re = re.compile(r'\[Address\(RVA = "0x([0-9A-Fa-f]+)"')
    ns_re = re.compile(r'^namespace\s+([\w\.]+);')
    cls_re = re.compile(r'^(\s*)(?:[\w\[\]]+\s+)*(?:class|struct|interface)\s+([^\s:<{]+(?:<[^>]*>)?)')
    sig_re = re.compile(r'([\w<>\.`\|\$]+)\s*\(')
    result = {}
    for dp, _, files in os.walk(root):
        for fn in files:
            if not fn.endswith('.cs'):
                continue
            path = os.path.join(dp, fn)
            ns = ''
            stack = []  # (indent, name)
            pending = None
            with open(path, encoding='utf-8', errors='replace') as fh:
                for line in fh:
                    m = ns_re.match(line)
                    if m:
                        ns = m.group(1)
                        continue
                    m = cls_re.match(line)
                    if m and '(' not in line:
                        indent = len(m.group(1).replace('\t', '    '))
                        while stack and stack[-1][0] >= indent:
                            stack.pop()
                        stack.append((indent, m.group(2)))
                        continue
                    m = addr_re.search(line)
                    if m:
                        pending = int(m.group(1), 16)
                        continue
                    if pending is not None:
                        s = line.strip()
                        if s.startswith('['):
                            continue
                        name = None
                        mm = sig_re.search(s)
                        if mm:
                            name = mm.group(1)
                        elif ' get ' in f' {s} ' or s.startswith('get'):
                            name = 'get'
                        elif s.startswith('set') or ' set ' in f' {s} ':
                            name = 'set'
                        else:
                            name = s[:40]
                        cls = '.'.join(n for _, n in stack)
                        full = f'{ns}.{cls}.{name}' if ns else f'{cls}.{name}'
                        result.setdefault(hex(IMAGE_BASE + pending), full)
                        pending = None
    with open(out, 'w', encoding='utf-8') as fh:
        json.dump(result, fh)
    print(f'{len(result)} methods mapped -> {out}')


class Pe:
    def __init__(self, path):
        import pefile
        self.pe = pefile.PE(path, fast_load=True)
        self.data = self.pe.__data__
        self.sections = [(s.VirtualAddress + IMAGE_BASE, s.Misc_VirtualSize, s.PointerToRawData,
                          s.SizeOfRawData, s.Name.rstrip(b'\0').decode(), s.Characteristics)
                         for s in self.pe.sections]

    def read(self, va, n):
        for start, vsize, raw, rsize, name, ch in self.sections:
            if start <= va < start + vsize:
                off = va - start
                if off + n > rsize:
                    return None, name
                return bytes(self.data[raw + off: raw + off + n]), name
        return None, None


def fmt_const(pe, va):
    b, sec = pe.read(va, 8)
    if b is None or sec not in ('.rdata',):
        return None
    f32 = struct.unpack('<f', b[:4])[0]
    f64 = struct.unpack('<d', b)[0]
    i32 = struct.unpack('<i', b[:4])[0]
    parts = []
    if abs(f32) < 1e12 and (f32 == 0 or abs(f32) > 1e-9):
        parts.append(f'f32={f32:.9g}')
    if abs(f64) < 1e15 and (f64 == 0 or abs(f64) > 1e-12):
        parts.append(f'f64={f64:.17g}')
    parts.append(f'i32={i32}')
    return '{' + ', '.join(parts) + '}'


def annotate(dll, mapfile, isil, only=None):
    pe = Pe(dll)
    with open(mapfile, encoding='utf-8') as fh:
        names = json.load(fh)
    names.update(KNOWN_NATIVE)
    call_re = re.compile(r'(?:call|jmp)\s+(?:near ptr\s+)?0*([0-9A-Fa-f]{9,})h|Call 0x([0-9A-Fa-f]+)')
    mem_re = re.compile(r'\[(?:0x)?([0-9A-Fa-f]{9,})h?\]')
    out_lines = []
    with open(isil, encoding='utf-8', errors='replace') as fh:
        text = fh.read()
    blocks = text.split('\nMethod: ')
    for i, blk in enumerate(blocks):
        if i > 0:
            blk = 'Method: ' + blk
        if only and only not in blk.split('\n', 1)[0]:
            continue
        for line in blk.split('\n'):
            notes = []
            for m in call_re.finditer(line):
                a = int(m.group(1) or m.group(2), 16)
                n = names.get(hex(a))
                if n:
                    notes.append(f'-> {n}')
            for m in mem_re.finditer(line):
                a = int(m.group(1), 16)
                c = fmt_const(pe, a)
                if c:
                    notes.append(f'[{m.group(1)}]={c}')
            out_lines.append(line + ('    ; ' + ' '.join(notes) if notes else ''))
    sys.stdout.reconfigure(encoding='utf-8')
    print('\n'.join(out_lines))


if __name__ == '__main__':
    if sys.argv[1] == 'build-map':
        build_map(sys.argv[2], sys.argv[3])
    elif sys.argv[1] == 'annotate':
        annotate(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5] if len(sys.argv) > 5 else None)


def annotate_dir(dll, mapfile, src, dst):
    """Annotate every ISIL file below src into dst (same relative layout)."""
    import io, contextlib
    for dp, _, files in os.walk(src):
        for fn in files:
            if not fn.endswith('.txt'):
                continue
            rel = os.path.relpath(os.path.join(dp, fn), src)
            target = os.path.join(dst, rel)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                annotate_cached(dll, mapfile, os.path.join(dp, fn))
            with open(target, 'w', encoding='utf-8') as fh:
                fh.write(buf.getvalue())


_PE = None
_NAMES = None


def annotate_cached(dll, mapfile, isil):
    global _PE, _NAMES
    if _PE is None:
        _PE = Pe(dll)
        with open(mapfile, encoding='utf-8') as fh:
            _NAMES = json.load(fh)
        _NAMES.update(KNOWN_NATIVE)
    call_re = re.compile(r'(?:call|jmp)\s+(?:near ptr\s+)?0*([0-9A-Fa-f]{9,})h|Call 0x([0-9A-Fa-f]+)')
    mem_re = re.compile(r'\[(?:0x)?([0-9A-Fa-f]{9,})h?\]')
    with open(isil, encoding='utf-8', errors='replace') as fh:
        for line in fh.read().split('\n'):
            notes = []
            for m in call_re.finditer(line):
                n = _NAMES.get(hex(int(m.group(1) or m.group(2), 16)))
                if n:
                    notes.append(f'-> {n}')
            for m in mem_re.finditer(line):
                c = fmt_const(_PE, int(m.group(1), 16))
                if c:
                    notes.append(f'[{m.group(1)}]={c}')
            print(line + ('    ; ' + ' '.join(notes) if notes else ''))


if __name__ == '__main__' and sys.argv[1] == 'annotate-dir':
    annotate_dir(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5])
