#!/usr/bin/env bash
# Lataris Miner's launcher icon is the brand's mark on the miner tone, the key-tag red tile (docs/ANDROID.md,
# "Lataris Miner"; brand/tools/make_marks.py TONES), checked in the source tree, so the Tauri default (the yellow and
# teal rings, the Android robot) cannot come back unseen, and so the icon cannot become the wallet's (a phone with both
# apps must show two icons at a glance). The same checks as apps/mobile/scripts/icons_test.sh, on the miner's files:
# - the adaptive icon (res/mipmap-anydpi-v26/ic_launcher.xml and ic_launcher_round.xml) has a background, a
#   foreground and a monochrome layer, each pointing at a resource that exists in every density;
# - every density (mdpi to xxxhdpi) has ic_launcher.png and ic_launcher_round.png at 48, 72, 96, 144 and 192 px, and
#   ic_launcher_foreground.png and ic_launcher_monochrome.png at 108, 162, 216, 324 and 432 px (108 dp);
# - every opaque pixel of a launcher icon is on the line between the miner tone's ground and plate colours (its maskable
#   icon's own), and the ground is not the wallet's, a foreground layer is the plate's colour alone, and no pixel of a layer lies outside the 66 dp
#   safe circle, where no launcher's mask cuts;
# - the monochrome layer has the foreground's alpha; the background is the ground colour; the manifest's icon and
#   roundIcon name the adaptive icon; Tauri's vector icons are gone; src-tauri/icons/icon.png is the miner's tile (the legacy icon's colours), not the wallet's.
# Runs in a few seconds, without the SDK and without a browser:  apps/miner/scripts/icons_test.sh
# brand/tools/export.sh --android writes these files from brand/logo/.
set -euo pipefail
root="$(cd "$(dirname "$0")/../../.." && pwd)"
exec python3 -I - "$root" <<'PY'
import glob, json, math, os, re, struct, sys, xml.etree.ElementTree as ET, zlib

root = sys.argv[1]
mobile = f"{root}/apps/miner/src-tauri"
res = f"{mobile}/gen/android/app/src/main/res"
android = "{http://schemas.android.com/apk/res/android}"
# density: (launcher icon px = 48 dp, adaptive layer px = 108 dp)
densities = {"mdpi": (48, 108), "hdpi": (72, 162), "xhdpi": (96, 216), "xxhdpi": (144, 324), "xxxhdpi": (192, 432)}
SAFE_DP, LAYER_DP = 66, 108
failures = []


def fail(msg):
    failures.append(msg)
    print(f"FAIL: {msg}", file=sys.stderr)


def rel(path):
    return os.path.relpath(path, root)


def read_png(path):
    """(width, height, RGBA bytes) of an 8-bit RGB or RGBA PNG that is not interlaced."""
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos, idat, head = 8, b"", None
    while pos < len(data):
        n, kind = struct.unpack(">I4s", data[pos : pos + 8])
        body = data[pos + 8 : pos + 8 + n]
        pos += 12 + n
        if kind == b"IHDR":
            head = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
    w, h, depth, ctype, _, _, interlace = head
    if depth != 8 or ctype not in (2, 6) or interlace != 0:
        raise ValueError(f"not an 8-bit RGB or RGBA PNG without interlacing (depth {depth}, colour type {ctype})")
    bpp = 4 if ctype == 6 else 3
    stride = w * bpp
    raw = zlib.decompress(idat)
    out = bytearray()
    prev = bytearray(stride)
    pos = 0
    for _ in range(h):
        ft = raw[pos]
        line = bytearray(raw[pos + 1 : pos + 1 + stride])
        pos += 1 + stride
        if ft == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 255
        elif ft == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 255
        elif ft == 3:
            for i in range(stride):
                left = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 255
        elif ft == 4:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else (b if pb <= pc else c))) & 255
        elif ft != 0:
            raise ValueError(f"filter type {ft}")
        out += line
        prev = line
    if bpp == 3:
        rgba = bytearray(w * h * 4)
        rgba[0::4], rgba[1::4], rgba[2::4], rgba[3::4] = out[0::3], out[1::3], out[2::3], b"\xff" * (w * h)
        out = rgba
    return w, h, bytes(out)


def colours(pix, opaque_only=False):
    """The distinct (r, g, b) of the pixels that are not clear."""
    seen = set()
    for v in set(memoryview(pix).cast("I")):
        r, g, b, a = v.to_bytes(4, sys.byteorder)
        if a:
            seen.add((r, g, b))
    return seen


def brand_colours():
    svg = open(f"{root}/brand/logo/lataris-app-icon-miner-maskable.svg").read()
    ground = re.search(r'<rect[^>]* fill="#([0-9A-Fa-f]{6})"', svg)
    plate = re.search(r'<path fill="#([0-9A-Fa-f]{6})"', svg)
    if not ground or not plate:
        raise SystemExit("FAIL: brand/logo/lataris-app-icon-miner-maskable.svg has no ground rect or plate path colour")
    return [tuple(int(h[i : i + 2], 16) for i in (0, 2, 4)) for h in (ground.group(1), plate.group(1))]


ground, plate = brand_colours()
hexc = lambda c: "#%02X%02X%02X" % c


def on_brand_line(c):
    """The colour is the ground, the plate or a blend of the two (an antialiased edge)."""
    ts = [(c[i] - ground[i]) / (plate[i] - ground[i]) for i in range(3) if plate[i] != ground[i]]
    return max(ts) - min(ts) <= 0.03 and min(ts) >= -0.02 and max(ts) <= 1.02


def load(path, w, h):
    if not os.path.isfile(path):
        fail(f"{rel(path)} is missing")
        return None
    try:
        pw, ph, pix = read_png(path)
    except (ValueError, zlib.error, struct.error) as e:
        fail(f"{rel(path)}: {e}")
        return None
    if (pw, ph) != (w, h):
        fail(f"{rel(path)} is {pw}x{ph} px, not {w}x{h}")
        return None
    return pix


def alpha_at(pix, w, x, y):
    return pix[(y * w + x) * 4 + 3]


def corners(pix, w):
    return [alpha_at(pix, w, x, y) for x in (0, w - 1) for y in (0, w - 1)]


def check_tile(path, px, circle):
    """ic_launcher.png: the app icon on a full-bleed tile; ic_launcher_round.png: the same in a circle."""
    pix = load(path, px, px)
    if pix is None:
        return
    for c in colours(pix):
        if not on_brand_line(c):
            fail(f"{rel(path)} has the colour {hexc(c)}, which is not between the brand's ground {hexc(ground)} and plate {hexc(plate)}")
            return
    px32 = list(memoryview(pix).cast("I"))
    dark = sum(1 for v in px32 if v.to_bytes(4, sys.byteorder)[:3] == bytes(ground))
    light = sum(1 for v in px32 if v.to_bytes(4, sys.byteorder)[:3] == bytes(plate))
    if dark < px * px * 0.05 or light < px * px * 0.05:
        fail(f"{rel(path)} does not show the brand's plate on its ground ({dark} ground and {light} plate pixels)")
    if circle:
        if any(corners(pix, px)) or alpha_at(pix, px, px // 2, px // 2) != 255:
            fail(f"{rel(path)} is not a circle: its corners are not clear")
    elif corners(pix, px) != [255] * 4 or tuple(pix[:3]) != ground:
        fail(f"{rel(path)} is not a full-bleed tile of the ground colour")


def alpha_of(pix):
    return pix[3::4]


def check_layer(path, size, colour, exact=None):
    """An adaptive icon's foreground or monochrome layer: 108 dp, nothing outside the 66 dp safe circle."""
    pix = load(path, size, size)
    if pix is None:
        return None
    cs = colours(pix)
    if colour is not None and cs != {colour}:
        fail(f"{rel(path)} has the colours {sorted(hexc(c) for c in cs)}, not the plate's {hexc(colour)} alone")
    if colour is None and len(cs) != 1:
        fail(f"{rel(path)} is not one colour with an alpha: {sorted(hexc(c) for c in cs)}")
    alpha = alpha_of(pix)
    if sum(1 for a in alpha if a == 255) < size * size * 0.05:
        fail(f"{rel(path)} is nearly empty")
    r = SAFE_DP / LAYER_DP * size / 2 + 0.01
    c = size / 2
    for i, a in enumerate(alpha):
        if a:
            x, y = i % size, i // size
            # the distance from the centre to the nearest point of this pixel
            if math.hypot(max(abs(x + 0.5 - c) - 0.5, 0), max(abs(y + 0.5 - c) - 0.5, 0)) > r:
                fail(f"{rel(path)} has a pixel at ({x}, {y}) outside the {SAFE_DP} dp safe circle (radius {r:.1f} px)")
                break
    return alpha


# --- the density folders ---------------------------------------------------------------------------------------
want = {"ic_launcher.png", "ic_launcher_round.png", "ic_launcher_foreground.png", "ic_launcher_monochrome.png"}
for name, (px, layer) in densities.items():
    d = f"{res}/mipmap-{name}"
    have = {os.path.basename(p) for p in glob.glob(f"{d}/ic_launcher*")}
    if have != want:
        fail(f"{rel(d)} holds {sorted(have)}, not {sorted(want)}")
    check_tile(f"{d}/ic_launcher.png", px, circle=False)
    check_tile(f"{d}/ic_launcher_round.png", px, circle=True)
    fg = check_layer(f"{d}/ic_launcher_foreground.png", layer, plate)
    mono = check_layer(f"{d}/ic_launcher_monochrome.png", layer, None)
    if fg is not None and mono is not None and fg != mono:
        fail(f"{rel(d)}: the monochrome layer's alpha is not the foreground's")
other = [p for p in glob.glob(f"{res}/mipmap-*/ic_launcher*") if not re.search(r"/mipmap-(m|h|xh|xxh|xxxh)dpi/|/mipmap-anydpi-v26/", p)]
if other:
    fail(f"launcher files in other folders: {sorted(rel(p) for p in other)}")

# --- the adaptive icon -----------------------------------------------------------------------------------------
def resource(ref):
    """The files an @type/name reference stands for: every density's PNG, or the one XML."""
    m = re.fullmatch(r"@(mipmap|drawable)/(\w+)", ref)
    if not m:
        return None
    kind, name = m.groups()
    if kind == "mipmap":
        return [f"{res}/mipmap-{d}/{name}.png" for d in densities]
    return [f"{res}/drawable/{name}.xml"]


for icon in ("ic_launcher", "ic_launcher_round"):
    path = f"{res}/mipmap-anydpi-v26/{icon}.xml"
    if not os.path.isfile(path):
        fail(f"{rel(path)} is missing: Android 8 and newer would draw the legacy icon")
        continue
    tree = ET.parse(path).getroot()
    if tree.tag != "adaptive-icon":
        fail(f"{rel(path)} is not an <adaptive-icon>")
    layers = {child.tag: child.get(android + "drawable") for child in tree}
    for layer in ("background", "foreground", "monochrome"):
        ref = layers.get(layer)
        files = resource(ref) if ref else None
        if not files:
            fail(f"{rel(path)} has no <{layer}> with an @drawable or @mipmap resource")
        elif not all(os.path.isfile(f) for f in files):
            fail(f"{rel(path)}: <{layer}> names {ref}, which is not there in every density")
    if layers.get("foreground") != "@mipmap/ic_launcher_foreground" or layers.get("monochrome") != "@mipmap/ic_launcher_monochrome":
        fail(f"{rel(path)} does not use ic_launcher_foreground and ic_launcher_monochrome")

bg = f"{res}/drawable/ic_launcher_background.xml"
if os.path.isfile(bg):
    fills = re.findall(r'android:fillColor="(#[0-9A-Fa-f]+)"', open(bg).read())
    if fills != [hexc(ground)] or "gradient" in open(bg).read():
        fail(f"{rel(bg)} is not the plain ground colour {hexc(ground)} (fills: {fills})")
else:
    fail(f"{rel(bg)} is missing")
for p in glob.glob(f"{res}/drawable*/ic_launcher*"):
    if p != bg:
        fail(f"{rel(p)}: a vector icon of the Tauri template (the Android robot) is still in the resources")

# --- the manifest and Tauri's icon -----------------------------------------------------------------------------
manifest = open(f"{res}/../AndroidManifest.xml").read()
for attr, ref in (("icon", "@mipmap/ic_launcher"), ("roundIcon", "@mipmap/ic_launcher_round")):
    if f'android:{attr}="{ref}"' not in manifest:
        fail(f'AndroidManifest.xml does not set android:{attr}="{ref}"')

conf = json.load(open(f"{mobile}/tauri.conf.json"))
if "icons/icon.png" not in conf["bundle"]["icon"]:
    fail("tauri.conf.json's bundle.icon does not name icons/icon.png")
icon = load(f"{mobile}/icons/icon.png", 512, 512)
if icon is not None:
    if tuple(icon[:3]) != ground:
        fail(f"apps/miner/src-tauri/icons/icon.png is not a full-bleed tile of the ground colour {hexc(ground)}: run brand/tools/export.sh --android")
    wallet = load(f"{root}/apps/mobile/src-tauri/icons/icon.png", 512, 512)
    if wallet is not None and icon[:3] == wallet[:3]:
        fail("the miner's icon has the wallet's ground colour: the two apps must be told apart at a glance")
wallet_bg = f"{root}/apps/mobile/src-tauri/gen/android/app/src/main/res/drawable/ic_launcher_background.xml"
if os.path.isfile(wallet_bg) and os.path.isfile(bg):
    if re.findall(r'android:fillColor="(#[0-9A-Fa-f]+)"', open(wallet_bg).read()) == re.findall(r'android:fillColor="(#[0-9A-Fa-f]+)"', open(bg).read()):
        fail("the miner's adaptive icon has the wallet's background colour")

if failures:
    print(f"{len(failures)} failure(s)", file=sys.stderr)
    sys.exit(1)
print("OK")
PY
