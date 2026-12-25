//! What the readers of a provider's pages share.

use scraper::{ElementRef, Selector};

/// A CSS selector.
///
/// # Errors
/// `text` is none.
pub fn selector(text: &str) -> anyhow::Result<Selector> {
    Selector::parse(text).map_err(|error| anyhow::anyhow!("selector {text:?}: {error:?}"))
}

/// An element's text, its runs of white space folded to one space.
#[must_use]
pub fn folded(element: ElementRef<'_>) -> String {
    let text: String = element.text().collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
