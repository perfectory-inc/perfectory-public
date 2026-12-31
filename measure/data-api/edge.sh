#!/usr/bin/env bash
# One TLS host by a certificate the runner trusts: the gateway's documents and the work store's objects are the files under
# documents/ and work/, any other address answers 404.
set -euo pipefail
dir="$1"; mkdir -p "$dir"; cd "$dir"
region=ap-northeast-2
gateway=api.perfectory.io
hosts=(edge.bench.test "bench-work.s3.$region.amazonaws.com" "$gateway")
printf '%s\n' "${hosts[@]}" > hosts
names="$(printf 'DNS:%s,' "${hosts[@]}")"
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=bench -addext keyUsage=critical,keyCertSign -keyout ca.key -out ca.pem 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=edge -keyout edge.key -out edge.csr 2>/dev/null
openssl x509 -req -in edge.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 2 \
  -extfile <(printf 'subjectAltName=%s\nauthorityKeyIdentifier=keyid' "${names%,}") -out edge.pem 2>/dev/null
chmod 644 ./*.pem edge.key
sudo cp ca.pem /usr/local/share/ca-certificates/bench.crt && sudo update-ca-certificates >/dev/null
# An address of its own: something of the runner's holds port 443 now and then.
sudo ss -ltnp "sport = :443" || true
for host in "${hosts[@]}"; do echo "127.0.0.2 $host" | sudo tee -a /etc/hosts >/dev/null; done
{ echo '{'; echo '  auto_https off'; echo '  admin off'; echo '}'
  for host in "${hosts[@]}"; do
    case "$host" in edge*) root=documents ;; bench-work*) root=work ;; *) root=none ;; esac
    mkdir -p "$root"
    printf 'https://%s {\n  bind 127.0.0.2\n  tls /edge/edge.pem /edge/edge.key\n  root * /edge/%s\n  file_server\n' "$host" "$root"
    # The store's words for an object it has not.
    printf '  handle_errors {\n    respond `<Error><Code>NoSuchKey</Code><Message>none</Message></Error>` 404\n  }\n}\n'
  done; } > Caddyfile
docker run --detach --name edge --network host --volume "$dir:/edge:ro" \
  caddy:2.11.9@sha256:ba5419d52b77fc3e52d78418342ed27f009d9d36dbae790d12a5dfbbde1b4ab7 caddy run --config /edge/Caddyfile >/dev/null
for _ in $(seq 30); do [ "$(curl -s -o /dev/null -w '%{http_code}' https://edge.bench.test/none)" = 404 ] && exit 0; sleep 1; done
docker logs edge; exit 1
