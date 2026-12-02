// Fixture for tools/semgrep/rules/job-outcome-goes-through-pipes.yml (`opengrep scan --test`). Not compiled.

fn by_hand(changed: bool) {
    // ruleid: job-outcome-goes-through-pipes
    println!("foundation-job-outcome {}", if changed { "changed" } else { "unchanged" });
    // ruleid: job-outcome-goes-through-pipes
    println!("foundation-job-not-ready the table holds no snapshot yet");
}

fn through_the_reporter(changed: bool) {
    // ok: job-outcome-goes-through-pipes
    foundation_publisher_core::pipes::not_ready("the table holds no snapshot yet");
    // ok: job-outcome-goes-through-pipes
    foundation_publisher_core::pipes::outcome(if changed { "changed" } else { "unchanged" }, None);
}
