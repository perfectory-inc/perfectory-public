"""AWS STS for a task that asks for its role's own token, which moto does not know: the role is the key that signed the call
(run.py gives each lane its own), and the mock issuer of the catalog makes the token.

    sts.py <the issuer's token endpoint>"""

import datetime
import http.server
import json
import sys
import urllib.parse
import urllib.request


class Sts(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        asked = dict(urllib.parse.parse_qsl(self.rfile.read(int(self.headers["Content-Length"])).decode()))
        assert asked["Action"] == "GetWebIdentityToken", asked
        role = self.headers["Authorization"].partition("Credential=")[2].partition("/")[0]
        given = {"grant_type": "client_credentials", "client_id": role, "client_secret": "e2e", "scope": asked["Audience.member.1"]}
        with urllib.request.urlopen(sys.argv[1], urllib.parse.urlencode(given).encode()) as answer:
            made = json.load(answer)
        ends = datetime.datetime.now(datetime.UTC) + datetime.timedelta(seconds=made["expires_in"])
        body = f"""<GetWebIdentityTokenResponse xmlns="https://sts.amazonaws.com/doc/2011-06-15/"><GetWebIdentityTokenResult>
<WebIdentityToken>{made["access_token"]}</WebIdentityToken><Expiration>{ends:%Y-%m-%dT%H:%M:%SZ}</Expiration>
</GetWebIdentityTokenResult></GetWebIdentityTokenResponse>""".encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/xml")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


http.server.ThreadingHTTPServer(("", 5001), Sts).serve_forever()
