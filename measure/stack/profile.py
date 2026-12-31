"""What the web's own CPU goes to while it answers pages: its JavaScript thread sampled by its own inspector, in the running
released image. Printed by the file and by the function, each its own time and with what it calls."""
import collections
import http.client
import json
import os
import pathlib
import subprocess
import threading
import time

WEB, PORT = "e2e-gongzzang-web-1", 3000
SAMPLER = r"""
const seconds = Number(process.argv[1]);
process.kill(1, "SIGUSR1");
await new Promise((done) => setTimeout(done, 1500));
const [target] = await (await fetch("http://127.0.0.1:9229/json/list")).json();
const line = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((done, failed) => { line.onopen = done; line.onerror = failed; });
let next = 0;
const waiting = new Map();
line.onmessage = ({ data }) => { const told = JSON.parse(data); waiting.get(told.id)?.(told); };
const ask = (method, params = {}) => new Promise((done) => { waiting.set(++next, done); line.send(JSON.stringify({ id: next, method, params })); });
await ask("Profiler.enable");
await ask("Profiler.setSamplingInterval", { interval: 200 });
await ask("Profiler.start");
console.error("sampling");
await new Promise((done) => setTimeout(done, seconds * 1000));
const { result } = await ask("Profiler.stop");
process.stdout.write(JSON.stringify(result.profile), () => process.exit(0));
"""
address = subprocess.run(["docker", "inspect", "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}", WEB], check=True, capture_output=True, text=True).stdout.split()[0]
cookies = {who: "; ".join(f"{each['name']}={each['value']}" for each in kept if os.environ["WEB_HOST"].endswith(each["domain"].lstrip(".")))
           for who, kept in json.loads(pathlib.Path(os.environ["COOKIES"]).read_text()).items()}


def sampled(name, path, who, count=150):
    sampler = subprocess.Popen(["docker", "exec", "-i", WEB, "node", "--input-type=module", "-e", SAMPLER, "30"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    out = {}
    reader = threading.Thread(target=lambda: out.update(text=sampler.stdout.read()))
    reader.start()
    for told in sampler.stderr:
        if "sampling" in told:
            break
    else:
        print("the sampler did not start")
        return
    line = http.client.HTTPConnection(address, PORT, timeout=30)
    headers = {"Host": os.environ["WEB_HOST"], "X-Forwarded-Proto": "https", "Accept": "text/html", "Sec-Fetch-Dest": "document", "Accept-Encoding": "gzip, br"}
    if who:
        headers["Cookie"] = cookies[who]
    began = time.monotonic()
    for n in range(count):
        line.request("GET", path, headers=headers | {"X-Forwarded-For": f"198.18.7.{n % 250 + 1}"})
        line.getresponse().read()
        time.sleep(0.1)
    print(f"\n== {name}: {count} answers in {time.monotonic() - began:.0f} s", flush=True)
    reader.join()
    profile = json.loads(out["text"])
    nodes = {node["id"]: node for node in profile["nodes"]}
    parent = {child: node["id"] for node in profile["nodes"] for child in node.get("children", [])}
    own = collections.Counter()
    for sample, took in zip(profile["samples"], profile["timeDeltas"]):
        own[sample] += took / 1000 / count
    where = lambda frame: "/".join(frame["url"].split("/")[-3:]) or "(engine)"
    said = lambda frame: f"{frame['functionName'] or '(no name)'} {where(frame)}:{frame['lineNumber'] + 1}"
    files, functions, whole = collections.Counter(), collections.Counter(), collections.Counter()
    for node, took in own.items():
        frame = nodes[node]["callFrame"]
        if frame["functionName"] == "(idle)":
            continue
        files[where(frame) if frame["url"] else frame["functionName"] or "(engine)"] += took
        functions[said(frame)] += took
        seen, at = set(), node
        while at is not None:
            seen.add(said(nodes[at]["callFrame"]))
            at = parent.get(at)
        for each in seen:
            whole[each] += took
    print(f"ms of the thread each answer: {sum(files.values()):.1f}")
    for title, counted, most in (("by file, its own", files, 22), ("by function, its own", functions, 25), ("by function, with what it calls", whole, 45)):
        print(f"-- {title}")
        for told, took in counted.most_common(most):
            print(f"{took:6.2f}  {told[:150]}")


sampled("매물 찾기, 손님", "/listings", None)
sampled("내 정보, 회원", "/me", "seller")
sampled("매물 수, 회원", "/api/platform/v1/listings/count", "seller", 200)
