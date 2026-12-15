"""The shadow read path of root ADR-0651: one by-PNU document from the shadow table, answered as the parcel gateway
answers it from a pack (services/foundation-by-pnu-gateway src/index.ts): the stored gzip member as it is, with
Content-Encoding gzip and the gateway's content type and cache control; 404 for a PNU the lane does not hold.

A paged document (root ADR-0325) or one past the item size has only its marker in the table: it answers 404 with
X-Shadow-Skip naming why, which the load test counts apart from a comparison.
"""

import base64
import json
import os
import re

import boto3

TABLE = os.environ["TABLE"]
KINDS = json.loads(os.environ["KINDS"])
PNU = re.compile(f"^(?:{os.environ['PNU_PATTERN']})$")
HEADERS = {"Content-Type": os.environ["CONTENT_TYPE"], "Cache-Control": os.environ["CACHE_CONTROL"],
           "X-Content-Type-Options": "nosniff", "Vary": "Accept-Encoding"}
# Made once per execution environment, in its init: every warm call reuses the client and its connections.
DYNAMODB = boto3.client("dynamodb")


def answer(status, headers=None, body=b""):
    return {"statusCode": status, "headers": {"Cache-Control": "no-store", **(headers or {})},
            "isBase64Encoded": True, "body": base64.b64encode(body).decode("ascii")}


def handler(event, _context):
    parameters = event.get("pathParameters") or {}
    lane = KINDS.get(parameters.get("kind", ""))
    pnu = parameters.get("pnu", "")
    if lane is None or not PNU.match(pnu):
        return answer(404)
    item = DYNAMODB.get_item(TableName=TABLE, Key={"pnu": {"S": pnu}, "lane": {"S": lane}}).get("Item")
    if item is None:
        return answer(404)
    if "doc" not in item:
        return answer(404, {"X-Shadow-Skip": "paged" if "pages" in item else "oversize"})
    return answer(200, {**HEADERS, "Content-Encoding": "gzip"}, item["doc"]["B"])
