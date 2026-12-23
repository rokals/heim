#!/usr/bin/env python3
"""Fabrique l'index des fiches tuya-local (identifiant produit -> fichier) embarqué dans Heim.

    git clone --depth 1 https://github.com/make-all/tuya-local /tmp/tuya-local
    python3 tools/tuya_local_index.py /tmp/tuya-local

Heim ne garde que cet index (quelques dizaines de Ko) : la fiche d'un appareil est
téléchargée au besoin, à ce commit précis, puis gardée sur la box.
"""
import json
import pathlib
import subprocess
import sys

import yaml

repo = pathlib.Path(sys.argv[1])
devices = repo / "custom_components/tuya_local/devices"
commit = subprocess.check_output(["git", "-C", str(repo), "rev-parse", "HEAD"], text=True).strip()
products = {}
for f in sorted(devices.glob("*.yaml")):
    try:
        doc = yaml.safe_load(f.read_text(encoding="utf-8"))
    except Exception as e:  # une fiche cassée n'empêche pas les autres
        print(f"ignoré : {f.name} ({e})", file=sys.stderr)
        continue
    for p in (doc or {}).get("products") or []:
        pid = str(p.get("id", "")).strip()
        if pid and pid not in products:
            products[pid] = f.name
out = pathlib.Path(__file__).resolve().parent.parent / "assets/tuya-local/index.json"
out.write_text(
    json.dumps({"repo": "make-all/tuya-local", "commit": commit, "products": products},
               ensure_ascii=False, separators=(",", ":"), sort_keys=True),
    encoding="utf-8",
)
print(f"{len(products)} produits, commit {commit[:12]} -> {out}")
