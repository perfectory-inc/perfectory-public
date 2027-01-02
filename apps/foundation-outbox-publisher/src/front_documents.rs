//! The front's own lists of the files it serves by name and of those it keeps shut (`documents.json` and `originals.json` of
//! apps/edge/foundation-by-pnu-gateway/src).

use std::collections::HashSet;

use anyhow::Context as _;
use foundation_shared_kernel::Sha256Hex;
use serde::Deserialize;

const SERVED: &str = include_str!("../../edge/foundation-by-pnu-gateway/src/documents.json");
const SHUT: &str = include_str!("../../edge/foundation-by-pnu-gateway/src/originals.json");

/// The first twelve digits of the SHA-256 of each one's name, which is the hash of the file.
#[derive(Deserialize)]
struct Names {
    files: HashSet<String>,
}

impl Names {
    fn has(&self, name: &str) -> bool {
        self.files
            .contains(&Sha256Hex::of(name.as_bytes()).as_str()[..12])
    }
}

pub(crate) struct FrontDocuments {
    served: Names,
    shut: Names,
}

impl FrontDocuments {
    /// # Errors
    /// A list is not what it was.
    pub(crate) fn read() -> anyhow::Result<Self> {
        Ok(Self {
            served: serde_json::from_str(SERVED)
                .context("the front's list of documents it serves")?,
            shut: serde_json::from_str(SHUT).context("the front's list of files it keeps shut")?,
        })
    }

    /// Whether the front names the file whose hash is `name`.
    pub(crate) fn names(&self, name: &str) -> bool {
        self.served.has(name)
    }

    /// Whether the front serves the file whose hash is `name` at no address, wherever it stands.
    pub(crate) fn keeps_shut(&self, name: &str) -> bool {
        self.shut.has(name)
    }
}
