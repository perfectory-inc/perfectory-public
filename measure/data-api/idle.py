"""The released data API asked nothing but its health, once with everything it does by itself and with parts of it off:
what each process holds, minute by minute."""
import json
import pathlib
import subprocess
import sys
import time
import urllib.request

import duckdb

MINUTES = 20
OUT = pathlib.Path(sys.argv[1])
BUNDLE = "/etc/ssl/certs/ca-certificates.crt"
STORE = {"FOUNDATION_PLATFORM_DATA_API_COPY_STORE": "bench-work", "FOUNDATION_PLATFORM_DATA_API_COPY_REGION": "ap-northeast-2",
         "FOUNDATION_PLATFORM_DATA_API_COPY_PREFIX": "serving/data-api/"}
# name -> its settings beyond the common ones.
KINDS = {
    "all": STORE,
    "no edition asked": {**STORE, "FOUNDATION_PLATFORM_DATA_API_SIDO": "99"},
    "no store": {},
    "all, one arena": {**STORE, "MALLOC_ARENA_MAX": "1"},
}


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout.strip()


def copies(directory):
    directory.mkdir(parents=True)
    with duckdb.connect(str(directory / "parcels.duckdb")) as copy:
        copy.execute("""
            CREATE TABLE parcel_codes (n INT); CREATE TABLE place_current (n INT); CREATE TABLE place_versions (n INT);
            CREATE TABLE place_of_code (n INT); CREATE TABLE road_addresses (n INT);
            CREATE TABLE region_moves (code VARCHAR, current_code VARCHAR, status VARCHAR);
            CREATE TABLE regions AS SELECT '9900000000' AS code, '가상도' AS name, '가상도' AS full_name, 36.5::DOUBLE AS lat,
              127.5::DOUBLE AS lon;""")
    (directory / "search.key").write_text("synthetic")
    (directory / "said-names.json").write_text(json.dumps({"names": {}}))
    run("chmod", "-R", "a+rwX", str(directory))


def held(process):
    status = pathlib.Path(f"/proc/{process}/status").read_text()
    return int(next(line for line in status.splitlines() if line.startswith("RssAnon")).split()[1])


def main():
    newest = run("python3", "scripts/deploy/aws-release-images.py", "--newest")
    images = {line.split()[0]: line.split()[-1] for line in newest.splitlines() if "arm64" in line}
    image = images["code-location"]
    print("image of", ", ".join(sorted(images)), flush=True)
    run("docker", "pull", "--quiet", image)
    processes = {}
    for at, (name, settings) in enumerate(KINDS.items()):
        directory = OUT / str(at)
        copies(directory)
        settings = {"FOUNDATION_PLATFORM_DATA_API_LISTEN": f"127.0.0.1:{8100 + at}", "FOUNDATION_PLATFORM_DATA_API_SEARCH_URL": "http://127.0.0.1:7700",
                    "FOUNDATION_PLATFORM_DATA_API_SERVING_DIR": "/srv/data-api", "FOUNDATION_PLATFORM_DATA_API_RELEASE": "bench",
                    "AWS_ACCESS_KEY_ID": "bench", "AWS_SECRET_ACCESS_KEY": "bench", **settings}
        run("docker", "run", "--detach", "--name", f"api{at}", "--network", "host", "--cpus", "0.5", "--memory", "4g",
            "--volume", f"{directory}:/srv/data-api", "--volume", f"{BUNDLE}:{BUNDLE}:ro",
            *(word for key, value in settings.items() for word in ("--env", f"{key}={value}")), image, "foundation-data-api")
        time.sleep(3)
        processes[name] = (at, int(run("docker", "inspect", "--format", "{{.State.Pid}}", f"api{at}")))
    first, began = {}, time.time()
    for turn in range(MINUTES * 4 + 1):
        for name, (at, process) in processes.items():
            with urllib.request.urlopen(f"http://127.0.0.1:{8100 + at}/v1/regions", timeout=5) as answer:
                assert answer.status == 200
        if turn == 4:
            first = {name: held(process) for name, (_, process) in processes.items()}
        if turn % 8 == 4:
            print(f"{(time.time() - began) / 60:5.1f} min", {name: held(process) for name, (_, process) in processes.items()}, flush=True)
        time.sleep(max(0, began + 15 * (turn + 1) - time.time()))
    for name, (at, process) in processes.items():
        grown = held(process) - first[name]
        print(f"{name}: {grown} kB more in {MINUTES - 1} minutes, {grown / ((MINUTES - 1) * 4):.0f} kB each 15 s", flush=True)
        print("   ", subprocess.run(["docker", "logs", "--tail", "2", f"api{at}"], capture_output=True, text=True).stdout[-500:].strip())


if __name__ == "__main__":
    main()
