#!/usr/bin/env python3
"""Ekstraksi konstanta harmonik EOT20 (DGFI-TUM) di satu titik -> JSON HarmonicSet
untuk shoreline-acq (tide.provider.type = "harmonic").

EOT20 gratis/terbuka: https://doi.org/10.17882/79489 (SEANOE). Unduh, ekstrak
ocean_tides/*.nc, lalu:

    pip install h5py numpy
    python eot20_point.py --dir ocean_tides --lon 111.548 --lat -6.63276 \
        --name "RMBG Rembang" -o konstanta_rembang.json

Interpolasi: bilinear pada komponen kompleks (real, imag) dari sel laut yang
valid di 2x2 tetangga; jika titik berada di sel darat model, dipakai sel laut
terdekat dalam radius --max-km dan jaraknya dicatat.
"""
import argparse, glob, json, math, os, sys

import h5py
import numpy as np


def read(path):
    f = h5py.File(path, "r")
    lat = f["lat"][:]
    lon = f["lon"][:]
    re = f["real"][:]
    im = f["imag"][:]
    amp = f["amplitude"][:]
    ph = f["phase"][:]
    return lat, lon, re, im, amp, ph


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", required=True, help="folder berisi *_ocean_eot20.nc")
    ap.add_argument("--lon", type=float, required=True)
    ap.add_argument("--lat", type=float, required=True)
    ap.add_argument("--name", default="titik")
    ap.add_argument("--max-km", type=float, default=30.0)
    ap.add_argument("-o", "--output", required=True)
    a = ap.parse_args()

    files = sorted(glob.glob(os.path.join(a.dir, "*_ocean_eot20.nc")))
    if not files:
        sys.exit("tidak ada file *_ocean_eot20.nc di " + a.dir)
    cons, notes = [], []
    lon_q = a.lon % 360.0
    for path in files:
        name = os.path.basename(path).split("_")[0].upper()
        lat, lon, re, im, amp, ph = read(path)
        dlat, dlon = lat[1] - lat[0], lon[1] - lon[0]
        i = int(math.floor((a.lat - lat[0]) / dlat))
        j = int(math.floor((lon_q - lon[0]) / dlon))
        # konvensi: real = A cos(g), imag = A sin(g)? cek pada sel valid
        valid = lambda ii, jj: 0 <= ii < len(lat) and 0 <= jj < len(lon) and amp[ii, jj] > 0 and np.isfinite(amp[ii, jj])
        wsum, zr, zi, used = 0.0, 0.0, 0.0, []
        for ii, jj in [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)]:
            if valid(ii, jj):
                wy = 1 - abs(a.lat - lat[ii]) / abs(dlat)
                wx = 1 - abs(lon_q - lon[jj]) / abs(dlon)
                w = max(wy, 0) * max(wx, 0)
                zr += w * re[ii, jj]
                zi += w * im[ii, jj]
                wsum += w
                used.append((ii, jj))
        method = "bilinear"
        if wsum == 0:
            best = None
            r = int(math.ceil(a.max_km / 111.0 / abs(dlat))) + 1
            for ii in range(i - r, i + r + 2):
                for jj in range(j - r, j + r + 2):
                    if valid(ii, jj):
                        dk = 111.0 * math.hypot(lat[ii] - a.lat, (lon[jj] - lon_q) * math.cos(math.radians(a.lat)))
                        if dk <= a.max_km and (best is None or dk < best[0]):
                            best = (dk, ii, jj)
            if best is None:
                sys.exit(f"{name}: tidak ada sel laut EOT20 dalam {a.max_km} km")
            _, ii, jj = best
            zr, zi, wsum = re[ii, jj], im[ii, jj], 1.0
            method = f"sel laut terdekat ({best[0]:.1f} km)"
            used = [(ii, jj)]
        zr, zi = zr / wsum, zi / wsum
        # tentukan tanda fase dari sel yang dipakai
        ii, jj = used[0]
        g_ref = ph[ii, jj]
        g_pos = math.degrees(math.atan2(im[ii, jj], re[ii, jj])) % 360
        sign = 1.0 if abs(((g_pos - g_ref + 180) % 360) - 180) < 1 else -1.0
        A = math.hypot(zr, zi) / 100.0  # cm -> m
        g = math.degrees(math.atan2(sign * zi, zr)) % 360
        cons.append({"name": name, "amplitude_m": round(A, 5), "phase_deg": round(g, 3)})
        notes.append(f"{name}: {method}")
    out = {
        "source": f"EOT20 (DGFI-TUM, doi:10.17882/79489) di lon {a.lon}, lat {a.lat} ({a.name})",
        "lat": a.lat,
        "lon": a.lon,
        "z0_m": 0.0,
        "constituents": cons,
        "notes": notes,
    }
    with open(a.output, "w") as f:
        json.dump(out, f, indent=2)
    for c in sorted(cons, key=lambda c: -c["amplitude_m"]):
        print(f'{c["name"]:>4}  A={c["amplitude_m"]*100:6.2f} cm  g={c["phase_deg"]:7.2f}°')
    print("->", a.output, "|", notes[0])


if __name__ == "__main__":
    main()
