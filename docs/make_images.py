"""Render README images (banner, how-it-works) in the app's industrial blueprint theme."""
import sys, math
from PIL import Image, ImageDraw, ImageFont, ImageFilter

OUT = sys.argv[1]
S = 2  # supersampling

BG = (13, 16, 20)
PANEL = (20, 24, 30)
CARD = (27, 32, 40)
BORDER = (48, 57, 70)
TEXT = (230, 234, 240)
MUTED = (150, 160, 175)
FAINT = (100, 110, 125)
BTC = (247, 147, 26)
AMBER = (255, 196, 60)
RUST = (214, 96, 52)
OK = (52, 199, 150)
BAD = (240, 80, 80)
STEEL = (120, 150, 180)
BP_BG = (12, 28, 44)
BP_OPEN = (16, 38, 60)
BP_LINE = (28, 58, 88)
BP_LINE_HI = (40, 80, 118)
MACH = (30, 40, 54)

F = "C:/Windows/Fonts/"
def font(name, size):
    return ImageFont.truetype(F + name, int(size * S))
BOLD = "segoeuib.ttf"
SEMI = "seguisb.ttf"
REG = "segoeui.ttf"
SYM = "seguisym.ttf"

def lerp(a, b, t):
    t = max(0.0, min(1.0, t))
    return tuple(int(round(a[i] + (b[i] - a[i]) * t)) for i in range(3))

def heat(u):
    return lerp(OK, AMBER, u / 0.75) if u < 0.75 else lerp(AMBER, BAD, (u - 0.75) / 0.25)

def s(v):
    return int(round(v * S))

def finish(img, w, h, path, r=18):
    img = img.resize((w, h), Image.LANCZOS)
    m = Image.new("L", (w, h), 0)
    ImageDraw.Draw(m).rounded_rectangle([0, 0, w - 1, h - 1], r, fill=255)
    out = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    out.paste(img, (0, 0), m)
    ImageDraw.Draw(out).rounded_rectangle([0, 0, w - 1, h - 1], r, outline=BORDER + (255,), width=2)
    out.save(path)

def hazard(d, box, a=BTC, b=BG, w=14):
    x0, y0, x1, y1 = box
    d.rectangle(box, fill=b)
    h = y1 - y0
    x = x0 - h
    while x < x1:
        d.polygon([(x, y1), (x + w, y1), (x + w + h, y0), (x + h, y0)], fill=a)
        x += 2 * w

def hexagon(d, c, r, fill):
    pts = [(c[0] + r * math.cos(math.pi / 3 * i + math.pi / 6), c[1] + r * math.sin(math.pi / 3 * i + math.pi / 6)) for i in range(6)]
    d.polygon(pts, fill=fill)

def logo(d, c, size):
    hexagon(d, c, size * 0.5, BTC)
    hexagon(d, c, size * 0.42, lerp(BTC, AMBER, 0.35))
    cell = size * 0.15
    for y in (-1, 0, 1):
        for x in (-1, 0, 1):
            cx, cy = c[0] + x * cell * 1.15, c[1] + y * cell * 1.15
            h = cell * 0.45
            d.rounded_rectangle([cx - h, cy - h, cx + h, cy + h], radius=max(1, int(cell * 0.12)),
                                fill=(255, 255, 255) if (x, y) == (0, 0) else BG)

def spaced(t):
    return "\u200a".join(t)

def chip(d, xy, text, col, f):
    x, y = xy
    tw = d.textlength(text, font=f)
    box = [x, y, x + tw + s(26), y + s(30)]
    d.rounded_rectangle(box, radius=s(15), fill=lerp(BG, col, 0.13), outline=lerp(BG, col, 0.55), width=S)
    d.text((x + s(13), y + s(15)), text, font=f, fill=col, anchor="lm")
    return box[2]

# ---------------------------------------------------------------- mini factory (blueprint)
def chevron(d, c, dirv, size, col, w):
    dx, dy = dirv
    nx, ny = -dy, dx
    tip = (c[0] + dx * size * 0.45, c[1] + dy * size * 0.45)
    a = (tip[0] - dx * size * 0.5 + nx * size * 0.5, tip[1] - dy * size * 0.5 + ny * size * 0.5)
    b = (tip[0] - dx * size * 0.5 - nx * size * 0.5, tip[1] - dy * size * 0.5 - ny * size * 0.5)
    d.line([a, tip, b], fill=col, width=w, joint="curve")

def blueprint(img, box, cell, items, belts, splitters, title=True):
    d = ImageDraw.Draw(img)
    x0, y0, x1, y1 = box
    d.rectangle(box, fill=BP_BG)
    cols = int((x1 - x0) / cell)
    rows = int((y1 - y0) / cell)
    for i in range(cols + 1):
        x = x0 + i * cell
        d.line([(x, y0), (x, y1)], fill=BP_LINE_HI if i % 5 == 0 else BP_LINE, width=S if i % 5 == 0 else 1)
    for j in range(rows + 1):
        y = y0 + j * cell
        d.line([(x0, y), (x1, y)], fill=BP_LINE_HI if j % 5 == 0 else BP_LINE, width=S if j % 5 == 0 else 1)
    def r(gx, gy, w=1, h=1, inset=0.0):
        return [x0 + gx * cell + inset * cell, y0 + gy * cell + inset * cell,
                x0 + (gx + w) * cell - inset * cell, y0 + (gy + h) * cell - inset * cell]
    dirs = {">": (1, 0), "<": (-1, 0), "v": (0, 1), "^": (0, -1)}
    for gx, gy, ch, u in belts:
        d.rectangle(r(gx, gy, inset=0.12), fill=(30, 42, 56))
        rr = r(gx, gy)
        c = ((rr[0] + rr[2]) / 2, (rr[1] + rr[3]) / 2)
        chevron(d, c, dirs[ch], cell * 0.55, lerp((70, 90, 110), AMBER, math.sqrt(u)), max(2, int(cell * 0.09)))
    for gx, gy, col in splitters:
        rr = r(gx, gy)
        d.rectangle(r(gx, gy, inset=0.1), fill=(30, 42, 56))
        c = ((rr[0] + rr[2]) / 2, (rr[1] + rr[3]) / 2)
        q = cell * 0.36
        d.polygon([(c[0], c[1] - q), (c[0] + q, c[1]), (c[0], c[1] + q), (c[0] - q, c[1])], fill=col, outline=col)
    fl = font(BOLD, cell / S * 0.75)
    fs = font(SEMI, cell / S * 0.36)
    for it in items:
        kind, gx, gy, w, h = it[:5]
        rr = r(gx, gy, w, h, inset=0.08)
        rad = int(cell * 0.18)
        if kind == "crane":
            d.rounded_rectangle(rr, radius=rad, fill=lerp(MACH, BTC, 0.22), outline=BTC, width=S)
            c = ((rr[0] + rr[2]) / 2, (rr[1] + rr[3]) / 2)
            q = min(rr[2] - rr[0], rr[3] - rr[1]) * 0.32
            d.line([(c[0] - q, c[1] - q * 0.6), (c[0] + q, c[1] - q * 0.6)], fill=BTC, width=max(3, int(cell * 0.12)))
            d.line([(c[0], c[1] - q * 0.6), (c[0], c[1] + q * 0.35)], fill=TEXT, width=max(2, int(cell * 0.06)))
            rc = q * 0.22
            d.ellipse([c[0] - rc, c[1] + q * 0.55 - rc, c[0] + rc, c[1] + q * 0.55 + rc], outline=TEXT, width=max(2, int(cell * 0.07)))
        elif kind == "seller":
            d.rounded_rectangle(rr, radius=rad, fill=lerp(MACH, OK, 0.22), outline=OK, width=S)
            c = ((rr[0] + rr[2]) / 2, (rr[1] + rr[3]) / 2)
            q = min(rr[2] - rr[0], rr[3] - rr[1]) * 0.3
            d.ellipse([c[0] - q, c[1] - q, c[0] + q, c[1] + q], fill=lerp(MACH, OK, 0.35), outline=OK, width=S)
            d.text(c, "\u20bf", font=font(BOLD, cell / S * 0.62), fill=OK, anchor="mm")
        else:
            u = it[5]
            col = heat(u)
            d.rounded_rectangle(rr, radius=rad, fill=lerp(MACH, col, 0.30), outline=col, width=S)
            d.rectangle([rr[0] + cell * 0.15, rr[1] + cell * 0.12, rr[2] - cell * 0.15, rr[1] + cell * 0.12 + max(2, cell * 0.14)], fill=col)
            c = ((rr[0] + rr[2]) / 2, (rr[1] + rr[3]) / 2)
            d.text((c[0], c[1] - cell * 0.08), it[6], font=fl, fill=TEXT, anchor="mm")
            d.text((c[0], rr[3] - cell * 0.16), f"{int(u * 100)}%", font=fs, fill=lerp(TEXT, BG, 0.25), anchor="mb")
            # output marker (east)
            ox = rr[2]
            oy = c[1]
            q = cell * 0.22
            d.polygon([(ox + q * 0.9, oy), (ox, oy - q), (ox, oy + q)], fill=BTC)

def factory_art(img, box, cell):
    """A small generic factory (crane -> bank of machines -> next stage -> seller)."""
    belts = []
    # crane outputs going down then along
    for gy in range(3, 6):
        belts.append((3, gy, "v", 0.8))
        belts.append((10, gy, "v", 0.8))
    for gx in range(4, 10):
        belts.append((gx, 6, "<", 0.85))
    belts.append((3, 6, "v", 0.9))
    for gy in range(7, 14):
        belts.append((3, gy, "v", 0.9))
    # stage 1 bank outputs collect at x=8
    for gy in range(8, 15):
        belts.append((8, gy, "v", 0.7))
    for gx in range(9, 13):
        belts.append((gx, 15, ">", 0.7))
    for gy in range(9, 15):
        belts.append((15, gy, "v", 0.6))
    for gx in range(16, 19):
        belts.append((gx, 15, ">", 0.6))
    splitters = [(3, 8, STEEL), (3, 11, STEEL), (3, 14, (160, 120, 240))]
    items = [
        ("crane", 2, 1, 3, 2),
        ("crane", 9, 1, 3, 2),
        ("machine", 4, 7, 2, 2, 0.88, "R"),
        ("machine", 4, 10, 2, 2, 0.86, "R"),
        ("machine", 4, 13, 2, 2, 0.84, "R"),
        ("machine", 13, 8, 2, 2, 0.97, "E"),
        ("machine", 13, 11, 2, 2, 0.62, "I"),
        ("machine", 16, 11, 2, 2, 0.58, "I"),
        ("seller", 19, 14, 2, 2),
    ]
    blueprint(img, box, cell, items, belts, splitters)

# ----------------------------------------------------------------- banner
def banner():
    W, H = 1600, 480
    img = Image.new("RGB", (s(W), s(H)), BG)
    # right: blueprint art panel
    art = [s(900), s(0), s(W), s(H)]
    factory_art(img, art, s(26))
    # fade the art into the background on its left edge
    fade = Image.new("L", img.size, 0)
    fd = ImageDraw.Draw(fade)
    for i in range(s(260)):
        a = int(255 * (1 - i / s(260)) ** 1.6)
        fd.line([(s(900) + i, 0), (s(900) + i, s(H))], fill=a)
    fd.rectangle([0, 0, s(900), s(H)], fill=255)
    img.paste(Image.new("RGB", img.size, BG), (0, 0), fade)
    # soft orange glow behind the title
    glow = Image.new("RGB", img.size, (0, 0, 0))
    ImageDraw.Draw(glow).ellipse([s(-120), s(60), s(620), s(460)], fill=(70, 38, 6))
    glow = glow.filter(ImageFilter.GaussianBlur(s(90)))
    img = Image.composite(glow, img, glow.convert("L").point(lambda v: min(150, v * 3)))
    d = ImageDraw.Draw(img)
    # title block
    logo(d, (s(118), s(150)), s(92))
    d.text((s(186), s(118)), spaced("LOST BITCOIN"), font=font(BOLD, 20), fill=BTC, anchor="lt")
    d.text((s(184), s(140)), "Factory Planner", font=font(BOLD, 60), fill=TEXT, anchor="lt")
    d.text((s(76), s(236)), "Spoiler-free optimal factory layouts for Lost Bitcoin,", font=font(REG, 24), fill=MUTED, anchor="lt")
    d.text((s(76), s(268)), "measured with an exact port of the game's factory simulation.", font=font(REG, 24), fill=MUTED, anchor="lt")
    fc = font(SEMI, 15)
    x = s(76)
    for t, c in [("Exact simulation", BTC), ("Spoiler-safe", OK), ("Save import", STEEL), ("GUI + CLI", AMBER)]:
        x = chip(d, (x, s(330)), t, c, fc) + s(10)
    # hazard strip
    hazard(d, [0, s(H - 10), s(W), s(H)], a=lerp(BG, BTC, 0.85), b=BG, w=s(14))
    finish(img, W, H, OUT + "/banner.png")

# ----------------------------------------------------------------- how it works
def how():
    W, H = 1600, 560
    img = Image.new("RGB", (s(W), s(H)), BG)
    d = ImageDraw.Draw(img)
    hazard(d, [0, 0, s(W), s(8)], a=lerp(BG, BTC, 0.85), b=BG, w=s(14))
    d.rectangle([s(60), s(62), s(64), s(86)], fill=BTC)
    d.text((s(78), s(74)), spaced("HOW IT WORKS"), font=font(BOLD, 20), fill=MUTED, anchor="lm")
    steps = [
        ("Read your save", ["Upgrades, coins, price level", "Every placed building", "Measured crane & drone rates"], STEEL),
        ("Spoiler filter", ["Rebuilds the unlock graph", "Keeps only what you own", "+ next-step unlocks (optional)"], OK),
        ("Plan & lay out", ["Ratios per processing chain", "Cranes, filters, drones", "Placement + A* belt routing"], AMBER),
        ("Simulate & explain", ["Exact factory sim, 60 fps", "Income, throughput, backlog", "Bottleneck + best next upgrade"], BTC),
    ]
    cw, ch, gap = 330, 330, 46
    x0 = (W - (4 * cw + 3 * gap)) // 2
    y0 = 130
    ft = font(BOLD, 24)
    fb = font(REG, 17)
    fn = font(BOLD, 22)
    for i, (title, lines, col) in enumerate(steps):
        x = x0 + i * (cw + gap)
        box = [s(x), s(y0), s(x + cw), s(y0 + ch)]
        d.rounded_rectangle(box, radius=s(10), fill=CARD, outline=BORDER, width=S)
        d.rectangle([s(x + 1), s(y0 + 22), s(x + 5), s(y0 + ch - 22)], fill=col)
        # number badge
        hexagon(d, (s(x + 56), s(y0 + 62)), s(30), col)
        d.text((s(x + 56), s(y0 + 62)), str(i + 1), font=fn, fill=BG, anchor="mm")
        d.text((s(x + 30), s(y0 + 120)), title, font=ft, fill=TEXT, anchor="lt")
        for k, l in enumerate(lines):
            yy = y0 + 172 + k * 40
            d.rectangle([s(x + 32), s(yy + 7), s(x + 38), s(yy + 13)], fill=col)
            d.text((s(x + 50), s(yy)), l, font=fb, fill=MUTED, anchor="lt")
        if i < 3:
            ax = x + cw + 8
            ay = y0 + ch // 2
            for k in range(3):
                chevron(d, (s(ax + 6 + k * 11), s(ay)), (1, 0), s(16), lerp(BORDER, BTC, 0.4 + 0.3 * k), s(3))
    d.text((s(W / 2), s(y0 + ch + 44)), "Nothing beyond your next unlock is ever shown: not in the UI, the logs, the JSON or the layout.",
           font=font(REG, 17), fill=FAINT, anchor="mm")
    finish(img, W, H, OUT + "/how-it-works.png")

banner()
how()
print("ok")
