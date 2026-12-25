"""What the stacks do with Secrets Manager, read from their files (aws_stack.py's parser): each secret Terraform makes
by its name, who may read it and who writes it, and who may read the state. The contract's `secrets` declares the same
(test_aws_secrets_declared.py).

A reader is `<stack>:<policy document>`, or `<stack>:<document>[<key>]` for a document made per key (a lane's,
`aws:lane[<id>]`, from the contract's collect.lanes database and secrets), or `<stack>:terraform` for a stack that reads
the value itself. A writer is `terraform:<stack>` or a policy document that may PutSecretValue. An expression this
reader does not know raises Unknown, and a secret ARN it cannot resolve lands in UNREAD, so a new shape fails the test
rather than passing unread."""

import functools
import json
import re

import aws_stack

INFRA = aws_stack.PLATFORM / "infra"
CONFIG = aws_stack.PLATFORM / "config"
# Every stack that makes, reads or writes a secret of the platform account.
STACKS = ("aws-base", "aws", "aws-lakekeeper", "aws-ci", "aws-ci-root", "aws-mail-root", "cloudflare-tokens", "identity-edge")
READS = re.compile(r"secretsmanager:(GetSecretValue|BatchGetSecretValue|Get\*|\*)$")
WRITES = re.compile(r"secretsmanager:(PutSecretValue|\*)$")
_FILE = re.compile(r'^\$\{jsondecode\(file\("\$\{path\.module\}/\.\./\.\./config/([^"]+)"\)\)((?:\.[a-z_]+)*)\}$')
_TRAVERSAL = re.compile(r"^(local|each|var)\.([a-z_][a-z0-9_]*)((?:\.[a-z_][a-z0-9_]*|\[[^\]]+\])*)$")
_TOSET = re.compile(r'^\$\{toset\(\[([^\]]*)\]\)\}$')
_REGEX = re.compile(r'^\$\{regex\("([^"]+)", ([^)]+)\)\[0\]\}$')
# `{ for name, slot in X : name => { slot = slot ... } }`: only the attribute that carries the value is read.
_FOR = re.compile(r"^\$\{\{\s*for (\w+), (\w+) in ([\w.]+) : \1 => \{\s*(\w+)\s*=\s*\2\s")
# `one([for name, entry in X : name if entry.field == "value"])`: the one key whose entry has that field.
_ONE = re.compile(r'^\$\{one\(\[for (\w+), (\w+) in ([\w.]+) : \1 if \2\.(\w+) == "([^"]+)"\]\)\}$')
_VARS = {"environment": "prod"}


UNREAD: set = set()


class Unknown(Exception):
    """An expression this reader does not evaluate."""


@functools.cache
def stack(name: str) -> dict:
    return aws_stack.files_of(sorted((INFRA / name).glob("*.tf")))


def _walk(value, path: str, env: dict):
    for name, index in re.findall(r'\.([a-z_][a-z0-9_]*)|\[([^\]]+)\]', path):
        key = name or index.strip('"')
        if index and not index.startswith('"'):
            key = evaluate("${" + index + "}", env)
        if not (isinstance(value, dict) and key in value):
            raise Unknown(path)
        value = value[key]
    return value


def evaluate(text, env: dict):
    """The value of a name's expression: contract files, locals that name them, each and var, interpolation."""
    if not isinstance(text, str):
        return text
    if found := _FILE.match(text.replace("${var.environment}", _VARS["environment"])):
        return _walk(json.loads((CONFIG / found.group(1)).read_text(encoding="utf-8")), found.group(2), env)
    if found := _FOR.match(text):
        source = evaluate("${" + found.group(3) + "}", env)
        return {key: {found.group(4): value} for key, value in source.items()}
    if found := _ONE.match(text):
        [key] = [key for key, entry in evaluate("${" + found.group(3) + "}", env).items() if entry.get(found.group(4)) == found.group(5)]
        return key
    if found := _TOSET.match(text):
        return [item.strip().strip('"') for item in found.group(1).split(",")]
    if found := _REGEX.match(text):
        return re.search(found.group(1), evaluate("${" + found.group(2) + "}", env)).group(1)
    if whole := re.fullmatch(r"\$\{([^${}]+)\}", text):
        if not (traversal := _TRAVERSAL.match(whole.group(1).strip())):
            raise Unknown(text)
        kind, name, rest = traversal.groups()
        base = {"local": lambda: evaluate(env["locals"][name], env), "each": lambda: env["each"][name],
                "var": lambda: _VARS[name]}[kind]()
        return _walk(base, rest, env)

    def part(found):
        value = evaluate("${" + found.group(1) + "}", env)
        if not isinstance(value, (str, int)):
            raise Unknown(text)
        return str(value)
    return re.sub(r"\$\{([^${}]+)\}", part, text)


def _names(name: str, kind: str, type_: str) -> dict[str, str]:
    """{for_each key or "": the secret's name} of one secret block."""
    body = stack(name)[kind].get(type_, {})
    found = {}
    for block, value in body.items():
        env = {"locals": stack(name)["locals"], "each": {}}
        keys = evaluate(value["for_each"], env) if "for_each" in value else {"": ""}
        keys = {key: key for key in keys} if isinstance(keys, list) else keys
        for key, item in keys.items():
            found[f"{block}[{key}]" if key else block] = evaluate(value["name"], {**env, "each": {"key": key, "value": item}})
    return found


@functools.cache
def made() -> dict[str, tuple[str, str]]:
    """{secret name: (stack, address)} of every secret a stack makes."""
    return {secret: (name, f"aws_secretsmanager_secret.{block}")
            for name in STACKS
            for block, secret in _names(name, "resource", "aws_secretsmanager_secret").items()}


@functools.cache
def _addresses(name: str) -> dict[str, str]:
    """{address a stack names a secret by (resource or data, with its key): the secret's name}."""
    found = {f"aws_secretsmanager_secret.{block}": secret
             for block, secret in _names(name, "resource", "aws_secretsmanager_secret").items()}
    found |= {f"data.aws_secretsmanager_secret.{block}": secret
              for block, secret in _names(name, "data", "aws_secretsmanager_secret").items()}
    return found


_ARN = re.compile(r"arn:aws:secretsmanager:(?:[^\"$\s]|\$\{[^}]*\})*")
_MINTED = "for name, minted in try(local.contract.collect.minted_source_secrets"
_SOURCE = re.compile(r"aws_secretsmanager_secret\.source\[([^\]]+)\]")


def _texts(name: str, value, seen: frozenset = frozenset()) -> list[str]:
    """The expressions of a value and of every local they name, however many locals deep."""
    found = aws_stack.expressions(value) + [item for item in (value if isinstance(value, list) else [value])
                                            if isinstance(item, str) and ":secret:" in item]
    for local in {r.split(".")[1].split("[")[0] for r in aws_stack.references(value) if r.startswith("local.")} - seen:
        if local in stack(name)["locals"]:
            found += _texts(name, stack(name)["locals"][local], seen | {local})
    return found


def _secrets(name: str, texts: list[str]) -> set[str]:
    """The secrets expressions name: an address, `source[<local>]`, a literal ARN pattern."""
    addresses = _addresses(name)
    found = set()
    collect = aws_stack.contract()["collect"]
    for text in texts:
        if _MINTED in text:
            # The Workers deploy's slots (contract collect.minted_source_secrets).
            found |= {_addresses("aws")[f"aws_secretsmanager_secret.source[{key}]"] for key in collect.get("minted_source_secrets", {})}
        whole = [text] if re.fullmatch(r"\$\{local\.[\w.]+\}", text) else []
        for arn in _ARN.findall(text) + whole:
            if "${name}" in arn or "[name]" in arn or "${statement.value" in arn:
                continue  # a comprehension's or a dynamic block's: the rule that names it reads it from the contract
            try:
                value = evaluate(arn, {"locals": stack(name)["locals"], "each": {}})
            except (Unknown, KeyError) as error:
                if arn not in whole:
                    UNREAD.add((name, arn, repr(error)[:80]))
                continue
            if isinstance(value, str):
                found |= {secret for secret in made() if re.search(f":secret:{re.escape(secret)}(-\\*|-[A-Za-z0-9]{{6}})?$", value)}
    for text in texts:
        bare = aws_stack._without_strings(text)
        for address, secret in addresses.items():
            block, _, key = address.partition("[")
            # A block made per key, named whole (`[for s in block : s.arn]`), is every key's.
            if key and (f'{block}["{key[:-1]}"]' in text or f"{block}[each.key]" in text):
                found.add(secret)
            elif re.search(re.escape(block) + r"(?![\w\[])", bare):
                found.add(secret)
        for index in _SOURCE.findall(text):
            if index.startswith("local."):
                keys = [evaluate("${" + index + "}", {"locals": stack(name)["locals"], "each": {}})]
            elif listed := re.search(r"for name in values\((local\.[\w.]+)\)", text):
                keys = list(evaluate("${" + listed.group(1) + "}", {"locals": stack(name)["locals"], "each": {}}).values())
            elif "secret.code_server" in text:
                collect = aws_stack.contract()["collect"]
                keys = [entry["token_secret"] for entry in collect.get("observed_sources", {}).values() if entry.get("token_secret")]
            else:
                raise Unknown(text)
            found |= {addresses[f"aws_secretsmanager_secret.source[{key}]"] for key in keys}
    return found


def _statements(body: dict) -> list[dict]:
    """A document's statements and the content of its dynamic ones."""
    found = list(body.get("statement", []))
    for dynamic in body.get("dynamic", {}).get("statement", []):
        found += dynamic.get("content", [])
    return found


def _granted(pattern: re.Pattern) -> dict[str, set[str]]:
    """{secret name: the policy documents that allow an action of `pattern` on it}. A document made per key is one
    reader per key: a lane's (or task lane's) grants come from the contract's collect.lanes database and secrets."""
    contract = aws_stack.contract()
    lanes = contract["collect"]["lanes"]
    tasks = {id for id, lane in lanes.items() if lane.get("task") or lane.get("files", {}).get("task")}
    found: dict[str, set[str]] = {}

    def grant(secrets, reader):
        for secret in secrets:
            found.setdefault(secret, set()).add(reader)

    for name in STACKS:
        for document, body in stack(name)["data"].get("aws_iam_policy_document", {}).items():
            keyed = re.search(r"local\.(\w+)(?: : \{\})?\}$", body.get("for_each", ""))
            for statement in _statements(body):
                if statement.get("effect", "Allow") != "Allow" or not any(pattern.match(a) for a in statement.get("actions", [])):
                    continue
                resources = statement.get("resources", [])
                texts = aws_stack.expressions(resources)
                if document in ("lane", "task_lane") and any("source[name]" in text or "lane_database_secret[each.key]" in text for text in texts):
                    for id, lane in lanes.items():
                        if document == "task_lane" and id not in tasks:
                            continue
                        if any("source[name]" in text for text in texts):
                            grant({_addresses(name)[f"aws_secretsmanager_secret.source[{s}]"] for s in lane.get("secrets", [])},
                                  f"{name}:{document}[{id}]")
                        else:
                            grant({contract["database"]["foundation"][f"{lane.get('database', 'runtime')}_secret"]}, f"{name}:{document}[{id}]")
                    continue
                if texts == ["${each.value}"] and keyed:
                    for key, value in stack(name)["locals"][keyed.group(1)].items():
                        grant(_secrets(name, _texts(name, value)), f"{name}:{document}[{key}]")
                    continue
                if document == "lane" and any("statement.value.source_secret" in text for text in texts):
                    # A lane that hands its copy on writes the next task's source secret (contract collect.lanes handoff).
                    for id, lane in lanes.items():
                        if lane.get("handoff") and contract.get(lane["handoff"]["to"], {}).get("active", True):
                            grant({contract[lane["handoff"]["to"]]["source_secret"]}, f"{name}:{document}[{id}]")
                    continue
                reader = f"{name}:{document}[*]" if "for_each" in body else f"{name}:{document}"
                grant(_secrets(name, _texts(name, resources)), reader)
    return found


@functools.cache
def readers() -> dict[str, frozenset[str]]:
    found = _granted(READS)
    for name in STACKS:
        for block in [*stack(name)["data"].get("aws_secretsmanager_secret_version", {}).values(),
                      *stack(name)["ephemeral"].get("aws_secretsmanager_secret_version", {}).values()]:
            secret_id = evaluate(block["secret_id"], {"locals": stack(name)["locals"], "each": {}})
            for secret in _secrets(name, aws_stack.expressions(block)) | ({secret_id} & set(made())):
                found.setdefault(secret, set()).add(f"{name}:terraform")
    return {secret: frozenset(found.get(secret, ())) for secret in made()}


@functools.cache
def writers() -> dict[str, frozenset[str]]:
    found = _granted(WRITES)
    for name in STACKS:
        for block in stack(name)["resource"].get("aws_secretsmanager_secret_version", {}).values():
            target = block["for_each"] if block["secret_id"] == "${each.value.id}" else block["secret_id"]
            for secret in _secrets(name, [target.replace("}", "[each.key]}")] if target is block.get("for_each") else aws_stack.expressions(target)):
                found.setdefault(secret, set()).add(f"terraform:{name}")
    return {secret: frozenset(found.get(secret, ())) for secret in made()}


S3_READS = re.compile(r"s3:(GetObject|Get\*|\*)$")
KMS_READS = re.compile(r"kms:(Decrypt|\*)$")


@functools.cache
def state_readers() -> dict[str, frozenset[str]]:
    """Who may read the stacks' state: the bucket (the roles that carry AWS's ReadOnlyAccess, contract ci.read_only, and any
    document that allows reading its objects) and the two state keys of the fixed layer (any document that allows Decrypt)."""
    bucket = aws_stack.contract()["state"]["bucket"]
    found = {"bucket": {f"aws-ci-root:{role}" for role in stack("aws-ci-root")["locals"]["read_roles"]},
             "edge_state_key": set(), "mail_state_key": set()}
    for name in STACKS:
        for document, body in stack(name)["data"].get("aws_iam_policy_document", {}).items():
            for statement in _statements(body):
                if statement.get("effect", "Allow") != "Allow":
                    continue
                resources = statement.get("resources", [])
                texts = aws_stack.expressions(resources) + [r for r in (resources if isinstance(resources, list) else []) if "${" not in r]
                actions = statement.get("actions", [])
                values = []
                for text in texts:
                    try:
                        values.append(str(evaluate(text, {"locals": stack(name)["locals"], "each": {}})))
                    except (Unknown, KeyError, TypeError):
                        values.append(text)
                if any(S3_READS.match(action) for action in actions) and any(
                        value == "*" or value.startswith(f"arn:aws:s3:::{bucket}") or "local.state_bucket" in value for value in values):
                    found["bucket"].add(f"{name}:{document}")
                if any(KMS_READS.match(action) for action in actions):
                    for key in ("edge_state", "mail_state"):
                        if any(key in text for text in texts):
                            found[f"{key}_key"].add(f"{name}:{document}")
    return {key: frozenset(value) for key, value in found.items()}


# Readers the contract names elsewhere, which the declaration does not repeat: a lane's (collect.lanes database and
# secrets) and the Worker that checks a minted slot's value (collect.minted_source_secrets gateway).
DERIVED = ("aws:lane[", "aws:task_lane[", "cloudflare:")


@functools.cache
def derived() -> dict[str, frozenset[str]]:
    collect = aws_stack.contract()["collect"]
    found = {secret: {reader for reader in readers_ if reader.startswith(DERIVED)} for secret, readers_ in readers().items()}
    for slot, minted in collect.get("minted_source_secrets", {}).items():
        found[_addresses("aws")[f"aws_secretsmanager_secret.source[{slot}]"]].add(f"cloudflare:{minted['gateway']}")
    return {secret: frozenset(value) for secret, value in found.items()}


def data_reads() -> dict[str, str]:
    """{secret: stack} of every value a stack reads into its state (a data source of the secret's version)."""
    return {secret: name for name in STACKS for block in stack(name)["data"].get("aws_secretsmanager_secret_version", {}).values()
            for secret in [evaluate(block["secret_id"], {"locals": stack(name)["locals"], "each": {}})]}
