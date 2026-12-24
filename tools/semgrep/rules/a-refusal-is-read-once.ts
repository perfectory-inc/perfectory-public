// Fixture for tools/semgrep/rules/a-refusal-is-read-once.yml (`opengrep scan --test`). Not compiled.

async function again(error: HTTPError): Promise<unknown[]> {
  return [
    // ruleid: a-refusal-is-read-once
    await error.response.json(),
    // ruleid: a-refusal-is-read-once
    await error.response.text(),
    // ruleid: a-refusal-is-read-once
    problemOf(error.response.clone()),
  ];
}

async function once(error: HTTPError, response: Response): Promise<unknown[]> {
  return [
    // ok: a-refusal-is-read-once
    refusalOf(error).title,
    // ok: a-refusal-is-read-once
    error.response.status,
    // ok: a-refusal-is-read-once
    await response.json(),
  ];
}
