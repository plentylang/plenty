//! `std.actor.webapp.origin`: which pages may open a socket. Expectations
//! come from RFC 6454, the browser's serialization of an origin, and the
//! rules on the module's reference page.
mod support;

const FIXTURE: &str = include_str!("fixtures/actor_webapp/origin.plenty");

fn run(body: &str) -> String {
    let body: String = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect();
    support::run_file_stdout(&format!(
        "{FIXTURE}\ndef main() -> Result[(), Fault]:\n{body}    Ok(())\n"
    )) + "\n"
}

/// Judges each `(host, origin, verdict)` under rules built by `rules`.
fn table(rules: &str, cases: &[(&str, &str, &str)]) {
    let mut body = format!("rules = {rules}?\n");
    let mut expected = String::new();
    for (host, origin, verdict) in cases {
        body += &format!("show(&rules, {host:?}, {origin:?})?\n");
        expected += &format!("{verdict} {host} {origin}\n");
    }
    assert_eq!(run(&body), expected);
}

#[test]
fn same_host_needs_the_same_host_and_port() {
    table(
        "configured(SameHost.Allow, &[]?)",
        &[
            ("example.com", "https://example.com", "allowed"),
            ("example.com", "http://example.com", "allowed"),
            ("EXAMPLE.com", "HTTPS://example.COM", "allowed"),
            // Explicit default ports are the same origin.
            ("example.com:443", "https://example.com", "allowed"),
            ("example.com", "https://example.com:443", "allowed"),
            ("example.com:", "https://example.com", "allowed"),
            ("example.com:80", "http://example.com", "allowed"),
            ("localhost:4000", "http://localhost:4000", "allowed"),
            ("127.0.0.1:4000", "http://127.0.0.1:4000", "allowed"),
            ("[::1]:4000", "http://[::1]:4000", "allowed"),
            ("[::1]", "http://[::1]", "allowed"),
            ("example.com.", "https://example.com.", "allowed"),
            // Another port is another origin.
            ("example.com:80", "https://example.com", "refused"),
            ("example.com:443", "http://example.com", "refused"),
            ("example.com:8443", "https://example.com", "refused"),
            ("example.com", "https://example.com:8443", "refused"),
            ("localhost:4000", "http://localhost:4001", "refused"),
            ("[::1]:4000", "http://[::1]:4001", "refused"),
            // Another host is another origin, however similar.
            ("example.com", "https://evil.com", "refused"),
            ("example.com", "https://example.com.evil.com", "refused"),
            ("example.com", "https://evilexample.com", "refused"),
            ("example.com", "https://sub.example.com", "refused"),
            ("sub.example.com", "https://example.com", "refused"),
            ("example.com", "https://example.com.", "refused"),
            ("example.com", "https://example.co", "refused"),
            ("[::1]", "http://[::2]", "refused"),
            ("localhost", "http://127.0.0.1", "refused"),
        ],
    );
}

#[test]
fn malformed_origins_are_invalid() {
    let long = format!("https://{}example.com", "a.".repeat(200));
    let label = format!("https://{}.com", "a".repeat(64));
    let origins = [
        "",
        "null",
        "*",
        "example.com",
        "//example.com",
        "https:example.com",
        "https:/example.com",
        "https://",
        "https://:443",
        "https:///example.com",
        "https://example.com/",
        "https://example.com/path",
        "https://example.com?x",
        "https://example.com#x",
        "https://user@example.com",
        "https://evil.com@example.com",
        "https://example.com:443@evil.com",
        "https://example.com\\evil.com",
        "https://example.com%00.evil.com",
        "https://example%2ecom",
        "https://example.com:",
        "https://example.com:0",
        "https://example.com:65536",
        "https://example.com:0443",
        "https://example.com:+443",
        "https://example.com:44x",
        "https://example.com:443:443",
        "https://.example.com",
        "https://example..com",
        "https://example.com..",
        "https://.",
        "https://*.example.com",
        "https://example.com https://evil.com",
        "https://example.com, https://evil.com",
        " https://example.com",
        "https://example.com ",
        "https://exam\tple.com",
        "https://exämple.com",
        "ws://example.com",
        "wss://example.com",
        "ftp://example.com",
        "file://",
        "chrome-extension://abcdefgh",
        "javascript://example.com",
        "http://::1",
        "http://[::1",
        "http://[]",
        "http://[::1]x",
        "http://[::1%25eth0]",
        "http://[::1]]",
        &label,
        &long,
    ];
    let cases: Vec<_> = origins
        .iter()
        .map(|origin| ("example.com", *origin, "invalid"))
        .collect();
    // Allowing the host by every rule must not rescue a malformed value.
    table(
        r#"configured(SameHost.Allow, &["https://example.com", "https://*.example.com"]?)"#,
        &cases,
    );
}

#[test]
fn missing_and_repeated_fields() {
    let output = run(r#"
mut rules = configured(SameHost.Allow, &["https://a.example"]?)?
print(name(judge(&rules, "example.com", &[]?)?))?
print(name(judge(&rules, "example.com", &["https://example.com", "https://example.com"]?)?))?
print(name(judge(&rules, "example.com", &["https://evil.com", "https://example.com"]?)?))?
rules.allow_missing()
print(name(judge(&rules, "example.com", &[]?)?))?
print(name(judge(&rules, "example.com", &[""]?)?))?
print(name(judge(&rules, "example.com", &["null"]?)?))?
print(name(judge(&rules, "example.com", &["https://evil.com"]?)?))?
print(name(judge(&rules, "example.com", &["https://example.com", "https://example.com"]?)?))?
# An HTTP/1.0 request has no host to compare with.
head = RequestHead("GET", "/", 0, [Header("Origin", "https://example.com")]?)
print(name(rules.check(&head, &std.http.request_target(&head)?)))?
"#);
    assert_eq!(
        output,
        "missing\ninvalid\ninvalid\nallowed\ninvalid\ninvalid\nrefused\ninvalid\nrefused\n"
    );
}

#[test]
fn https_only_and_refuse_narrow_the_same_host_rule() {
    table(
        r#"configured(SameHost.HttpsOnly, &["http://localhost:4000"]?)"#,
        &[
            ("example.com", "https://example.com", "allowed"),
            ("example.com", "http://example.com", "refused"),
            ("localhost:4000", "http://localhost:4000", "allowed"),
        ],
    );
    table(
        r#"configured(SameHost.Refuse, &["https://example.com"]?)"#,
        &[
            ("internal:8080", "https://example.com", "allowed"),
            // DNS rebinding: the attacker's name reaches this server.
            ("evil.com", "https://evil.com", "refused"),
            ("internal:8080", "http://internal:8080", "refused"),
        ],
    );
}

#[test]
fn configured_origins_match_scheme_host_and_port() {
    table(
        r#"configured(SameHost.Refuse, &["https://One.example", "http://two.example:8080", "https://*.Three.example", "https://*.four.example:444", "http://[2001:DB8::1]:81"]?)"#,
        &[
            ("x", "https://one.example", "allowed"),
            ("x", "https://ONE.example:443", "allowed"),
            ("x", "http://one.example", "refused"),
            ("x", "http://one.example:443", "refused"),
            ("x", "https://a.one.example", "refused"),
            ("x", "http://two.example:8080", "allowed"),
            ("x", "http://two.example", "refused"),
            ("x", "https://two.example:8080", "refused"),
            ("x", "https://a.three.example", "allowed"),
            ("x", "https://b.a.THREE.example", "allowed"),
            // The wildcard is for subdomains, not the domain itself.
            ("x", "https://three.example", "refused"),
            ("x", "https://evilthree.example", "refused"),
            ("x", "https://a.three.example.evil.com", "refused"),
            ("x", "https://.three.example", "invalid"),
            ("x", "http://a.three.example", "refused"),
            ("x", "https://a.three.example:8443", "refused"),
            ("x", "https://a.four.example:444", "allowed"),
            ("x", "https://a.four.example", "refused"),
            ("x", "http://[2001:db8::1]:81", "allowed"),
        ],
    );
}

#[test]
fn unusable_configured_origins_are_errors() {
    let origins = [
        "",
        "*",
        "example.com",
        "//example.com",
        "https://",
        "https://*",
        "https://*.",
        "https://*.com",
        "https://*.com.",
        "https://*.*.example.com",
        "https://a.*.example.com",
        "https://*example.com",
        "https://*.127.0.0.1",
        "https://*.[::1]",
        "https://*.[::1.2.3.4]",
        "https://*..example.com",
        "https://example.com/",
        "https://example.com:",
        "https://example.com:0",
        "wss://example.com",
        "null",
    ];
    let mut body = "mut rules = configured(SameHost.Refuse, &[]?)?\n".to_string();
    for origin in origins {
        body += &format!("print(str.repr(rules.allow({origin:?}))?)?\n");
    }
    body += "print(std.report.to_string(&OriginError.InvalidOrigin, 512, 4)?)?\n";
    let output = run(&body);
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(lines.len(), origins.len() + 1, "{output}");
    for (line, origin) in lines.iter().zip(origins) {
        assert!(line.contains("InvalidOrigin"), "{origin}: {line}");
    }
    assert!(lines[origins.len()].contains("http:// or https://"));
}

/// Allowed one-edit mutants of `origin`, and how many were tried.
fn allowed_mutants(rules: &str, host: &str, origin: &str) -> Vec<String> {
    let output = run(&format!(
        "rules = {rules}?\nmutants(&rules, {host:?}, {origin:?})?"
    ));
    let mut lines: Vec<String> = output.lines().map(str::to_string).collect();
    let tried = lines.pop().unwrap();
    assert_eq!(tried, format!("tried {}", origin.len() * 127 * 2));
    lines
}

#[test]
fn no_single_edit_of_an_origin_is_mistaken_for_it() {
    let exact = "https://example.com:8443";
    for (rules, host) in [
        (
            r#"configured(SameHost.Refuse, &["https://example.com:8443"]?)"#,
            "x",
        ),
        (
            r#"configured(SameHost.HttpsOnly, &[]?)"#,
            "example.com:8443",
        ),
    ] {
        let allowed = allowed_mutants(rules, host, exact);
        assert!(
            allowed.len() >= exact.len(),
            "each position's own byte: {allowed:?}"
        );
        for mutant in allowed {
            assert!(mutant.eq_ignore_ascii_case(exact), "{mutant}");
        }
    }
    let rules = r#"configured(SameHost.Refuse, &["https://*.example.com"]?)"#;
    for mutant in allowed_mutants(rules, "x", "https://ab.example.com") {
        let lower = mutant.to_ascii_lowercase();
        let labels = lower
            .strip_prefix("https://")
            .and_then(|rest| rest.strip_suffix(".example.com"))
            .unwrap_or_else(|| panic!("{mutant}"));
        assert!(
            labels.split('.').all(|label| !label.is_empty()
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')),
            "{mutant}"
        );
    }
}

#[test]
fn a_copy_has_the_same_rules_and_is_independent() {
    let output = run(r#"
mut rules = configured(SameHost.HttpsOnly, &["https://a.com", "http://*.b.com:81"]?)?
before = rules.copy()?
rules.allow_missing()
rules.allow("https://c.com")?
after = rules.copy()?
drop(rules)
for origin in ["https://a.com", "http://x.b.com:81", "http://b.com:81", "https://h.com", "http://h.com", "https://c.com"]?:
    show(&before, "h.com", origin)?
print(name(judge(&before, "h.com", &[]?)?))?
print(name(judge(&after, "h.com", &[]?)?))?
show(&after, "h.com", "https://c.com")?
"#);
    assert_eq!(
        output,
        "allowed h.com https://a.com
allowed h.com http://x.b.com:81
refused h.com http://b.com:81
allowed h.com https://h.com
refused h.com http://h.com
refused h.com https://c.com
missing
allowed
allowed h.com https://c.com
"
    );
}
