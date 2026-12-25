//! Pure string/number transforms shared across generator phases.
//!
//! These mirror the helper functions in the retired generator's shared and
//! rust/edge helper modules so the generated output is byte-for-byte identical.

/// Escapes a string for a TypeScript/Rust double-quoted literal.
///
/// Matches `Convert-StringToTs` / `Convert-PathSourceToTs` (`\` then `"`).
pub fn escape_double_quoted(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Renders a string array as a TypeScript array literal of quoted strings.
///
/// Matches `Convert-StringArrayToTs`.
pub fn string_array_to_ts(values: &[String]) -> String {
    let quoted: Vec<String> = values
        .iter()
        .map(|value| format!("\"{}\"", escape_double_quoted(value)))
        .collect();
    format!("[{}]", quoted.join(", "))
}

fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first == '_' || first.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

/// Spells a registry backend path as the axum route template the API mounts.
///
/// The API finds a request's policy by the template axum's router matched (`MatchedPath`), so
/// the generated table must spell each route exactly as `app.rs` mounts it: axum 0.8 writes a
/// parameter as `{name}`. The registry may write `:name` or `{name}`. A parameter must be a whole
/// segment (`{y}.pbf` is not a route axum mounts here; the API mounts `{y_pbf}`).
pub fn to_axum_route_template(path: &str) -> Result<String, String> {
    if !path.starts_with('/') {
        return Err(format!("backend route '{path}' must start with '/'"));
    }
    let mut segments = Vec::new();
    for segment in path.split('/').skip(1) {
        let parameter = segment.strip_prefix(':').or_else(|| {
            segment
                .strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
        });
        let spelled = match parameter {
            Some(name) if is_identifier(name) => format!("{{{name}}}"),
            Some(_) => {
                return Err(format!(
                    "backend route '{path}' has a parameter segment '{segment}' that is not a whole-segment identifier"
                ))
            }
            None if segment.contains(['{', '}', ':']) => {
                return Err(format!(
                    "backend route '{path}' mixes a parameter with literal text in segment '{segment}'"
                ))
            }
            None => segment.to_string(),
        };
        segments.push(spelled);
    }
    Ok(format!("/{}", segments.join("/")))
}

/// Maps a rate key strategy to a Rust `BackendRateKeyStrategy` variant.
///
/// Matches `Convert-KeyStrategyToRust`.
pub fn key_strategy_to_rust(strategy: &str) -> Result<&'static str, String> {
    match strategy {
        "client_ip" => Ok("BackendRateKeyStrategy::ClientIp"),
        "session_sub" => Ok("BackendRateKeyStrategy::SessionSub"),
        other => Err(format!("Unsupported route rate key_strategy '{other}'")),
    }
}

/// Maps a role name to a Rust `UserRole` variant.
///
/// Matches `Convert-RoleToRust`.
pub fn role_to_rust(role: &str) -> Result<&'static str, String> {
    match role {
        "Admin" => Ok("UserRole::Admin"),
        "Buyer" => Ok("UserRole::Buyer"),
        "Developer" => Ok("UserRole::Developer"),
        "Enterprise" => Ok("UserRole::Enterprise"),
        "Operator" => Ok("UserRole::Operator"),
        "Seller" => Ok("UserRole::Seller"),
        other => Err(format!("Unsupported backend required role '{other}'")),
    }
}

/// Maps a path kind to an AWS `WAFv2` path match operator.
///
/// Matches `Convert-PathKindToAwsWafPathMatch`.
pub fn path_kind_to_aws_waf_path_match(kind: &str) -> Result<&'static str, String> {
    match kind {
        "exact" => Ok("EXACT"),
        "prefix" => Ok("STARTS_WITH"),
        other => Err(format!("Unsupported AWS WAFv2 path kind '{other}'")),
    }
}

/// Computes the 5-minute rate limit from a per-window rate.
///
/// Matches `Convert-RateToFiveMinuteLimit` (`ceil(limit * 300 / window)`).
/// Uses integer ceiling arithmetic so the result is exact and free of any
/// floating-point rounding.
pub fn rate_to_five_minute_limit(
    limit: i64,
    window_seconds: i64,
    key_prefix: &str,
) -> Result<i64, String> {
    if window_seconds <= 0 {
        return Err(format!(
            "Rate window_seconds must be positive for {key_prefix}"
        ));
    }
    let numerator = limit
        .checked_mul(300)
        .ok_or_else(|| "rate limit overflow".to_string())?;
    // Integer ceiling: (numerator + window - 1) / window. Guard the addition too
    // so an extreme limit cannot overflow i64 between the multiply and divide.
    let rounded = numerator
        .checked_add(window_seconds - 1)
        .ok_or_else(|| "rate limit overflow".to_string())?;
    Ok(rounded / window_seconds)
}

/// Resolves an auth `path_source` token to its concrete request path.
///
/// Matches `Resolve-AuthPathSource`.
pub fn resolve_auth_path_source(path_source: &str) -> Result<&'static str, String> {
    match path_source {
        "API.auth.login" => Ok("/api/auth/login"),
        "API.auth.callback" => Ok("/api/auth/callback"),
        "API.auth.refresh" => Ok("/api/auth/refresh"),
        "API.auth.logout" => Ok("/api/auth/logout"),
        "API.auth.signIn" => Ok("/api/auth/sign-in"),
        "API.auth.signInIdp" => Ok("/api/auth/sign-in/idp"),
        "API.auth.signInIdpDone" => Ok("/api/auth/sign-in/idp/done"),
        "API.auth.identity" => Ok("/api/auth/sign-in/identity"),
        "API.auth.identityFinish" => Ok("/api/auth/sign-in/identity/finish"),
        "API.auth.passwordNew" => Ok("/api/auth/sign-in/password/new"),
        other => Err(format!("Unsupported auth path source '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    // ------------------------------------------------------------------
    // rate_to_five_minute_limit — security WAF rate translation.
    // result = ceil(limit * 300 / window), with overflow + window guards.
    // ------------------------------------------------------------------

    #[test]
    fn rate_to_five_minute_limit_exact_division_has_no_ceiling() {
        // 60 req / 60s == 1 req/s == 300 req / 5min, divides exactly.
        assert_eq!(rate_to_five_minute_limit(60, 60, "k").unwrap(), 300);
    }

    #[test]
    fn rate_to_five_minute_limit_rounds_up_on_remainder() {
        // 10 * 300 = 3000; 3000 / 7 = 428.57..., ceiling -> 429.
        assert_eq!(rate_to_five_minute_limit(10, 7, "k").unwrap(), 429);
        // 1 * 300 = 300; 300 / 299 = 1.003..., ceiling -> 2.
        assert_eq!(rate_to_five_minute_limit(1, 299, "k").unwrap(), 2);
        // 1 * 300 = 300; 300 / 300 = 1 exactly, no rounding.
        assert_eq!(rate_to_five_minute_limit(1, 300, "k").unwrap(), 1);
        // 1 * 300 = 300; 300 / 301 = 0.99..., ceiling -> 1.
        assert_eq!(rate_to_five_minute_limit(1, 301, "k").unwrap(), 1);
    }

    #[test]
    fn rate_to_five_minute_limit_zero_limit_is_zero() {
        // A zero base rate must not round up to one.
        assert_eq!(rate_to_five_minute_limit(0, 60, "k").unwrap(), 0);
    }

    #[test]
    fn rate_to_five_minute_limit_window_window_one_second() {
        // 5 req / 1s -> 5 * 300 = 1500 over 5 minutes.
        assert_eq!(rate_to_five_minute_limit(5, 1, "k").unwrap(), 1500);
    }

    #[test]
    fn rate_to_five_minute_limit_rejects_zero_window() {
        let error = rate_to_five_minute_limit(10, 0, "auth-login").unwrap_err();
        assert!(error.contains("window_seconds must be positive"));
        assert!(error.contains("auth-login"));
    }

    #[test]
    fn rate_to_five_minute_limit_rejects_negative_window() {
        let error = rate_to_five_minute_limit(10, -5, "kp").unwrap_err();
        assert!(error.contains("window_seconds must be positive"));
        assert!(error.contains("kp"));
    }

    #[test]
    fn rate_to_five_minute_limit_detects_checked_mul_overflow() {
        // limit * 300 overflows i64 -> checked_mul returns None -> Err.
        let error = rate_to_five_minute_limit(i64::MAX, 60, "kp").unwrap_err();
        assert_eq!(error, "rate limit overflow");
    }

    #[test]
    fn rate_to_five_minute_limit_realistic_large_limit() {
        // A large-but-realistic per-minute rate translates without overflow.
        // 10_000 / 60s -> ceil(10_000 * 300 / 60) = ceil(3_000_000 / 60) = 50_000.
        assert_eq!(rate_to_five_minute_limit(10_000, 60, "kp").unwrap(), 50_000);
    }

    #[test]
    fn rate_to_five_minute_limit_detects_ceiling_add_overflow() {
        // limit * 300 just fits i64, but the ceiling (+ window - 1) addition would
        // overflow; the checked_add guard turns it into an error, not a panic.
        let max_limit = i64::MAX / 300;
        let error = rate_to_five_minute_limit(max_limit, 300, "kp").unwrap_err();
        assert_eq!(error, "rate limit overflow");
    }

    // ------------------------------------------------------------------
    // to_axum_route_template — registry path -> the template app.rs mounts.
    // ------------------------------------------------------------------

    #[test]
    fn axum_template_static_unchanged() {
        assert_eq!(
            to_axum_route_template("/listings/search").unwrap(),
            "/listings/search"
        );
    }

    #[test]
    fn axum_template_colon_parameters_become_braces() {
        assert_eq!(
            to_axum_route_template("/listings/:listing_id/photos/:photo_id").unwrap(),
            "/listings/{listing_id}/photos/{photo_id}"
        );
    }

    #[test]
    fn axum_template_brace_parameters_unchanged() {
        assert_eq!(
            to_axum_route_template("/me/notifications/{id}/read").unwrap(),
            "/me/notifications/{id}/read"
        );
    }

    #[test]
    fn axum_template_rejects_parameter_with_suffix() {
        let error = to_axum_route_template("/tiles/{z}/{x}/{y}.pbf").unwrap_err();
        assert!(error.contains("{y}.pbf"));
        let error = to_axum_route_template("/tiles/:z/:x/:y.pbf").unwrap_err();
        assert!(error.contains(":y.pbf"));
    }

    #[test]
    fn axum_template_rejects_relative_path() {
        assert!(to_axum_route_template("listings").is_err());
    }
}
