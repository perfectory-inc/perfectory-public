# Fixture for tools/semgrep/rules/outcome-words-come-from-the-contract.yml (`opengrep scan --test`). Not run.

def outcome_words(*kinds):
    return kinds


# ruleid: outcome-words-come-from-the-contract
WITHHOLDS_EVENTS = ("unchanged", "waiting", "failed", "skipped")


def stood_aside(outcome):
    # ruleid: outcome-words-come-from-the-contract
    return outcome in ("waiting", "skipped")


# ok: outcome-words-come-from-the-contract
STOOD_ASIDE = outcome_words("stood_aside")

# ok: outcome-words-come-from-the-contract
MATERIALIZES = "changed"


def scenario(changed, unchanged):
    # ok: outcome-words-come-from-the-contract
    return {"changed": changed, "unchanged": unchanged}
