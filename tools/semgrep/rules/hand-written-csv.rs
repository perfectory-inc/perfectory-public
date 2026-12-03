// Fixture for tools/semgrep/rules/hand-written-csv.yml (`opengrep scan --test`). Not compiled.

// The billing reader before W126: a quote state toggled per character of a `.lines()` line.
fn parse_csv_record(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(ch) = chars.next() {
        match ch {
            // ruleid: csv-goes-through-the-csv-crate-or-duckdb
            '"' if in_quotes && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            // ruleid: csv-goes-through-the-csv-crate-or-duckdb
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => fields.push(std::mem::take(&mut field)),
            _ => field.push(ch),
        }
    }
    fields.push(field);
    fields
}

// The tile bake's writer before W126.
fn csv_field(value: &str) -> String {
    // ruleid: csv-goes-through-the-csv-crate-or-duckdb
    format!("\"{}\"", value.replace('"', "\"\""))
}

// The COPY writer before W126.
fn push_copy_csv_field(buffer: &mut Vec<u8>, value: &str) {
    for byte in value.bytes() {
        if byte == b'"' {
            // ruleid: csv-goes-through-the-csv-crate-or-duckdb
            buffer.extend_from_slice(b"\"\"");
        } else {
            buffer.push(byte);
        }
    }
}

// A byte-wise reader's quote state.
fn next_state(byte: u8, field: &[u8]) -> bool {
    match byte {
        // ruleid: csv-goes-through-the-csv-crate-or-duckdb
        b'"' if field.is_empty() => true,
        _ => false,
    }
}

fn through_the_crate(rows: &[[&str; 2]]) -> anyhow::Result<Vec<u8>> {
    // ok: csv-goes-through-the-csv-crate-or-duckdb
    let mut writer = csv::WriterBuilder::new()
        .quote_style(csv::QuoteStyle::Always)
        .from_writer(Vec::new());
    for row in rows {
        writer.write_record(row)?;
    }
    Ok(writer.into_inner()?)
}

fn expected_bytes() -> &'static str {
    // ok: csv-goes-through-the-csv-crate-or-duckdb
    "\"say \"\"hi\"\"\",\"\"\n"
}

fn unquoted(value: &str) -> &str {
    // ok: csv-goes-through-the-csv-crate-or-duckdb
    value.trim_matches('"')
}
