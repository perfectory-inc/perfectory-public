#!/usr/bin/env bash
# The service at production's size (half a CPU, 4 GB) beside a made-up S3 with TLS and its wait to the first byte.
set -euo pipefail
program="$(realpath "$1")"
here="$(cd "$(dirname "$0")" && pwd)"
run="$(mktemp -d)"
chmod 755 "$run"
s3=work.s3.ap-northeast-2.amazonaws.com
image=ubuntu:24.04
caddy="caddy:2.11.9@sha256:ba5419d52b77fc3e52d78418342ed27f009d9d36dbae790d12a5dfbbde1b4ab7"
k6="grafana/k6:2.4.0@sha256:d41bb79cd8de5a7ad619b53570e3712633e8bff0937010a5c6c57a4747e7a276"

openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=load -addext keyUsage=critical,keyCertSign \
  -keyout "$run/ca.key" -out "$run/ca.pem" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=s3 -keyout "$run/s3.key" -out "$run/s3.csr" 2>/dev/null
openssl x509 -req -in "$run/s3.csr" -CA "$run/ca.pem" -CAkey "$run/ca.key" -CAcreateserial -days 2 \
  -extfile <(printf 'subjectAltName=DNS:%s' "$s3") -out "$run/s3.pem" 2>/dev/null
chmod 644 "$run"/*
cat >"$run/Caddyfile" <<E
{
	auto_https off
	admin off
	servers {
		protocols h1
	}
}
https://$s3 {
	tls /run/load/s3.pem /run/load/s3.key
	rewrite * /bucket{uri}
	reverse_proxy store:9000
}
E

docker network create load >/dev/null
docker run -d --name store --network load -v "$program:/tile-load:ro" "$image" /tile-load store 0.0.0.0:9000 >/dev/null
for _ in $(seq 180); do docker logs store 2>&1 | grep -q ^ready && break; sleep 1; done
docker logs store
docker run -d --name s3 --network load --network-alias "$s3" -v "$run:/run/load:ro" "$caddy" \
  caddy run --config /run/load/Caddyfile --adapter caddyfile >/dev/null

service() {
  docker rm -f api >/dev/null 2>&1 || true
  docker run -d --name api --network load --cpus "$1" --memory 4g -p 8080:8080 \
    -v "$program:/tile-load:ro" -v "$run/ca.pem:/etc/ssl/certs/ca-certificates.crt:ro" \
    -e SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt \
    -e AWS_ACCESS_KEY_ID=load -e AWS_SECRET_ACCESS_KEY=load -e AWS_EC2_METADATA_DISABLED=true \
    "$image" /tile-load serve 0.0.0.0:8080 >/dev/null
  for _ in $(seq 60); do
    [[ "$(curl -s -o /dev/null -w '%{http_code}' localhost:8080/v1/maps)" == 200 ]] && return
    sleep 1
  done
  docker logs api
  return 1
}

took() { curl -s -o /dev/null -w "$1: %{http_code} %{size_download} bytes %{time_total}s\n" "localhost:8080$2"; }

service 0.5
echo "== first answers of a service just started"
tiles="$(curl -s localhost:8080/v1/maps | python3 -c 'import json,sys; print(json.load(sys.stdin)["maps"]["map_parcels"]["tiles"])')"
at() { sed "s/{z}/$1/; s/{x}/$2/; s/{y}/$3/" <<<"$tiles"; }
took "the first tile of an archive" "$(at 16 $((870 * 64 + 5)) $((396 * 64 + 7)))"
took "a tile far from it, same archive" "$(at 16 $((870 * 64 + 60)) $((396 * 64 + 60)))"
took "a tile beside the first" "$(at 16 $((870 * 64 + 6)) $((396 * 64 + 7)))"
took "the first tile of another archive" "$(at 16 $((873 * 64 + 5)) $((396 * 64 + 7)))"
took "the first document" /v1/parcels/9999900003100070000
took "the first document of another town" /v1/parcels/9999900103100070000
took "one more of that town" /v1/parcels/9999900103110070000

used() {
  local id; id="$(docker inspect -f '{{.Id}}' api)"
  local group="/sys/fs/cgroup/system.slice/docker-$id.scope"
  while docker inspect k6 >/dev/null 2>&1; do
    awk -v at="$(date +%s)" '/^usage_usec|^nr_throttled/ { printf "%s ", $2 } END { print at }' "$group/cpu.stat" |
      tr '\n' ' '
    cat "$group/memory.current"
    sleep 5
  done >"$run/used.$1"
  # Of each 5 seconds: how much of its half CPU it used, and the memory.
  awk -v cpus="$1" 'NR > 1 && $3 > t { printf "%3ds cpu %3d%% memory %d MB\n", $3 - first, 100 * ($1 - u) / 1e6 / ($3 - t) / cpus, $4 / 1048576 } NR == 1 { first = $3 } { u = $1; t = $3 }' "$run/used.$1"
}

load() {
  echo "== $1 CPU, $2 documents a second, tiles a second: $3"
  service "$1"
  docker rm -f k6 >/dev/null 2>&1 || true
  docker run -d --name k6 --network load -v "$here/load.js:/load.js:ro" -e HOST=http://api:8080 -e DOCUMENTS="$2" -e TILES="$3" \
    "$k6" run --quiet /load.js >/dev/null
  used "$1" &
  docker wait k6 >/dev/null
  docker logs k6 2>&1 | grep -E "_at_|dropped|iterations|level=error" || true
  docker rm -f k6 >/dev/null
  wait
}

load 0.5 40 0,50,100,200,300,400,600
load 0.5 100 0,100,200
docker logs api 2>&1 | tail -3
