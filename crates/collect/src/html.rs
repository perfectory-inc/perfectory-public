//! What the readers of a provider's pages share.

use scraper::{ElementRef, Selector};

/// A CSS selector.
///
/// # Errors
/// `text` is none.
pub fn selector(text: &str) -> anyhow::Result<Selector> {
    Selector::parse(text).map_err(|error| anyhow::anyhow!("selector {text:?}: {error:?}"))
}

/// Whether a page that is not the one asked for asks to sign in: it holds a password's field, or is no more than a script
/// that goes to a login. A page that was asked for may link to a login too, so only its reader can say.
#[must_use]
pub fn asks_to_sign_in(page: &str) -> bool {
    let bare = |letter: &char| !letter.is_whitespace() && !matches!(letter, '"' | '\'');
    let page: String = page.chars().filter(bare).collect();
    let page = page.to_ascii_lowercase();
    let sends_there = page.contains("location") && page.contains("login");
    page.contains("type=password") || (sends_there && !page.contains("<ahref"))
}

/// An element's text, its runs of white space folded to one space.
#[must_use]
pub fn folded(element: ElementRef<'_>) -> String {
    let text: String = element.text().collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_asks_to_sign_in_by_its_password_or_by_going_to_a_login() {
        for login in [
            "<form><input name=\"pw\" TYPE='Password'></form>",
            "<script>alert('로그인이 필요합니다'); location.href = \"/member/login.do\";</script>",
            "<script>top.location.replace('/Login')</script>",
        ] {
            assert!(asks_to_sign_in(login), "{login}");
        }
        for other in [
            "",
            "점검 중입니다",
            "<script>location.href = '/error.do'</script>",
            // A page of the site, whose menu links to its login.
            "<a href=\"/login\">로그인</a><script>location.hash = ''</script>",
            include_str!("sources/factoryon/list.html"),
            include_str!("sources/kicox/post.html"),
        ] {
            assert!(!asks_to_sign_in(other), "{other}");
        }
    }
}
