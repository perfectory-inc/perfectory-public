//! The documents of a case, each asked on its own; one with rounds (현황조사·감정평가 회차) for its newest round, then for every
//! other round the answer lists.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Context as _;
use futures_util::stream::{self, StreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use tokio::time::Instant;

use super::{
    asking::{at, body, constant, Answer, Asking, Question},
    due::Listed,
    text, PARTS,
};
use crate::bronze_line_objects::JsonLinesWriter;

/// A case's documents, in the order they are asked. The last is the 사건상세, so that its line says the others were asked.
#[derive(Clone, Debug, Deserialize)]
pub struct CaseDocuments {
    /// The request's fields that name the case.
    pub key_fields: Vec<String>,
    pub documents: Vec<CaseDocument>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CaseDocument {
    pub dataset_slug: String,
    pub operation: String,
    path: String,
    pace_group: String,
    headers: BTreeMap<String, String>,
    pub request_object: String,
    request_constants: BTreeMap<String, String>,
    /// The request's field that names a round, of a document with rounds.
    round_field: Option<String>,
    /// Where an answer lists the case's rounds.
    rounds_pointer: Option<String>,
    /// Where an answer says which round it is.
    answered_round_pointer: Option<String>,
}

impl CaseDocuments {
    /// The document that says how far the case is.
    ///
    /// # Errors
    /// There is no document.
    pub fn case_detail(&self) -> anyhow::Result<&CaseDocument> {
        self.documents.last().context("a case has no document")
    }

    /// The request of `document` for `round`; the newest one when none is named.
    pub(super) fn body(
        &self,
        document: &CaseDocument,
        case: &str,
        round: Option<&str>,
    ) -> JsonValue {
        let case = self.key_fields.iter().zip(case.split(PARTS));
        let case = case.map(|(field, part)| (field.clone(), json!(part)));
        let round = document
            .round_field
            .iter()
            .map(|field| (field.clone(), json!(round.unwrap_or_default())));
        body(
            &document.request_object,
            case.chain(constant(&document.request_constants))
                .chain(round),
        )
    }
}

impl CaseDocument {
    /// The rounds an answer lists other than its own.
    fn other_rounds(&self, data: &JsonValue) -> BTreeSet<String> {
        let (Some(listed), Some(field)) = (&self.rounds_pointer, &self.round_field) else {
            return BTreeSet::new();
        };
        let own = self.answered_round_pointer.as_deref();
        let own = own.and_then(|own| at(data, own)).and_then(text);
        let listed = at(data, listed).and_then(JsonValue::as_array);
        listed
            .into_iter()
            .flatten()
            .filter_map(|round| text(&round[field]))
            .filter(|round| Some(round) != own.as_ref())
            .collect()
    }
}

/// What a run read of the cases; their lines went to Bronze as they came.
#[derive(Debug, Default, Serialize)]
pub struct Cases {
    /// How many were due.
    due: usize,
    /// Of them, those that left the list: only their 사건상세 is asked.
    left: usize,
    asked: usize,
    requests: usize,
    failed: usize,
}

/// Asks every document of `asked`, then the 사건상세 of `left`, until `until`: each document's lines go to its writer of
/// `into` as they come, a 사건상세 to `said` too. A case the time cuts short keeps what it got and is due again.
///
/// # Errors
/// `source.yaml` has no such pace group, or the store or the ledger refuses.
pub async fn read(
    documents: &CaseDocuments,
    asking: &Asking<'_>,
    asked: &[Listed],
    left: &[Listed],
    into: &mut [JsonLinesWriter<'_>],
    said: &mut (dyn FnMut(&str) -> anyhow::Result<()> + Send),
    until: Instant,
) -> anyhow::Result<Cases> {
    let last = documents.documents.len().saturating_sub(1);
    // Built here, run only as the stream polls them: a closure held by the stream is not general enough to be sent.
    let mut reads = Vec::new();
    for (cases, first) in [(asked, 0), (left, last)] {
        for case in cases {
            reads.push(one(documents, asking, case, first, until));
        }
    }
    let mut read = Cases {
        due: reads.len(),
        left: left.len(),
        ..Cases::default()
    };
    let at_once = asking.at_once(&documents.case_detail()?.pace_group);
    let mut cases = stream::iter(reads).buffered(at_once);
    while let Some(case) = cases.next().await {
        let (answers, whole) = case?;
        let mut lines = vec![Vec::new(); documents.documents.len()];
        for (document, answer) in answers {
            read.requests += 1;
            read.failed += usize::from(answer.read.is_err());
            lines[document].push(answer.into_line());
        }
        JsonLinesWriter::push_together(into, &lines).await?;
        for line in &lines[last] {
            said(line)?;
        }
        if !whole {
            break;
        }
        read.asked += 1;
    }
    Ok(read)
}

/// The answers of one case's documents from the `first` on, and whether there was time for all of them.
async fn one(
    documents: &CaseDocuments,
    asking: &Asking<'_>,
    case: &Listed,
    first: usize,
    until: Instant,
) -> anyhow::Result<(Vec<(usize, Answer)>, bool)> {
    let mut answers = Vec::new();
    for (index, document) in documents.documents.iter().enumerate().skip(first) {
        let question = |round: Option<&str>| Question {
            operation: &document.operation,
            path: &document.path,
            headers: &document.headers,
            pace_group: &document.pace_group,
            body: documents.body(document, &case.key, round),
            print: Some(&case.print),
        };
        let Some(newest) = asking.ask(question(None), until).await? else {
            return Ok((answers, false));
        };
        let others = document.other_rounds(newest.data());
        answers.push((index, newest));
        for round in others {
            let Some(answer) = asking.ask(question(Some(&round)), until).await? else {
                return Ok((answers, false));
            };
            answers.push((index, answer));
        }
    }
    Ok((answers, true))
}
