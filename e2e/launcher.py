"""Step Functions as the erasure run asks it (infra/aws privacy.tf): an execution is the task's own command over the subjects
of its input, and it says how the command ended. moto takes an execution and never ends it."""

import http.server
import json
import os
import subprocess

TASK = ["python", "orchestration/foundation_dagster/privacy.py", "delete-subjects"]
ended = {}


class States(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.headers["X-Amz-Target"].endswith(".StartExecution"):
            arn = f"{asked['stateMachineArn']}:{len(ended)}"
            subjects = json.loads(asked["input"])["subjects"]
            task = subprocess.run(TASK, env={**os.environ, "ERASE_SUBJECTS": subjects}, check=False)
            ended[arn] = "FAILED" if task.returncode else "SUCCEEDED"
            answer = {"executionArn": arn, "startDate": 0}
        else:
            answer = {"status": ended[asked["executionArn"]]}
        body = json.dumps(answer).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/x-amz-json-1.0")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


http.server.HTTPServer(("", 8080), States).serve_forever()
