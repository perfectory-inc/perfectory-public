"""The released data API with its clock run forty times as fast: hours of what it does by itself in minutes, by which of
its loops run and by which allocator holds its memory. heaptrack says who asked for what was never given back."""
import pathlib
import subprocess
import sys
import time
import urllib.request

from idle import BUNDLE, STORE, copies, held, run

FASTER = 40
SECONDS = 420
OUT = pathlib.Path(sys.argv[1])
LIB = "/usr/lib/aarch64-linux-gnu"
CLOCK = f"{LIB}/faketime/libfaketimeMT.so.1"
NATION = "FOUNDATION_PLATFORM_DATA_API_SIDO"
# As the task asks it (infra/aws/main.tf http_health).
HEALTH = "env -u LD_PRELOAD bash -c \"exec 3<>/dev/tcp/127.0.0.1/{} && printf 'GET /v1/regions HTTP/1.0\\r\\n\\r\\n' >&3 && head -1 <&3 | grep -q ' 200 '\""
# name -> its settings beyond the common ones, what is loaded before it, how it is started, health asks a virtual quarter minute.
KINDS = {
    "all": (STORE, [CLOCK], [], 1),
    "copies' loops alone": ({**STORE, NATION: "99"}, [CLOCK], [], 1),
    "health alone": ({}, [CLOCK], [], 1),
    "loops alone": (STORE, [CLOCK], [], 0),
    "all, jemalloc": (STORE, [CLOCK, f"{LIB}/libjemalloc.so.2"], [], 1),
    "all, traced": (STORE, [CLOCK], ["heaptrack", "--output", "/srv/data-api/trace"], 1),
}


def group(container):
    """What the kernel holds for a container, in kB: what its processes asked for, and its own tables of files."""
    held = pathlib.Path(f"/sys/fs/cgroup/system.slice/docker-{run('docker', 'inspect', '--format', '{{.Id}}', container)}.scope/memory.stat")
    of = dict(line.split() for line in held.read_text().splitlines())
    return {name: int(of[name]) // 1024 for name in ("anon", "slab", "kernel")}


def main():
    newest = run("python3", "scripts/deploy/aws-release-images.py", "--newest")
    images = {line.split()[0]: line.split()[-1] for line in newest.splitlines() if "arm64" in line}
    image = images["code-location"]
    # The engine beside it, asked its health by a process of its own as the task does, twenty times as often.
    engine = next(digest for name, digest in images.items() if "meilisearch" in name)
    run("docker", "run", "--detach", "--name", "engine", "--env", "MEILI_ENV=production", "--env", "MEILI_NO_ANALYTICS=true",
        "--env", "MEILI_MASTER_KEY=synthetic-synthetic-synthetic", "--health-cmd", "curl -fsS http://127.0.0.1:7700/health",
        "--health-interval", "500ms", engine)
    tools = f"FROM {image}\nUSER root\nRUN apt-get update -qq && apt-get install -y -qq faketime heaptrack libjemalloc2 >/dev/null\n"
    subprocess.run(["docker", "build", "--quiet", "--tag", "bench", "-"], input=tools, text=True, check=True)
    processes = {}
    for at, (name, (settings, loaded, started, asks)) in enumerate(KINDS.items()):
        directory = OUT / str(at)
        copies(directory)
        settings = {"FOUNDATION_PLATFORM_DATA_API_LISTEN": f"127.0.0.1:{8200 + at}", "FOUNDATION_PLATFORM_DATA_API_SEARCH_URL": "http://127.0.0.1:7700",
                    "FOUNDATION_PLATFORM_DATA_API_SERVING_DIR": "/srv/data-api", "FOUNDATION_PLATFORM_DATA_API_RELEASE": "bench",
                    "AWS_ACCESS_KEY_ID": "bench", "AWS_SECRET_ACCESS_KEY": "bench", "RUST_LOG": "warn",
                    "LD_PRELOAD": ":".join(loaded), "FAKETIME": f"+0 x{FASTER}", **settings}
        run("docker", "run", "--detach", "--name", f"fast{at}", "--network", "host", "--memory", "4g",
            "--volume", f"{directory}:/srv/data-api", "--volume", f"{BUNDLE}:{BUNDLE}:ro",
            *(("--health-cmd", HEALTH.format(8200 + at), "--health-interval", "1s") if name == "health alone" else ()),
            *(word for key, value in settings.items() for word in ("--env", f"{key}={value}")), "bench", *started, "foundation-data-api")
        processes[name] = (at, asks)
    time.sleep(12)
    pids = {name: int(run("pgrep", "-f", "^foundation-data-api$", "--nslist", "pid", "--ns", run("docker", "inspect", "--format", "{{.State.Pid}}", f"fast{at}")).split()[0])
            for name, (at, _) in processes.items()}
    first, began = {}, time.time()
    for turn in range(int(SECONDS * FASTER / 15) + 1):
        for name, (at, asks) in processes.items():
            for _ in range(asks):
                with urllib.request.urlopen(f"http://127.0.0.1:{8200 + at}/v1/regions", timeout=5) as answer:
                    assert answer.status == 200
        if turn == 80:
            first = {name: held(pid) for name, pid in pids.items()}
        if turn % 160 == 80:
            print(f"{turn / 240:5.1f} h", {name: held(pid) for name, pid in pids.items()}, "engine", group("engine"), "health", group("fast2"), flush=True)
        time.sleep(max(0, began + 15 / FASTER * (turn + 1) - time.time()))
    hours = (SECONDS * FASTER / 15 - 80) / 240
    for name, (at, _) in processes.items():
        grown = held(pids[name]) - first[name]
        print(f"{name}: {grown} kB more in {hours:.1f} hours, {grown / hours / 1024:.1f} MB an hour", flush=True)
        print("   ", subprocess.run(["docker", "logs", "--tail", "2", f"fast{at}"], capture_output=True, text=True).stdout[-400:].strip())
    traced = next(at for at, name in enumerate(KINDS) if name.endswith("traced"))
    run("docker", "stop", "--time", "30", f"fast{traced}")
    trace = subprocess.run(["docker", "run", "--rm", "--volume", f"{OUT / str(traced)}:/srv/data-api", "bench", "bash", "-c",
                            "heaptrack_print --print-leaks 1 --print-peaks 0 --print-allocators 0 --print-temporary 0 /srv/data-api/trace.* | head -c 60000"],
                           capture_output=True, text=True)
    print(trace.stdout, trace.stderr[-2000:])


main()
