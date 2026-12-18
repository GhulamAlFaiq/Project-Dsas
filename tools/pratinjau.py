"""Pratinjau PNG hasil pengolahan final (untuk cek visual cepat, bukan peta laporan).

Pakai: python tools/pratinjau.py projects/rembang/output [faktor_perkecil]
Butuh: numpy, tifffile, pillow.
Hasil: <output>/pratinjau/*.png
"""
import json
import sys
from pathlib import Path

import numpy as np
import tifffile
from PIL import Image, ImageDraw

out = Path(sys.argv[1])
f = int(sys.argv[2]) if len(sys.argv) > 2 else 4
pv = out / "pratinjau"
pv.mkdir(exist_ok=True)
shorelines = json.loads((out / "state" / "shorelines.json").read_text())
COLORS = [(230, 25, 75), (60, 180, 75), (255, 225, 25), (0, 130, 200), (245, 130, 48),
          (145, 30, 180), (70, 240, 240), (240, 50, 230), (210, 245, 60), (250, 190, 212)]


def base_image(img_id):
    d = out / "citra" / img_id
    info = json.loads((d / "info.json").read_text())
    nd = tifffile.imread(d / f"{img_id}_ndwi.tif")[::f, ::f]
    v = np.clip((np.nan_to_num(nd, nan=-1.0) + 0.6) / 1.2, 0, 1)
    im = Image.fromarray((v * 255).astype(np.uint8)).convert("RGB")
    return im, info["grid"]


def to_px(g, x, y):
    return ((x - g["x0"]) / g["pixel_m"] / f, (g["y0"] - y) / g["pixel_m"] / f)


# satu gambar per tahun: NDWI + garis pantai tahun itu
for s in shorelines:
    im, g = base_image(s["image_id"])
    dr = ImageDraw.Draw(im)
    for line in s["lines"]:
        dr.line([to_px(g, *p) for p in line], fill=(255, 0, 0), width=2)
    im.save(pv / f"garis_{s['year']}.jpg", quality=85)

# semua tahun di atas citra acuan + transek berwarna LRR
ref = max(shorelines, key=lambda s: sum(len(l) for l in s["lines"]))
im, g = base_image(ref["image_id"])
dr = ImageDraw.Draw(im)
tr_path = out / "dsas" / "transek.json"
lrr = {}
tab = out / "state" / "table_07_transek_laju.json"
if tab.exists():
    t = json.loads(tab.read_text())
    ci = t["columns"].index("LRR_m_th")
    for r in t["rows"]:
        if isinstance(r[ci], (int, float)):
            lrr[r[0]] = r[ci]
if tr_path.exists():
    for t in json.loads(tr_path.read_text()):
        r = lrr.get(t["id"])
        if r is None:
            col = (120, 120, 120)
        elif r < 0:
            col = (255, int(255 * max(0, 1 + r / 3)), 0)
        else:
            col = (0, int(255 * max(0, 1 - r / 3)), 255)
        o, d, L = t["origin"], t["dir"], t["length_m"]
        dr.line([to_px(g, *o), to_px(g, o[0] + d[0] * L, o[1] + d[1] * L)], fill=col, width=1)
for i, s in enumerate(shorelines):
    for line in s["lines"]:
        dr.line([to_px(g, *p) for p in line], fill=COLORS[i % len(COLORS)], width=1)
im.save(pv / "semua_tahun_transek.jpg", quality=85)
print(f"pratinjau di {pv}")
