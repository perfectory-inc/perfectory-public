"""The monthly restore drill's sign-in: Zitadel starts on the restored copy and signs a token that the copy's keys verify.

A copy of the identity database holds real members' addresses and waiting mail, so nothing here may reach the internet.
The drill's task (infra/aws restore-sign-in.tf) starts with one way out, HTTPS, because Fargate pulls the images and
reads the secrets through the task's own network. `close` removes that way and exits 0 only when the ways out that
answered before answer no more and the copy still does; Zitadel starts after it. `prove` then gets a token as a load
test client (a synthetic machine user that opens nothing) and checks its signature: Zitadel can sign only with the key
its master key opens. The exit code is the whole answer, since the containers can write no log by then.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import socket
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

# The exit codes, read in the state machine's history.
STILL_OPEN, NO_COPY, NO_WAY_OUT_BEFORE, NOT_READY, NO_TOKEN, BAD_SIGNATURE = 2, 3, 4, 5, 6, 7
WAIT_SECONDS = 300
# EMSA-PKCS1-v1_5's DigestInfo of a SHA-256 hash (RFC 8017, section 9.2, note 1).
SHA256_DIGEST_INFO = bytes.fromhex("3031300d060960864801650304020105000420")


def reaches(host, port):
    try:
        socket.create_connection((host, port), timeout=5).close()
    except OSError:
        return False
    return True


def within(seconds, holds):
    """Whether `holds` comes true in time."""
    end = time.monotonic() + seconds
    while not holds():
        if time.monotonic() >= end:
            return False
        time.sleep(3)
    return True


def close(env, ec2, reach=reaches, wait=within):
    ways_out = [(host, port) for host, ports in json.loads(env["WAYS_OUT"]).items() for port in ports]
    if not any(reach(*way) for way in ways_out):
        return NO_WAY_OUT_BEFORE  # a name that never answers proves nothing by not answering
    ec2.revoke_security_group_egress(GroupId=env["SECURITY_GROUP"], IpPermissions=[
        {"IpProtocol": "tcp", "FromPort": 443, "ToPort": 443, "IpRanges": [{"CidrIp": "0.0.0.0/0"}]}])
    if not wait(WAIT_SECONDS, lambda: not any(reach(*way) for way in ways_out)):
        return STILL_OPEN
    return 0 if reach(env["COPY_HOST"], 5432) else NO_COPY


def unpad(text):
    return base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))


def signed_by(token, keys):
    """Whether one of the RSA keys (a JWKS's) made the token's RS256 signature."""
    header, payload, signature = token.split(".")
    head = json.loads(unpad(header))
    if head["alg"] != "RS256":
        return False
    digest = SHA256_DIGEST_INFO + hashlib.sha256(f"{header}.{payload}".encode()).digest()
    for key in keys:
        if key.get("kty") == "RSA" and key.get("kid") == head["kid"]:
            modulus, exponent = (int.from_bytes(unpad(key[part])) for part in ("n", "e"))
            size = (modulus.bit_length() + 7) // 8
            padded = b"\x00\x01" + b"\xff" * (size - len(digest) - 3) + b"\x00" + digest
            return pow(int.from_bytes(unpad(signature)), exponent, modulus) == int.from_bytes(padded)
    return False


def ask(env, path, form=None):
    """The copy's Zitadel under the issuer's name: (status, body); status 0 when nothing answers."""
    request = urllib.request.Request(f"http://127.0.0.1:{env['ZITADEL_PORT']}{path}",
                                     data=urllib.parse.urlencode(form).encode() if form else None,
                                     headers={"Host": env["ISSUER"], "X-Forwarded-Proto": "https"})
    try:
        with urllib.request.urlopen(request, timeout=30) as answer:
            return answer.status, answer.read()
    except urllib.error.HTTPError as refused:
        return refused.code, b""
    except OSError:
        return 0, b""


def prove(env, asked=ask, wait=within):
    if not wait(WAIT_SECONDS, lambda: asked(env, "/debug/ready")[0] == 200):
        return NOT_READY
    client = json.loads(env["CLIENTS"])["clients"][0]
    status, body = asked(env, "/oauth/v2/token", {"grant_type": "client_credentials", "scope": "openid", **client})
    if status != 200:
        return NO_TOKEN
    status, keys = asked(env, "/oauth/v2/keys")
    return 0 if status == 200 and signed_by(json.loads(body)["access_token"], json.loads(keys)["keys"]) else BAD_SIGNATURE


def main(argv, env=os.environ):  # pragma: no cover - the task's own clients
    if argv[1] == "prove":
        return prove(env)
    import boto3

    return close(env, boto3.client("ec2"))


if __name__ == "__main__":  # pragma: no cover
    sys.exit(main(sys.argv))
