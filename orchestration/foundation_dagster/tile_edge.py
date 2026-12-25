"""The one rule of the tile edge's runtime manifest, for everyone who judges it: the asset's check (tile_manifest.py),
the tile Worker's deploy (scripts/deploy/worker_autodeploy.py), the quarter-hourly edge probe (infra/aws/edge-probe) and
the gate before an apply that may take an address away (`python tile_edge.py`). Standard library alone: each loads it by
its path.

A map reads the manifest, then each unit's tiles at the address the manifest names. So every address it names must be
one the contract's gateway serves, and a tile must answer there. 2026-12-22 the gateway moved and the old name was
deleted while the manifest still named it: every path answered and the map had no tiles.

An address moves in three landings, and the gate holds their order: the new `public_hostname` beside the old one in
`public_hostname_aliases`; the readdress (tile_lane.py `address`) and the manifest after it; the alias's removal.
"""

import json
import pathlib
import sys
import urllib.error
import urllib.request

CONFIG = pathlib.Path(__file__).resolve().parents[2] / "config"
CONNECTIONS = CONFIG / "r2-connections.contract.json"
GATEWAY = "vector_tile_gateway"
TILE = "/{z}/{x}/{y}"


def served_bases(gateway):
    """The addresses the gateway serves tiles under: its public hostname's first, then its aliases'."""
    return [f"https://{host}{gateway['request_path']['prefix']}/"
            for host in (gateway["public_hostname"], *gateway["public_hostname_aliases"])]


def tiles(gateway, manifest, read_on=None):
    """({unit: its proof tile's URL}, [what is wrong]) of a served `manifest`: every unit's tiles named at an address
    the gateway serves. `read_on`: the hostname to read them on instead of the one named."""
    units = manifest.get("publication_units") if isinstance(manifest, dict) else None
    if not isinstance(units, dict) or not units:
        return {}, ["the runtime manifest names no publication unit"]
    bases, urls, failures = served_bases(gateway), {}, []
    for unit, entry in sorted(units.items()):
        template = entry["source"]["tiles_url_template"]
        base = next((base for base in bases if template.startswith(base)), None)
        if base is None or not template.endswith(TILE):
            failures.append(f"unit {unit} names its tiles at {template}, not under {' or '.join(bases)}")
            continue
        at = f"https://{read_on}{gateway['request_path']['prefix']}/" if read_on else base
        urls[unit] = at + template[len(base):-len(TILE)] + "/" + gateway["proof_tile"]
    return urls, failures


def refusal(gateway, status, manifest):
    """Why an apply of this contract may not go: the manifest served now names an address it would no longer serve, or
    is not where the contract says. None when it may, and when the edge gave no answer (it may be what the apply mends)."""
    if status == 404:
        return (f"the serving gateway has no {gateway['runtime_manifest']['path']}: an address opens beside the old one "
                "(public_hostname_aliases) before the old one goes")
    if status != 200:
        return None
    _, failures = tiles(gateway, manifest)
    return "; ".join(failures) or None


def get(url, user_agent, timeout=20):
    """(status, body) of a GET; status 0 when nothing answered."""
    request = urllib.request.Request(url, headers={"User-Agent": user_agent, "Cache-Control": "no-cache"})
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, b""
    except OSError:
        return 0, b""


def document(body):
    try:
        return json.loads(body)
    except ValueError:
        return None


def main():
    connections = json.loads(CONNECTIONS.read_text(encoding="utf-8"))
    doors = json.loads((CONFIG / "cdn-front-door.contract.json").read_text(encoding="utf-8"))["doors"]
    gateway = connections[GATEWAY]
    # Read behind the front door: its name outlives a public address.
    origin = next(door["origin_hostname"] for door in doors.values() if door.get("gateway") == GATEWAY)
    status, body = get(f"https://{origin}{gateway['runtime_manifest']['path']}",
                       connections["by_pnu_section_packs"]["edge_probe"]["user_agent"])
    why = refusal(gateway, status, document(body))
    print(f"tile-edge: {'refused: ' + why if why else f'the manifest ({status}) names no address this contract drops'}")
    return 1 if why else 0


if __name__ == "__main__":
    sys.exit(main())
