"""Télécharge les plugins officiels à livrer avec Heim, empreinte vérifiée.

    python3 packaging/bundle_plugins.py aarch64-linux <dossier>

Le dossier contient ensuite <id>/heim-plugin.json et <id>/plugin : posé à côté du programme de
Heim sous le nom « plugins », il sert à la première installation, sans Internet.
"""

import hashlib
import json
import pathlib
import sys
import urllib.request

STORE = "https://raw.githubusercontent.com/rokals/heim-plugins/main/store.json"


def get(url):
    with urllib.request.urlopen(url, timeout=60) as r:
        return r.read()


machine, out = sys.argv[1], pathlib.Path(sys.argv[2])
wanted = [p for p in json.loads(get(STORE))["plugins"] if p.get("preinstalled")]
assert wanted, "aucun plugin à livrer dans le store"
for p in wanted:
    raw = get(p["manifest_url"])
    m = json.loads(raw)
    b = m["binaries"][machine]
    program = get(b["url"])
    assert hashlib.sha256(program).hexdigest() == b["sha256"], f"{m['id']} : empreinte fausse"
    d = out / m["id"]
    d.mkdir(parents=True, exist_ok=True)
    (d / "heim-plugin.json").write_bytes(raw)
    (d / "plugin").write_bytes(program)
    (d / "plugin").chmod(0o755)
    print(f"{m['id']} {m['version']} ({len(program) // 1024} Ko)")
