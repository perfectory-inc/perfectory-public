// Fixture for tools/semgrep/rules/services-ask-through-the-shell.yml (`opengrep scan --test`). Not compiled.

fn beside_the_shell() -> reqwest::Result<reqwest::Client> {
    // ruleid: services-ask-through-the-shell
    reqwest::Client::builder().timeout(WITHIN).build()
}

fn any_host() -> reqwest::Client {
    // ruleid: services-ask-through-the-shell
    reqwest::Client::new()
}

// The accepted form.
fn through_the_shell() -> anyhow::Result<reqwest::Client> {
    // ok: services-ask-through-the-shell
    Ok(service_shell::outward(crate::SERVICE)?.timeout(WITHIN).build()?)
}
