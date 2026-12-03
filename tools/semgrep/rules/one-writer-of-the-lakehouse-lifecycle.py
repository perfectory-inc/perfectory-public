# Fixture for tools/semgrep/rules/one-writer-of-the-lakehouse-lifecycle.yml (`opengrep scan --test`). Not run.

LIFECYCLE = "config/lakehouse-bucket.contract.json"


def cloudflare(*args):
    return args


def run(*args):
    return args


def cmd_expire(*args):
    return args


def expire_through_the_api(bucket, rules):
    # ruleid: one-writer-of-the-lakehouse-lifecycle
    cloudflare("PUT", f"/r2/buckets/{bucket}/lifecycle", {"rules": rules})


def expire_through_s3(client, bucket, rules):
    # ruleid: one-writer-of-the-lakehouse-lifecycle
    client.put_bucket_lifecycle_configuration(Bucket=bucket, LifecycleConfiguration={"Rules": rules})


def expire_through_wrangler(bucket):
    # ruleid: one-writer-of-the-lakehouse-lifecycle
    run(["npx", "wrangler", "r2 bucket lifecycle add", bucket])


def expire_through_the_contract(plan, prefixes):
    # ok: one-writer-of-the-lakehouse-lifecycle
    cmd_expire(plan, prefixes, LIFECYCLE)


def a_lifecycle_of_a_job(job):
    # ok: one-writer-of-the-lakehouse-lifecycle
    return job["lifecycle"]
