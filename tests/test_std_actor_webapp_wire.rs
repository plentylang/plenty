//! `std.actor.webapp.wire`: Phoenix version 2 frames, byte for byte. The
//! vectors come from phoenix.js's own serializer; `vectors.mjs` beside them
//! regenerates the file.
mod support;
use support::{hex, run_stdout, write_file};

const PROGRAM: &str = include_str!("fixtures/actor_webapp/wire.plenty");
const VECTORS: &str = include_str!("fixtures/actor_webapp/phoenix_vectors.txt");

/// Runs one operation per case and returns one line per case.
fn answers(cases: &[String]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cases.txt");
    write_file(&path, &cases.join("\n"));
    let output = run_stdout(&PROGRAM.replace("CASES)", &format!("{:?})", path.to_str().unwrap())));
    let lines: Vec<String> = output.lines().map(str::to_owned).collect();
    assert_eq!(lines.len(), cases.len(), "{output}");
    lines
}

/// Compares each case's line; an expectation ending in `*` is a prefix.
fn check(cases: &[(String, &str)]) {
    let inputs: Vec<String> = cases.iter().map(|case| case.0.clone()).collect();
    for ((case, expected), actual) in cases.iter().zip(answers(&inputs)) {
        let actual = actual.replace("std.actor.webapp.wire.", "");
        let matched = match expected.strip_suffix('*') {
            Some(prefix) => actual.starts_with(prefix),
            None => actual == *expected,
        };
        assert!(
            matched,
            "{case}\n  expected {expected}\n  actual   {actual}"
        );
    }
}

fn decode_text(limit: usize, text: &str) -> String {
    format!("decode_text\t{limit}\t{}", hex(text.as_bytes()))
}

fn decode_binary(limit: usize, data: &[u8]) -> String {
    format!("decode_binary\t{limit}\t{}", hex(data))
}

/// `fields` are join_ref, ref, topic, and the event or status.
fn encode(limit: usize, operation: &str, fields: [&str; 4], kind: &str, payload: &[u8]) -> String {
    let fields = fields.map(|field| match field {
        "-" => field.to_owned(),
        _ => hex(field.as_bytes()),
    });
    format!(
        "{operation}\t{limit}\t{}\t{kind}\t{}",
        fields.join("\t"),
        hex(payload)
    )
}

#[test]
fn matches_the_phoenix_js_serializer() {
    let mut cases = Vec::new();
    for line in VECTORS.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let (input, expected) = match fields[0] {
            "client" => (&fields[1..3], fields[3..].join("\t")),
            "server" => (&fields[1..8], fields[8..].join("\t")),
            other => panic!("unknown vector {other}"),
        };
        let rest = input[1..].join("\t");
        cases.push((format!("{}\t65536\t{rest}", input[0]), expected.clone()));
        if fields[0] == "server" && fields[6] == "json" {
            cases.push((format!("{}_encoded\t65536\t{rest}", input[0]), expected));
        }
    }
    assert_eq!(cases.len(), 25);
    let cases: Vec<(String, &str)> = cases
        .iter()
        .map(|(case, expected)| (case.clone(), expected.as_str()))
        .collect();
    check(&cases);
}

#[test]
fn rejects_malformed_text_frames() {
    let json = "error WireError.Json*";
    let shape = "error WireError.Shape";
    let too_long = "error WireError.FieldTooLong";
    let long = "x".repeat(256);
    // Accepted, so that a server can refuse it by name.
    let long_topic = format!("31\t31\t{}\t65\tjson\t7b7d", hex(long.as_bytes()));
    let nested = |depth| {
        let payload = "[".repeat(depth) + &"]".repeat(depth);
        format!(r#"[null,null,"t","e",{payload}]"#)
    };
    let deepest = format!("-\t-\t74\t65\tjson\t{}{}", "5b".repeat(32), "5d".repeat(32));
    check(&[
        (decode_text(100, ""), json),
        (decode_text(100, "[1,"), json),
        (decode_text(100, r#"["1","1","t","e",{}] x"#), json),
        (decode_text(100, r#"["1","1","t","e",{"a":1,"a":2}]"#), json),
        (decode_text(100, "{}"), shape),
        (decode_text(100, "[]"), shape),
        (decode_text(100, r#"["1","1","t","e"]"#), shape),
        (decode_text(100, r#"["1","1","t","e",{},1]"#), shape),
        (decode_text(100, r#"[1,"1","t","e",{}]"#), shape),
        (decode_text(100, r#"["1",1,"t","e",{}]"#), shape),
        (decode_text(100, r#"["1","1",null,"e",{}]"#), shape),
        (decode_text(100, r#"["1","1","t",null,{}]"#), shape),
        (
            decode_text(999, &format!(r#"["1","1","{long}","e",{{}}]"#)),
            &long_topic,
        ),
        (
            decode_text(999, &format!(r#"["{long}","1","t","e",{{}}]"#)),
            too_long,
        ),
        (decode_text(999, &nested(33)), "error WireError.TooComplex"),
        (decode_text(999, &nested(32)), &deepest),
        (
            decode_text(19, r#"["1","1","t","e",{}]"#),
            "error WireError.TooLarge",
        ),
        (
            decode_text(20, r#"["1","1","t","e",{}]"#),
            "31\t31\t74\t65\tjson\t7b7d",
        ),
    ]);
}

#[test]
fn a_payload_with_too_many_values_is_not_parsed() {
    let complex = "error WireError.TooComplex";
    let frame = |payload: &str| format!(r#"["1","2","t","e",{payload}]"#);
    let list = |value: &str, count: usize| format!("[{}]", vec![value; count].join(","));
    let accepted = |payload: &str| format!("31\t32\t74\t65\tjson\t{}", hex(payload.as_bytes()));
    let without = |text: &str| {
        let line = decode_text(65536, text);
        line.replacen("decode_text", "without_payload", 1)
    };
    let nothing = accepted("null");
    let mut cases = Vec::new();
    // The list counts too, and a key does not. No punctuation in a text does.
    for (value, each) in [
        ("0", 1),
        ("-1.5", 1),
        ("null", 1),
        ("[]", 1),
        ("{}", 1),
        (r#""""#, 1),
        (r#""a,[{:]}""#, 1),
        (r#""\"[,\\""#, 1),
        ("[0]", 2),
        (r#"{"a":0}"#, 2),
        (r#"{"a":"b","c":[true,false]}"#, 5),
    ] {
        let most = 1023 / each;
        let fits = list(value, most);
        cases.push((decode_text(65536, &frame(&fits)), accepted(&fits)));
        cases.push((without(&frame(&fits)), accepted(&fits)));
        // The rest of the 1023, and one more.
        let mut over = list(value, most);
        over.pop();
        over += &",0".repeat(1024 - most * each);
        over.push(']');
        cases.push((decode_text(65536, &frame(&over)), complex.to_owned()));
        cases.push((without(&frame(&over)), nothing.clone()));
        let spaced = frame(&over).replace(",0", " ,\n 0 ");
        cases.push((without(&spaced), nothing.clone()));
    }
    let deep = "[".repeat(33) + &"]".repeat(33);
    cases.push((without(&frame(&deep)), nothing.clone()));
    // Nothing can be answered when the excess is elsewhere.
    let many = list("0", 2000);
    for text in [
        many.clone(),
        format!(r#"[{many},"2","t","e",{{}}]"#),
        format!(r#"["1","2","t",{many},{{}}]"#),
        format!(r#"["1","2","t","e",{{}},{many}]"#),
        "[".repeat(60000),
    ] {
        cases.push((decode_text(65536, &text), complex.to_owned()));
        cases.push((without(&text), complex.to_owned()));
    }
    let shape = format!(r#"["1","2",3,"e",{many}]"#);
    cases.push((without(&shape), "error WireError.Shape".to_owned()));
    let cases: Vec<(String, &str)> = cases
        .iter()
        .map(|(case, expected)| (case.clone(), expected.as_str()))
        .collect();
    check(&cases);
}

#[test]
fn rejects_malformed_binary_frames() {
    let truncated = "error WireError.Truncated";
    let text = "error WireError.InvalidText";
    check(&[
        (decode_binary(100, b""), truncated),
        (decode_binary(100, &[0]), truncated),
        (decode_binary(100, &[0, 1, 1, 1]), truncated),
        (decode_binary(100, b"\x00\x01\x01\x01\x01jrt"), truncated),
        (decode_binary(100, &[0, 255, 255, 255, 255]), truncated),
        // Only a server sends replies and broadcasts.
        (
            decode_binary(100, &[1, 0, 0, 0, 0]),
            "error WireError.UnknownKind(1)",
        ),
        (
            decode_binary(100, &[2, 0, 0]),
            "error WireError.UnknownKind(2)",
        ),
        (decode_binary(100, b"\x00\x00\x00\x01\x01\xffe"), text),
        (decode_binary(100, b"\x00\x01\x00\x01\x01\xffte"), text),
        (
            decode_binary(7, b"\x00\x00\x00\x01\x01te\x09"),
            "error WireError.TooLarge",
        ),
        (
            decode_binary(8, b"\x00\x00\x00\x01\x01te\x09"),
            "-\t-\t74\t65\tbinary\t09",
        ),
    ]);
}

#[test]
fn bounds_encoded_frames() {
    let long = "x".repeat(256);
    let too_long = "error WireError.FieldTooLong";
    let too_large = "error WireError.TooLarge";
    let mut cases = Vec::new();
    for (kind, payload) in [("json", b"{}".as_slice()), ("binary", b"abc")] {
        for (operation, fields) in [
            ("push", [long.as_str(), "-", "t", "e"]),
            ("push", ["1", "-", &long, "e"]),
            ("reply", ["1", &long, "t", "ok"]),
            ("reply", ["1", "1", "t", &long]),
            ("broadcast", ["-", "-", "t", &long]),
            ("broadcast", ["-", "-", &long, "e"]),
            ("ending", ["1", "-", &long, "phx_close"]),
        ] {
            cases.push((encode(999, operation, fields, kind, payload), too_long));
        }
    }
    let text = r#"[null,null,"t","e",{}]"#;
    let text_wire = format!("text\t{}", hex(text.as_bytes()));
    let binary_wire = format!("binary\t{}", hex(b"\x02\x01\x01teabc"));
    let fields = ["-", "-", "t", "e"];
    for operation in ["broadcast", "broadcast_encoded"] {
        let json = |limit| encode(limit, operation, fields, "json", b"{}");
        cases.extend([
            (json(0), too_large),
            (json(text.len() - 1), too_large),
            (json(text.len()), text_wire.as_str()),
        ]);
    }
    // Phoenix repeats the join reference as the message's own.
    let closing = r#"["1","1","t","phx_close",{}]"#;
    let closing_wire = format!("text\t{}", hex(closing.as_bytes()));
    let ending = |limit| encode(limit, "ending", ["1", "-", "t", "phx_close"], "json", b"{}");
    cases.extend([
        (ending(closing.len() - 1), too_large),
        (ending(closing.len()), closing_wire.as_str()),
    ]);
    let binary = |limit| encode(limit, "broadcast", fields, "binary", b"abc");
    cases.extend([
        (binary(2), too_large),
        (binary(7), too_large),
        (binary(8), binary_wire.as_str()),
    ]);
    check(&cases);
}
