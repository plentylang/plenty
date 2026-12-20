//! `std.encoding`: canonical binary codecs and integer/IEEE float packing over `Bytes`.
mod support;
use support::{check_file_error as rejected, hex};

const HEADER: &str = "import std.bytes\nimport std.encoding\nfrom std.bytes import Bytes\nfrom std.encoding import Endian, EncodingError\n";

fn program(body: &str) -> String {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    format!(
        "{HEADER}def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | OverflowError[i64] | ZeroDivisionError | std.encoding.EncodingError]:\n{body}    Ok(())\n"
    )
}

/// Runs a program and shortens the qualified names in rendered results.
fn output(source: &str) -> String {
    output_with_optimization(source, false)
}

fn output_with_optimization(source: &str, optimize: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let executable = dir.path().join("program");
    std::fs::write(&path, source).unwrap();
    let options = plenty::CompileOptions {
        optimize,
        test_hooks: true,
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&path, &executable, None, &options)
        .unwrap_or_else(|error| panic!("{source}\n{error}"));
    let output = std::process::Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("std.encoding.EncodingError", "E")
        .replace("std.bytes.Bytes", "Bytes")
}

fn native(body: &str, expected: &str) {
    assert_eq!(
        output(&program(body)),
        expected.trim_matches('\n'),
        "{body}"
    );
}

/// Independent reference encoder for known-answer comparison.
fn reference_base64(data: &[u8], url: bool) -> String {
    let alphabet: Vec<char> = if url {
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    } else {
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
    }
    .chars()
    .collect();
    let mut text = String::new();
    for chunk in data.chunks(3) {
        let mut group = [0u8; 3];
        group[..chunk.len()].copy_from_slice(chunk);
        let bits = u32::from(group[0]) << 16 | u32::from(group[1]) << 8 | u32::from(group[2]);
        for position in 0..4 {
            if position <= chunk.len() {
                text.push(alphabet[(bits >> (18 - 6 * position) & 63) as usize]);
            } else if !url {
                text.push('=');
            }
        }
    }
    text
}

#[test]
fn encoded_sizes_check_representation_limits_without_allocating_large_buffers() {
    // Compile the actual private pure helpers, not a second implementation.
    // They use no std-only hooks; keeping them private avoids a public test API.
    let embedded = include_str!("../stdlib/std/encoding.plenty");
    let mut source = String::from("from std.encoding import EncodingError\n");
    for name in [
        "sized",
        "hex_capacity",
        "base64_capacity",
        "mime_capacity",
        "pem_capacity",
    ] {
        let prefix = format!("def {name}");
        let start = embedded.find(&prefix).unwrap();
        let end = embedded[start..].find("\n\n").unwrap() + start;
        source.push_str(&embedded[start..end]);
        source.push_str("\n\n");
    }
    let max = i64::MAX;
    let groups = max / 4;
    let boundary = groups * 3;
    let mut low = 1i64;
    let mut high = max;
    while low < high {
        let middle = low + (high - low) / 2 + 1;
        let encoded = i128::from(middle) + 2 * i128::from((middle - 1) / 76);
        if encoded <= i128::from(max) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    source.push_str(&format!(r#"
def main() -> Result[(), IoError | EncodingError]:
    print(hex_capacity(0)?, hex_capacity(3)?, hex_capacity({half})?)?
    print(hex_capacity({too_wide}).is_err())?
    print(base64_capacity({boundary}, False)?, base64_capacity({next}, False).is_err())?
    print(base64_capacity({next}, True)?, base64_capacity({last}, True)?, base64_capacity({beyond}, True).is_err())?
    print(mime_capacity({mime})?, mime_capacity({mime_next}).is_err())?
    print(pem_capacity(4, 1)?, pem_capacity(0, {label})?, pem_capacity(0, {label_next}).is_err())?
    print(pem_capacity(i64.MAX, 1).is_err(), base64_capacity(i64.MAX, True).is_err())?
    Ok(())
"#, half=max/2, too_wide=max/2+1, next=boundary+1, last=boundary+2, beyond=boundary+3,
        mime=low, mime_next=low+1, label=(max-32)/2, label_next=(max-32)/2+1));
    let expected = format!(
        "0 6 {}\nTrue\n{} True\n{} {} True\n{} True\n39 {} True\nTrue True",
        max - 1,
        groups * 4,
        max - 1,
        max,
        i128::from(low) + 2 * i128::from((low - 1) / 76),
        max - 1
    );
    assert_eq!(output(&source), expected);
}

// RFC 4648 section 10.
const VECTORS: [(&str, &str); 7] = [
    ("", ""),
    ("f", "Zg=="),
    ("fo", "Zm8="),
    ("foo", "Zm9v"),
    ("foob", "Zm9vYg=="),
    ("fooba", "Zm9vYmE="),
    ("foobar", "Zm9vYmFy"),
];

#[test]
fn base32_rfc_vectors_cover_every_partial_group() {
    let vectors = [
        ("", "", ""),
        ("f", "MY======", "CO======"),
        ("fo", "MZXQ====", "CPNG===="),
        ("foo", "MZXW6===", "CPNMU==="),
        ("foob", "MZXW6YQ=", "CPNMUOG="),
        ("fooba", "MZXW6YTB", "CPNMUOJ1"),
        ("foobar", "MZXW6YTBOI======", "CPNMUOJ1E8======"),
    ];
    let mut body = String::new();
    let mut expected = String::new();
    for (n, (plain, base32, extended)) in vectors.into_iter().enumerate() {
        body.push_str(&format!(
            r#"
data{n} = std.bytes.from_text("{plain}")?
print("[", std.encoding.base32_text(&data{n})?, "]")?
print("[", std.encoding.base32hex_text(&data{n})?, "]")?
print(std.encoding.base32_from_text("{base32}")? == data{n}, std.encoding.base32hex_from_text("{extended}")? == data{n})?
"#
        ));
        expected.push_str(&format!("[ {base32} ]\n[ {extended} ]\nTrue True\n"));
    }
    native(&body, &expected);
}

// An intentionally different reference: materialize a bit string, then read
// fixed-width chunks. Production code keeps only a small pending-bit value.
fn reference_radix(data: &[u8], alphabet: &str, padding: Option<char>) -> String {
    let width = alphabet.len().ilog2() as usize;
    let bits: String = data.iter().map(|byte| format!("{byte:08b}")).collect();
    let mut out = String::new();
    for chunk in bits.as_bytes().chunks(width) {
        let text = std::str::from_utf8(chunk).unwrap();
        let value = usize::from_str_radix(text, 2).unwrap() << (width - chunk.len());
        out.push(alphabet.as_bytes()[value] as char);
    }
    if let Some(pad) = padding {
        while !(out.len() * width).is_multiple_of(8) {
            out.push(pad);
        }
    }
    out
}

#[test]
fn custom_radices_match_independent_encoding_and_roundtrip_every_length() {
    let alphabets = [
        "01",
        "ACTG",
        "76543210",
        "fedcba9876543210",
        "abcdefghijklmnopqrstuvwxyz234567",
        "./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz",
    ];
    let data: Vec<u8> = (0..=255).collect();
    let mut body = String::from(
        "mut data = std.bytes.with_capacity(256)?\nfor n in range(256):\n    data.push(u8(n))?\nmut failures = 0\n",
    );
    let mut expected = String::new();
    for (n, alphabet) in alphabets.into_iter().enumerate() {
        body.push_str(&format!(
            r#"
padded{n} = std.encoding.custom("{alphabet}", Some(126u8))?
bare{n} = std.encoding.custom("{alphabet}", Nothing)?
for stop in range(257):
    start = stop % 4
    if start <= stop:
        plain = data.slice(start, stop)?
        encoded = padded{n}.encode(&data[start:stop])?
        unpadded = bare{n}.encode(&data[start:stop])?
        decoded = padded{n}.decode(&encoded)?
        if decoded != plain or bare{n}.decode(&unpadded)? != plain:
            failures += 1
        if encoded.len() != encoded.capacity() or decoded.len() != decoded.capacity():
            failures += 1
print(padded{n}.text(&data[1:])?)?
print(bare{n}.text(&data[1:])?)?
"#
        ));
        expected.push_str(&reference_radix(&data[1..], alphabet, Some('~')));
        expected.push('\n');
        expected.push_str(&reference_radix(&data[1..], alphabet, None));
        expected.push('\n');
    }
    body.push_str(
        r#"
for stop in range(257):
    plain = data.slice(0, stop)?
    a = std.encoding.base32_encode(&plain)?
    b = std.encoding.base32hex_encode(&plain)?
    if std.encoding.base32_decode(&a)? != plain or std.encoding.base32hex_decode(&b)? != plain:
        failures += 1
print(failures)?
"#,
    );
    expected.push('0');
    native(&body, &expected);
}

#[test]
fn base32_and_custom_decoders_reject_ambiguous_encodings_and_preserve_indexes() {
    let cases = [
        ("MY", "InvalidLength"),
        ("M=======", "InvalidLength"),
        ("MZX=====", "InvalidLength"),
        ("MZXW6Y==", "InvalidLength"),
        ("========", "InvalidPadding(0)"),
        ("MY==============", "InvalidPadding(2)"),
        ("M=Y=====", "InvalidLength"),
        ("MY======MY======", "InvalidPadding(2)"),
        ("my======", "InvalidByte(0)"),
        ("M0======", "InvalidByte(1)"),
        ("MZ======", "NonCanonical(1)"),
        ("MZXR====", "NonCanonical(3)"),
        ("MZXW7===", "NonCanonical(4)"),
        ("MZXW6YR=", "NonCanonical(6)"),
        ("M ======", "InvalidByte(1)"),
    ];
    let mut body = String::new();
    let mut expected = String::new();
    for (input, error) in cases {
        body.push_str(&format!(
            "print(str.repr(std.encoding.base32_from_text(\"{input}\"))?)?\n"
        ));
        expected.push_str(&format!("Result[Bytes, E].Err(E.{error})\n"));
    }
    body.push_str(
        r#"
frame = std.bytes.from_text("..MZ======..")?
print(str.repr(std.encoding.base32_decode(&frame[2:10]))?)?
print(str.repr(std.encoding.base32_decode(&frame[-1:0]))?)?
print(str.repr(std.encoding.base32_encode(&frame[:99]))?)?
print(str.repr(std.encoding.base32hex_from_text("CP======"))?)?
print(str.repr(std.encoding.base32hex_from_text("CW======"))?)?
codec = std.encoding.custom("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", Nothing)?
print(codec.from_text("MY")?.to_text()?)?
print(str.repr(codec.from_text("MZ"))?)?
print(str.repr(codec.from_text("MY======"))?)?
custom_pad = std.encoding.custom("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", Some(126u8))?
print(custom_pad.from_text("MY~~~~~~")?.to_text()?)?
print(str.repr(custom_pad.from_text("MY======"))?)?
"#,
    );
    expected.push_str("Result[Bytes, E].Err(E.NonCanonical(1))\nResult[Bytes, E].Ok(b\"\")\nResult[Bytes, E].Ok(b\"FYXE2WR5HU6T2PJ5FYXA====\")\nResult[Bytes, E].Err(E.NonCanonical(1))\nResult[Bytes, E].Err(E.InvalidByte(1))\nf\nResult[Bytes, E].Err(E.NonCanonical(1))\nResult[Bytes, E].Err(E.InvalidByte(2))\nf\nResult[Bytes, E].Err(E.InvalidByte(2))");
    native(&body, &expected);
}

#[test]
fn custom_alphabets_are_validated_before_use() {
    native(
        r#"
print(std.encoding.custom("").is_err(), std.encoding.custom("0").is_err(), std.encoding.custom("012").is_err())?
print(std.encoding.custom("00").is_err(), std.encoding.custom("0 ").is_err(), std.encoding.custom("0\n").is_err())?
print(std.encoding.custom("0é").is_err(), std.encoding.custom("0=", Some(61u8)).is_err())?
print(std.encoding.custom("01", Some(32u8)).is_err(), std.encoding.custom("01", Some(128u8)).is_err())?
print(std.encoding.custom("0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz+-_=").is_err())?
codec = std.encoding.custom("=x", Nothing)?
value = std.bytes.from_list(&[129u8]?)?
print(codec.text(&value[:1])?, codec.from_text("x======x")? == value)?
print(std.encoding.custom("0123456789ABCDEF").is_ok())?
"#,
        "True True True\nTrue True True\nTrue True\nTrue True\nTrue\nx======x True\nTrue",
    );
}

#[test]
fn mime_wraps_at_76_columns_and_only_ignores_explicit_whitespace() {
    let data: Vec<u8> = (0..=255).collect();
    let mut body = String::from(
        "mut data = std.bytes.with_capacity(256)?\nfor n in range(256):\n    data.push(u8(n))?\n",
    );
    let mut expected = String::new();
    for stop in [0, 1, 56, 57, 58, 113, 114, 115, 256] {
        let encoded = reference_base64(&data[..stop], false);
        let wrapped = encoded
            .as_bytes()
            .chunks(76)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join("\r\n");
        body.push_str(&format!(
            r#"
wrapped{stop} = std.encoding.base64mime_encode(&data[:{stop}])?
print("[", std.encoding.hex_text(&wrapped{stop})?, "]")?
print(wrapped{stop}.capacity() == wrapped{stop}.len(), std.encoding.base64mime_decode(&wrapped{stop})? == data.slice(0, {stop})?)?
"#
        ));
        expected.push_str(&format!("[ {} ]\nTrue True\n", hex(wrapped.as_bytes())));
    }
    body.push_str(
        r#"
print(std.encoding.base64mime_from_text(" \tZ m\r\n9 v\n")?.to_text()?)?
print(std.encoding.base64mime_from_text("\t \r\n")?.len())?
print(str.repr(std.encoding.base64mime_from_text("Z!g=="))?)?
print(str.repr(std.encoding.base64mime_from_text("Z\tg= =A==="))?)?
print(str.repr(std.encoding.base64mime_from_text(" \tZ h==\r\n"))?)?
print(str.repr(std.encoding.base64mime_from_text("Zg"))?)?
frame = std.bytes.from_text(".. Z !g= ..")?
print(str.repr(std.encoding.base64mime_decode(&frame[2:9]))?)?
print(str.repr(std.encoding.base64mime_decode(&frame[9:2]))?)?
print(std.encoding.base64mime_text(&data[:1])?)?
"#,
    );
    expected.push_str("foo\n0\nResult[Bytes, E].Err(E.InvalidLength)\nResult[Bytes, E].Err(E.InvalidPadding(3))\nResult[Bytes, E].Err(E.NonCanonical(4))\nResult[Bytes, E].Err(E.InvalidLength)\nResult[Bytes, E].Err(E.InvalidByte(3))\nResult[Bytes, E].Ok(b\"\")\nAA==");
    native(&body, &expected);
}

#[test]
fn rfc_4648_vectors_encode_and_decode() {
    let mut body = String::new();
    let mut expected = String::new();
    for (n, (plain, coded)) in VECTORS.into_iter().enumerate() {
        let unpadded = coded.trim_end_matches('=');
        let digits = hex(plain.as_bytes());
        body.push_str(&format!(
            r#"
plain{n} = std.bytes.from_text("{plain}")?
print("[", std.encoding.base64_text(&plain{n})?, "]")?
print("[", std.encoding.base64url_text(&plain{n})?, "]")?
print("[", std.encoding.hex_text(&plain{n})?, "]")?
print("[", std.encoding.base64_from_text("{coded}")?.to_text()?, "]")?
print("[", std.encoding.base64url_from_text("{unpadded}")?.to_text()?, "]")?
print("[", std.encoding.hex_from_text("{digits}")?.to_text()?, "]")?
print("[", std.encoding.hex_from_text("{upper}")?.to_text()?, "]")?
"#,
            upper = digits.to_uppercase(),
        ));
        expected.push_str(&format!(
            "[ {coded} ]\n[ {unpadded} ]\n[ {digits} ]\n[ {plain} ]\n[ {plain} ]\n[ {plain} ]\n[ {plain} ]\n"
        ));
    }
    native(&body, &expected);
}

#[test]
fn alphabets_differ_only_in_the_last_two_symbols_and_padding() {
    native(
        r#"
data = std.bytes.from_list(&[251u8, 255u8, 254u8]?)?
print(std.encoding.base64_text(&data[:3])?, std.encoding.base64url_text(&data[:3])?)?
print(std.encoding.base64_text(&data[:2])?, std.encoding.base64url_text(&data[:2])?)?
print(std.encoding.base64_text(&data[:1])?, std.encoding.base64url_text(&data[:1])?)?
print(std.encoding.base64_from_text("+//+")? == data, std.encoding.base64url_from_text("-__-")? == data)?
print(str.repr(std.encoding.base64_from_text("-__-"))?)?
print(str.repr(std.encoding.base64url_from_text("+//+"))?)?
encoded = std.encoding.base64_encode(&data[:2])?
print(encoded.len(), encoded.capacity(), encoded.to_text()?)?
"#,
        r#"
+//+ -__-
+/8= -_8
+w== -w
True True
Result[Bytes, E].Err(E.InvalidByte(0))
Result[Bytes, E].Err(E.InvalidByte(0))
4 4 +/8=
"#,
    );
}

#[test]
fn every_byte_value_matches_the_reference_at_every_length() {
    let data: Vec<u8> = (0..=255u8)
        .chain((0..70u32).map(|n| ((n * 37 + 11) % 256) as u8))
        .collect();
    let expected = format!(
        "0\n{}\n{}\n{}\n{}\n{}",
        reference_base64(&data, false),
        reference_base64(&data, true),
        hex(&data),
        reference_base64(&data[1..], false),
        reference_base64(&data[2..], true),
    );
    native(
        r#"
mut data = std.bytes.with_capacity(326)?
for n in range(256):
    data.push(u8(n))?
for n in range(70):
    data.push(u8((n * 37 + 11) % 256))?
mut failures = 0
for stop in range(data.len() + 1):
    start = stop % 4
    if start <= stop:
        plain = data.slice(start, stop)?
        digits = std.encoding.hex_encode(&data[start:stop])?
        padded = std.encoding.base64_encode(&data[start:stop])?
        bare = std.encoding.base64url_encode(&data[start:stop])?
        from_digits = std.encoding.hex_decode(&digits)?
        from_padded = std.encoding.base64_decode(&padded)?
        from_bare = std.encoding.base64url_decode(&bare)?
        if from_digits != plain or from_padded != plain or from_bare != plain:
            failures += 1
        if digits.len() != digits.capacity() or padded.len() != padded.capacity():
            failures += 1
        if bare.len() != bare.capacity() or from_padded.len() != from_padded.capacity():
            failures += 1
        if padded.len() % 4 != 0 or digits.len() != plain.len() * 2:
            failures += 1
print(failures)?
print(std.encoding.base64_text(&data[:326])?)?
print(std.encoding.base64url_text(&data[:326])?)?
print(std.encoding.hex_text(&data[:326])?)?
print(std.encoding.base64_text(&data[1:326])?)?
print(std.encoding.base64url_text(&data[2:326])?)?
"#,
        &expected,
    );
}

#[test]
fn malformed_hex_is_rejected_with_the_offending_index() {
    native(
        r#"
print(str.repr(std.encoding.hex_from_text("abc"))?)?
print(str.repr(std.encoding.hex_from_text("0g"))?)?
print(str.repr(std.encoding.hex_from_text("00x0"))?)?
print(str.repr(std.encoding.hex_from_text("0x00"))?)?
print(str.repr(std.encoding.hex_from_text("00 11"))?)?
print(str.repr(std.encoding.hex_from_text("00 1"))?)?
print(str.repr(std.encoding.hex_from_text("00\n"))?)?
print(str.repr(std.encoding.hex_from_text("@0"))?)?
print(str.repr(std.encoding.hex_from_text("0G"))?)?
print(str.repr(std.encoding.hex_from_text("0`"))?)?
print(str.repr(std.encoding.hex_from_text("/0"))?)?
print(str.repr(std.encoding.hex_from_text(":0"))?)?
high = std.bytes.from_list(&[48u8, 200u8]?)?
print(str.repr(std.encoding.hex_decode(&high[:2]))?)?
print(std.encoding.hex_from_text("aAfF09")? == std.bytes.from_list(&[170u8, 255u8, 9u8]?)?)?
"#,
        r#"
Result[Bytes, E].Err(E.InvalidLength)
Result[Bytes, E].Err(E.InvalidByte(1))
Result[Bytes, E].Err(E.InvalidByte(2))
Result[Bytes, E].Err(E.InvalidByte(1))
Result[Bytes, E].Err(E.InvalidLength)
Result[Bytes, E].Err(E.InvalidByte(2))
Result[Bytes, E].Err(E.InvalidLength)
Result[Bytes, E].Err(E.InvalidByte(0))
Result[Bytes, E].Err(E.InvalidByte(1))
Result[Bytes, E].Err(E.InvalidByte(1))
Result[Bytes, E].Err(E.InvalidByte(0))
Result[Bytes, E].Err(E.InvalidByte(0))
Result[Bytes, E].Err(E.InvalidByte(1))
True
"#,
    );
}

#[test]
fn malformed_base64_is_rejected_by_length_alphabet_padding_and_trailing_bits() {
    let cases = [
        // Padded form: the length must be a multiple of four.
        ("base64", "Zg", "InvalidLength"),
        ("base64", "Zg=", "InvalidLength"),
        ("base64", "Zm9vY", "InvalidLength"),
        ("base64", "Zm9v\n", "InvalidLength"),
        // Nothing outside the alphabet is skipped, including whitespace.
        ("base64", "Zm 9", "InvalidByte(2)"),
        ("base64", "Zm9v\nZg=", "InvalidByte(4)"),
        ("base64", "Zm9v\r\nZg==", "InvalidLength"),
        ("base64", "Zm9vZg=\n", "InvalidPadding(6)"),
        ("base64", "Zm_v", "InvalidByte(2)"),
        ("base64", "Zm9*", "InvalidByte(3)"),
        ("base64", "@m9v", "InvalidByte(0)"),
        ("base64", "[m9v", "InvalidByte(0)"),
        ("base64", "`m9v", "InvalidByte(0)"),
        ("base64", "{m9v", "InvalidByte(0)"),
        ("base64", ":m9v", "InvalidByte(0)"),
        ("base64", ".m9v", "InvalidByte(0)"),
        // `=` is valid only as one or two final symbols.
        ("base64", "====", "InvalidPadding(0)"),
        ("base64", "Z===", "InvalidPadding(1)"),
        ("base64", "Zg=a", "InvalidPadding(2)"),
        ("base64", "=Zg=", "InvalidPadding(0)"),
        ("base64", "Zg==Zg==", "InvalidPadding(2)"),
        ("base64", "Zm8=Zm9v", "InvalidPadding(3)"),
        // Bits that encode no byte must be zero.
        ("base64", "Zh==", "NonCanonical(1)"),
        ("base64", "Zm9=", "NonCanonical(2)"),
        ("base64", "Zm9vZm9=", "NonCanonical(6)"),
        // Unpadded form.
        ("base64url", "Z", "InvalidLength"),
        ("base64url", "Zm9vY", "InvalidLength"),
        ("base64url", "Zg==", "InvalidPadding(2)"),
        ("base64url", "Zm8=", "InvalidPadding(3)"),
        ("base64url", "Zg=", "InvalidPadding(2)"),
        ("base64url", "Z+", "InvalidByte(1)"),
        ("base64url", "Z/", "InvalidByte(1)"),
        ("base64url", "Zm 9", "InvalidByte(2)"),
        ("base64url", "Zh", "NonCanonical(1)"),
        ("base64url", "Zm9", "NonCanonical(2)"),
    ];
    let mut body = String::new();
    let mut expected = String::new();
    for (codec, text, error) in cases {
        let literal = text.replace('\n', "\\n").replace('\r', "\\r");
        body.push_str(&format!(
            "print(str.repr(std.encoding.{codec}_from_text(\"{literal}\"))?)?\n"
        ));
        expected.push_str(&format!("Result[Bytes, E].Err(E.{error})\n"));
    }
    body.push_str(
        r#"
high = std.bytes.from_list(&[90u8, 200u8, 61u8, 61u8]?)?
print(str.repr(std.encoding.base64_decode(&high[:4]))?)?
print(str.repr(std.encoding.base64url_decode(&high[:2]))?)?
"#,
    );
    expected.push_str(
        "Result[Bytes, E].Err(E.InvalidByte(1))\nResult[Bytes, E].Err(E.InvalidByte(1))\n",
    );
    native(&body, &expected);
}

#[test]
fn views_clamp_and_errors_use_view_indexes() {
    native(
        r#"
data = std.bytes.from_text("..foobar..")?
print(std.encoding.hex_text(&data[2:5])?, std.encoding.base64_text(&data[2:8])?)?
print(std.encoding.base64url_text(&data[2:6])?)?
print("[", std.encoding.hex_text(&data[10:10])?, std.encoding.base64_text(&data[:0])?, "]")?
print(str.repr(std.encoding.hex_encode(&data[:11]))?)?
print(str.repr(std.encoding.hex_encode(&data[-1:4]))?)?
print(str.repr(std.encoding.hex_encode(&data[5:4]))?)?
print(str.repr(std.encoding.base64_encode(&data[:11]))?)?
print(str.repr(std.encoding.base64url_encode(&data[-1:4]))?)?
print(str.repr(std.encoding.base64_text(&data[11:11]))?)?
print(str.repr(std.encoding.hex_text(&data[9223372036854775807:9223372036854775807]))?)?
print(str.repr(std.encoding.hex_decode(&data[:12]))?)?
print(str.repr(std.encoding.base64_decode(&data[-4:0]))?)?
print(str.repr(std.encoding.base64url_decode(&data[6:5]))?)?
framed = std.bytes.from_text("<<Zm9vYg==>>6f6b!!")?
print(std.encoding.base64_decode(&framed[2:10])?.to_text()?)?
print(std.encoding.base64url_decode(&framed[2:8])?.to_text()?)?
print(std.encoding.hex_decode(&framed[12:16])?.to_text()?)?
print(str.repr(std.encoding.base64_decode(&framed[:4]))?)?
print(str.repr(std.encoding.base64_decode(&framed[6:14]))?)?
print(str.repr(std.encoding.base64url_decode(&framed[6:9]))?)?
print(str.repr(std.encoding.hex_decode(&framed[14:18]))?)?
print(std.encoding.hex_decode(&framed[18:18])?.len(), std.encoding.base64_decode(&framed[3:3])?.len())?
"#,
        r#"
666f6f Zm9vYmFy
Zm9vYg
[   ]
Result[Bytes, E].Ok(b"2e2e666f6f6261722e2e")
Result[Bytes, E].Ok(b"")
Result[Bytes, E].Ok(b"")
Result[Bytes, E].Ok(b"Li5mb29iYXIuLg==")
Result[Bytes, E].Ok(b"")
Result[str, E].Ok("")
Result[str, E].Ok("")
Result[Bytes, E].Err(E.InvalidByte(0))
Result[Bytes, E].Ok(b"")
Result[Bytes, E].Ok(b"")
foob
foob
ok
Result[Bytes, E].Err(E.InvalidByte(0))
Result[Bytes, E].Err(E.InvalidPadding(2))
Result[Bytes, E].Err(E.InvalidPadding(2))
Result[Bytes, E].Err(E.InvalidByte(2))
0 0
"#,
    );
}

#[test]
fn integers_pack_and_unpack_in_both_byte_orders() {
    let mut body = String::from("mut out = std.bytes.empty()?\n");
    let mut expected = String::new();
    let mut emit = |ty: &str, value: String, big: Vec<u8>| {
        let width = big.len();
        let little: Vec<u8> = big.iter().rev().copied().collect();
        body.push_str(&format!(
            r#"
out.clear()
std.encoding.append_{ty}(&mut out, {value}{ty}, Endian.Big)?
std.encoding.append_{ty}(&mut out, {value}{ty}, Endian.Little)?
out.resize({total}, 0u8)?
std.encoding.pack_{ty}(&mut out, {second}, {value}{ty}, Endian.Little)
std.encoding.pack_{ty}(&mut out, {third}, {value}{ty}, Endian.Big)
print(std.encoding.hex_text(&out)?)?
print(std.encoding.unpack_{ty}(&out, 0, Endian.Big), std.encoding.unpack_{ty}(&out, {width}, Endian.Little), std.encoding.unpack_{ty}(&out, {third}, Endian.Big))?
"#,
            total = width * 4,
            second = width * 2,
            third = width * 3,
        ));
        expected.push_str(&format!(
            "{}{}{}{}\n{value} {value} {value}\n",
            hex(&big),
            hex(&little),
            hex(&little),
            hex(&big)
        ));
    };
    for value in [0u16, 1, 258, 0x8000, u16::MAX] {
        emit("u16", value.to_string(), value.to_be_bytes().to_vec());
    }
    for value in [0u32, 1, 0x0102_0304, 0xdead_beef, u32::MAX] {
        emit("u32", value.to_string(), value.to_be_bytes().to_vec());
    }
    for value in [0u64, 1, 0x0102_0304_0506_0708, 1 << 63, u64::MAX] {
        emit("u64", value.to_string(), value.to_be_bytes().to_vec());
    }
    for value in [0i16, 1, -1, -2, 0x0102, i16::MIN, i16::MAX] {
        emit("i16", value.to_string(), value.to_be_bytes().to_vec());
    }
    for value in [0i32, 1, -1, -2, 0x0102_0304, i32::MIN, i32::MAX] {
        emit("i32", value.to_string(), value.to_be_bytes().to_vec());
    }
    for value in [0i64, 1, -1, -2, 0x0102_0304_0506_0708, i64::MIN, i64::MAX] {
        emit("i64", value.to_string(), value.to_be_bytes().to_vec());
    }
    native(&body, &expected);
}

#[test]
fn byte_order_changes_the_value_read_from_the_same_bytes() {
    native(
        r#"
data = std.encoding.hex_from_text("0102030405060708ff")?
print(std.encoding.unpack_u16(&data, 0, Endian.Big), std.encoding.unpack_u16(&data, 0, Endian.Little))?
print(std.encoding.unpack_u32(&data, 0, Endian.Big), std.encoding.unpack_u32(&data, 0, Endian.Little))?
print(std.encoding.unpack_u64(&data, 0, Endian.Big), std.encoding.unpack_u64(&data, 0, Endian.Little))?
print(std.encoding.unpack_u16(&data, 7, Endian.Big), std.encoding.unpack_i16(&data, 7, Endian.Big))?
print(std.encoding.unpack_u16(&data, 7, Endian.Little), std.encoding.unpack_i16(&data, 7, Endian.Little))?
print(std.encoding.unpack_i32(&data, 5, Endian.Little), std.encoding.unpack_i64(&data, 1, Endian.Little))?
"#,
        &format!(
            "258 513\n16909060 67305985\n{} {}\n2303 2303\n65288 -248\n{} {}",
            0x0102_0304_0506_0708u64,
            0x0807_0605_0403_0201u64,
            i32::from_le_bytes([6, 7, 8, 0xff]),
            i64::from_le_bytes([2, 3, 4, 5, 6, 7, 8, 0xff]),
        ),
    );
}

#[test]
fn fixed_width_offsets_trap_before_reading_or_writing() {
    for (kind, value) in [
        ("u16", "1u16"),
        ("i16", "-1i16"),
        ("u32", "1u32"),
        ("i32", "-1i32"),
        ("u64", "1u64"),
        ("i64", "-1i64"),
        ("f32", "1.0f32"),
        ("f64", "1.0"),
    ] {
        let width: i64 = if kind.ends_with("16") {
            2
        } else if kind.ends_with("32") {
            4
        } else {
            8
        };
        let mut cases = Vec::new();
        for offset in [i64::MIN, -1, 9 - width, i64::MAX] {
            for (call, message) in [
                (
                    format!("std.encoding.pack_{kind}(&mut buffer, {offset}, {value}, Endian.Big)"),
                    "pack: offset outside target buffer",
                ),
                (
                    format!("drop(std.encoding.unpack_{kind}(&buffer, {offset}, Endian.Little))"),
                    "unpack: offset outside source buffer",
                ),
            ] {
                cases.push((
                    format!("buffer.resize(8, 0u8)?\n{call}"),
                    message.to_owned(),
                ));
            }
        }
        for length in 0..width {
            cases.push((
                format!("buffer.resize({length}, 0u8)?\ndrop(std.encoding.unpack_{kind}(&buffer, 0, Endian.Big))"),
                "unpack: offset outside source buffer".to_owned(),
            ));
        }
        // Preserve every literal offset/length and both endian call paths.
        // Dispatch chooses a case without changing the operation's operands.
        let mut body = String::from(
            "mut buffer = std.bytes.with_capacity(8)?\nmatch i64.parse(args()?[1]).unwrap():\n",
        );
        for (case, (statements, _)) in cases.iter().enumerate() {
            body.push_str(&format!("    case {case}:\n"));
            for statement in statements.lines() {
                body.push_str(&format!("        {statement}\n"));
            }
        }
        body.push_str("    case _:\n        return Err(IoError.Other)\n");
        support::assert_trap_cases(
            &program(&body),
            &cases
                .into_iter()
                .map(|(_, message)| message)
                .collect::<Vec<_>>(),
        );
    }
}

#[test]
fn a_view_borrow_blocks_packing_into_its_owner() {
    let error = rejected(
        r#"
import std.bytes
import std.encoding
from std.encoding import Endian

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | std.encoding.EncodingError]:
    mut frame = std.bytes.from_text("abcd")?
    view = &frame
    std.encoding.pack_u16(&mut frame, 0, 1u16, Endian.Big)
    print(std.encoding.unpack_u16(view, 0, Endian.Big))?
    Ok(())
"#,
    );
    assert!(error.contains("conflicting borrow"), "{error}");
}

#[test]
fn codecs_run_in_worker_threads() {
    let source = format!(
        "{HEADER}{}",
        r#"
def work(data: Bytes) -> ():
    encoded = std.encoding.base64_encode(&data).unwrap()
    mut field = std.bytes.with_capacity(12).unwrap()
    std.encoding.append_f32(&mut field, 1.0f32, Endian.Big).unwrap()
    std.encoding.append_f64(&mut field, -2.5, Endian.Little).unwrap()
    std.encoding.pack_f32(&mut field, 0, 2.5f32, Endian.Big)
    std.encoding.pack_f64(&mut field, 4, 1.0, Endian.Little)
    a = std.encoding.unpack_f32(&field, 0, Endian.Big)
    b = std.encoding.unpack_f64(&field, 4, Endian.Little)
    print(encoded.to_text().unwrap(), std.encoding.unpack_u16(&data, 0, Endian.Big), a == 2.5f32, b == 1.0).unwrap()

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | std.encoding.EncodingError | SpawnError[()]]:
    data = std.bytes.from_text("foobar")?
    with spawn(work, data).drop_job()?:
        pass
    Ok(())
"#
    );
    assert_eq!(output(&source), "Zm9vYmFy 26223 True True");
}

#[cfg(feature = "runtime-checks")]
#[test]
fn packing_and_unpacking_within_length_do_not_allocate() {
    native(
        r#"
mut buffer = std.bytes.with_capacity(32)?
buffer.resize(16, 0u8)?
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
std.encoding.pack_u64(&mut buffer, 0, 72623859790382856u64, Endian.Big)
std.encoding.pack_i32(&mut buffer, 8, -2i32, Endian.Little)
std.encoding.append_u16(&mut buffer, 258u16, Endian.Big)?
std.encoding.append_i64(&mut buffer, -1, Endian.Little)?
a = std.encoding.unpack_u64(&buffer, 0, Endian.Little)
b = std.encoding.unpack_i32(&buffer, 8, Endian.Little)
c = std.encoding.unpack_u16(&buffer, 16, Endian.Big)
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(a, b, c, buffer.len(), buffer.capacity())?
"#,
        "578437695752307201 -2 258 26 32",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn extended_codecs_propagate_every_allocation_failure() {
    let source = format!(
        "{HEADER}{}",
        r#"
import std.fmt

def exercise(data: &Bytes) -> Result[(), EncodingError]:
    codec = std.encoding.custom("abcdefghijklmnopqrstuvwxyz234567", Nothing)?
    a = std.encoding.base32_encode(data)?
    drop(std.encoding.base32_decode(&a)?)
    b = std.encoding.base32hex_text(data)?
    drop(std.encoding.base32hex_from_text(&b)?)
    c = std.encoding.base64mime_text(data)?
    drop(std.encoding.base64mime_from_text(&c)?)
    d = codec.text(data)?
    drop(codec.from_text(&d)?)
    Ok(())

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | EncodingError | OverflowError[i64] | std.fmt.FormatError]:
    data = std.bytes.from_text("a long input that exercises heap strings and MIME line wrapping across its seventy-six-column boundary")?
    mut failed = 0
    mut succeeded = 0
    for budget in range(50):
        print(f"__test_fail_allocations_after_{budget}__"?)?
        result = exercise(&data)
        print("__test_restore_allocations__")?
        match result:
            case Ok(_):
                succeeded += 1
            case Err(error):
                match error:
                    case EncodingError.Allocation(_):
                        failed += 1
                    case _:
                        return Err(error)
    print(failed > 0, succeeded > 0, data.len())?
    Ok(())
"#
    );
    assert_eq!(output(&source), "True True 102");
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_is_reported_and_leaves_buffers_unchanged() {
    let failure = "E].Err(E.Allocation(AllocError.OutOfMemory))";
    let expected = format!(
        "Result[Bytes, {failure}\n\
         Result[Bytes, {failure}\n\
         Result[Bytes, {failure}\n\
         Result[Bytes, {failure}\n\
         Result[Bytes, {failure}\n\
         Result[Bytes, {failure}\n\
         Result[str, {failure}\n\
         Result[str, {failure}\n\
         Result[str, {failure}\n\
         Result[Bytes, {failure}\n\
         Result[Bytes, {failure}\n\
         Result[Bytes, {failure}\n\
         Result[(), {failure}\n\
         Result[(), {failure}\n\
         4 4 abcd"
    );
    // Results are bound while injection is active and rendered afterwards,
    // because rendering allocates. Process exit checks that nothing leaked.
    native(
        r#"
mut full = std.bytes.with_capacity(4)?
full.extend(&std.bytes.from_text("abcd")?)?
plain = std.bytes.from_text("a text too long for inline string storage")?
digits = std.encoding.hex_encode(&plain)?
padded = std.encoding.base64_encode(&plain)?
bare = std.encoding.base64url_encode(&plain)?
digits_text = digits.to_text()?
padded_text = padded.to_text()?
bare_text = bare.to_text()?
print("__test_fail_allocations_after_0__")?
a = std.encoding.hex_encode(&plain)
b = std.encoding.hex_decode(&digits)
c = std.encoding.base64_encode(&plain)
d = std.encoding.base64_decode(&padded)
e = std.encoding.base64url_encode(&plain)
f = std.encoding.base64url_decode(&bare)
g = std.encoding.hex_text(&plain)
h = std.encoding.base64_text(&plain)
i = std.encoding.base64url_text(&plain)
j = std.encoding.hex_from_text(&digits_text)
k = std.encoding.base64_from_text(&padded_text)
l = std.encoding.base64url_from_text(&bare_text)
m = std.encoding.append_u16(&mut full, 1u16, Endian.Big)
n = std.encoding.append_i64(&mut full, 1, Endian.Little)
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(str.repr(b)?)?
print(str.repr(c)?)?
print(str.repr(d)?)?
print(str.repr(e)?)?
print(str.repr(f)?)?
print(str.repr(g)?)?
print(str.repr(h)?)?
print(str.repr(i)?)?
print(str.repr(j)?)?
print(str.repr(k)?)?
print(str.repr(l)?)?
print(str.repr(m)?)?
print(str.repr(n)?)?
print(full.len(), full.capacity(), full.to_text()?)?
"#,
        &expected,
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn a_later_allocation_failure_releases_the_earlier_buffer() {
    // The text forms build an intermediate buffer (two allocations: storage,
    // then owner) before the result. Failing the third allocation must free
    // the intermediate, which the exit-time balance check verifies.
    let failure = "E].Err(E.Allocation(AllocError.OutOfMemory))";
    let expected = format!(
        "Result[str, {failure}\n\
         Result[str, {failure}\n\
         Result[str, {failure}"
    );
    native(
        r#"
plain = std.bytes.from_text("a text too long for inline string storage")?
print("__test_fail_allocations_after_2__")?
a = std.encoding.hex_text(&plain)
print("__test_fail_allocations_after_2__")?
b = std.encoding.base64_text(&plain)
print("__test_fail_allocations_after_2__")?
c = std.encoding.base64url_text(&plain)
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(str.repr(b)?)?
print(str.repr(c)?)?
"#,
        &expected,
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn base64_decode_append_preserves_prefix_capacity_and_error_order() {
    for (constructor, capacity) in [
        ("std.bytes.with_capacity", 2),
        ("std.bytes.with_capacity", 7),
        ("std.alloc.system().bytes_with_capacity", 2),
        ("std.alloc.system().bytes_with_capacity", 7),
    ] {
        let body = format!(
            r#"
mut dest = {constructor}({capacity})?
dest.extend(b"H:")?
before = dest.capacity()
print("__test_begin_no_allocations__")?
bad = std.encoding.base64_decode_append(b"aGVsbG9=", &mut dest)
print("__test_end_no_allocations__")?
print(str.repr(bad)?, dest.len(), before == dest.capacity(), dest.to_text()?)?
print("__test_fail_allocations_after_0__")?
good = std.encoding.base64_decode_append(b"aGVsbG8=", &mut dest)
print("__test_restore_allocations__")?
print(good.is_ok(), before == dest.capacity(), dest.to_text()?)?
if good.is_err():
    std.encoding.base64_decode_append(b"aGVsbG8=", &mut dest)?
print(dest.to_text()?)?
dest.clear()
std.encoding.base64_decode_append(b"", &mut dest)?
std.encoding.base64_decode_append(b"eg==", &mut dest)?
print(dest.to_text()?)?
"#
        );
        let source = format!("import std.alloc\n{}", program(&body));
        let growth = if capacity == 2 {
            "False True H:"
        } else {
            "True True H:hello"
        };
        for optimize in [false, true] {
            assert_eq!(
                output_with_optimization(&source, optimize),
                format!("Result[(), E].Err(E.NonCanonical(6)) 2 True H:\n{growth}\nH:hello\nz")
            );
        }
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn base64_append_reserves_before_touching_the_prefix() {
    let source = program(
        r#"
owner = std.alloc.system()
mut msg = owner.bytes_with_capacity(6)?
msg.extend(b"H:")?
print("__test_fail_allocations_after_0__")?
std.encoding.append_base64(&mut msg, b"hi")?
failed = std.encoding.append_base64(&mut msg, b"z")
print("__test_restore_allocations__")?
print(failed.is_err(), msg.len(), msg.to_text()?)?
std.encoding.append_base64(&mut msg, b"z")?
std.encoding.append_base64(&mut msg, b"")?
print(msg.to_text()?)?
"#,
    );
    let source = format!("import std.alloc\n{source}");
    for optimize in [false, true] {
        assert_eq!(
            output_with_optimization(&source, optimize),
            "True 6 H:aGk=\nH:aGk=eg=="
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn base64_text_stages_bytes_even_for_an_inline_result() {
    // Same five input bytes: seven symbols fit inline, eight need a text block.
    // Both first need backing and an owner for the encoded Bytes.
    native(
        r#"
print("__test_fail_allocations_after_1__")?
a = std.encoding.base64url_text(b"hello")
print("__test_fail_allocations_after_2__")?
b = std.encoding.base64url_text(b"hello")
print("__test_fail_allocations_after_2__")?
c = std.encoding.base64_text(b"hello")
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(b?)?
print(str.repr(c)?)?
"#,
        r#"
Result[str, E].Err(E.Allocation(AllocError.OutOfMemory))
aGVsbG8
Result[str, E].Err(E.Allocation(AllocError.OutOfMemory))
"#,
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn text_decoders_allocate_only_output_and_release_partial_storage() {
    // A borrowed input needs no buffer. Budget 1 fails the output owner's
    // allocation after its storage succeeds; runtime balance checks detect a
    // leaked partial output. Budget 2 must complete the same selected ranges.
    native(
        r#"
plain = std.bytes.from_text("a text too long for inline string storage")?
digits = "!".concat(&std.encoding.hex_text(&plain)?)?.concat("!")?
padded = "!".concat(&std.encoding.base64_text(&plain)?)?.concat("!")?
bare = "!".concat(&std.encoding.base64url_text(&plain)?)?.concat("!")?
print("__test_fail_allocations_after_1__")?
a = std.encoding.hex_from_text(&digits[1:-1])
print("__test_fail_allocations_after_1__")?
b = std.encoding.base64_from_text(&padded[1:-1])
print("__test_fail_allocations_after_1__")?
c = std.encoding.base64url_from_text(&bare[1:-1])
print("__test_fail_allocations_after_2__")?
d = std.encoding.hex_from_text(&digits[1:-1])
print("__test_fail_allocations_after_2__")?
e = std.encoding.base64_from_text(&padded[1:-1])
print("__test_fail_allocations_after_2__")?
f = std.encoding.base64url_from_text(&bare[1:-1])
print("__test_restore_allocations__")?
print(str.repr(a)?)?
print(str.repr(b)?)?
print(str.repr(c)?)?
print(str.repr(d)?)?
print(str.repr(e)?)?
print(str.repr(f)?)?
"#,
        r#"
Result[Bytes, E].Err(E.Allocation(AllocError.OutOfMemory))
Result[Bytes, E].Err(E.Allocation(AllocError.OutOfMemory))
Result[Bytes, E].Err(E.Allocation(AllocError.OutOfMemory))
Result[Bytes, E].Ok(b"a text too long for inline string storage")
Result[Bytes, E].Ok(b"a text too long for inline string storage")
Result[Bytes, E].Ok(b"a text too long for inline string storage")
"#,
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn a_rejected_input_releases_its_output_buffer() {
    native(
        r#"
a = std.encoding.hex_from_text("00112233445566778899aabbccddeeffgg")
b = std.encoding.base64_from_text("Zm9vYmFyZm9vYmFyZm9vYmFyZm9vYmFyZm9vYmE*")
c = std.encoding.base64url_from_text("Zm9vYmFyZm9vYmFyZm9vYmFyZm9vYmFyZm9vYmF")
print(str.repr(a)?)?
print(str.repr(b)?)?
print(str.repr(c)?)?
"#,
        r#"
Result[Bytes, E].Err(E.InvalidByte(32))
Result[Bytes, E].Err(E.InvalidByte(39))
Result[Bytes, E].Err(E.NonCanonical(38))
"#,
    );
}

#[test]
fn ieee_float_known_answers_cover_both_widths_and_orders() {
    // The expected hex is specified independently of either codec direction.
    for (width, values) in [
        (
            32,
            vec![
                ("1.0f32", "3f800000"),
                ("-2.5f32", "c0200000"),
                ("0.0f32", "00000000"),
                ("-0.0f32", "80000000"),
                ("f32.INF", "7f800000"),
                ("-f32.INF", "ff800000"),
                ("1.401298464324817e-45f32", "00000001"),
                ("3.4028234663852886e38f32", "7f7fffff"),
            ],
        ),
        (
            64,
            vec![
                ("1.0", "3ff0000000000000"),
                ("-2.5", "c004000000000000"),
                ("0.0", "0000000000000000"),
                ("-0.0", "8000000000000000"),
                ("f64.INF", "7ff0000000000000"),
                ("-f64.INF", "fff0000000000000"),
                ("5e-324", "0000000000000001"),
                ("1.7976931348623157e308", "7fefffffffffffff"),
            ],
        ),
    ] {
        for (value, big) in values {
            let little: String = big
                .as_bytes()
                .rchunks(2)
                .map(|pair| std::str::from_utf8(pair).unwrap())
                .collect();
            for (order, expected) in [("Big", big), ("Little", little.as_str())] {
                native(
                    &format!(
                        r#"
mut buffer = std.bytes.with_capacity(32)?
buffer.push(170u8)?
std.encoding.append_f{width}(&mut buffer, {value}, Endian.{order})?
buffer.push(187u8)?
print(std.encoding.hex_text(&buffer)?)?
std.encoding.pack_f{width}(&mut buffer, 1, {value}, Endian.{order})
print(std.encoding.hex_text(&buffer)?)?
source = std.encoding.hex_from_text("{expected}")?
print(std.encoding.unpack_f{width}(&source, 0, Endian.{order}) == {value})?
print(std.encoding.unpack_f{width}(&buffer[1:buffer.len() - 1], 0, Endian.{order}) == {value})?
"#
                    ),
                    &format!("aa{expected}bb\naa{expected}bb\nTrue\nTrue"),
                );
            }
        }
    }
}

#[test]
fn ieee_float_raw_representations_survive_calls_results_and_endianness() {
    // Include signaling/quiet NaNs of both signs, payloads, subnormals and
    // largest finite values, then deterministic varied patterns. Rust builds
    // the input byte strings; no float operation generates them.
    let mut cases32 = vec![
        0u32, 0x80000000, 1, 0x007fffff, 0x00800000, 0x7f7fffff, 0x7f800000, 0xff800000,
        0x7fc12345, 0xffc54321, 0x7f812345, 0xff854321,
    ];
    let mut cases64 = vec![
        0u64,
        0x8000000000000000,
        1,
        0x000fffffffffffff,
        0x0010000000000000,
        0x7fefffffffffffff,
        0x7ff0000000000000,
        0xfff0000000000000,
        0x7ff8123456789abc,
        0xfff8fedcba987654,
        0x7ff0123456789abc,
        0xfff0fedcba987654,
    ];
    let mut seed = 0x5eed123489abcdefu64;
    for _ in 0..256 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        cases32.push(seed as u32);
        cases64.push(seed);
    }
    for (width, bytes) in [
        (
            32,
            cases32
                .iter()
                .flat_map(|n| n.to_be_bytes())
                .collect::<Vec<_>>(),
        ),
        (64, cases64.iter().flat_map(|n| n.to_be_bytes()).collect()),
    ] {
        let data = hex(&bytes);
        let size = width / 8;
        let source = program(&format!(
            r#"
source = std.encoding.hex_from_text("{data}")?
mut buffer = std.bytes.with_capacity(16)?
mut failures = 0
for offset in range(0, source.len(), {size}):
    value = std.encoding.unpack_f{width}(&source, offset, Endian.Big)
    buffer.clear()
    std.encoding.append_f{width}(&mut buffer, value, Endian.Little)?
    # A second decode/encode crosses both byte orders and a Result return.
    little = std.encoding.unpack_f{width}(&buffer, 0, Endian.Little)
    std.encoding.pack_f{width}(&mut buffer, 0, little, Endian.Big)
    for index in range({size}):
        if buffer[index] != source[offset + index]:
            failures += 1
print(failures)?
"#
        ));
        for optimize in [false, true] {
            assert_eq!(output_with_optimization(&source, optimize), "0");
        }
    }
}

#[test]
fn ieee_float_fields_support_final_valid_offsets_and_adjacent_fields() {
    native(
        r#"
mut buffer = std.encoding.hex_from_text("aa0000000000000000bb")?
std.encoding.pack_f64(&mut buffer, 2, -2.5, Endian.Big)
std.encoding.pack_u16(&mut buffer, 0, 513u16, Endian.Big)
print(std.encoding.hex_text(&buffer)?)?
std.encoding.pack_f32(&mut buffer, 6, 1.0f32, Endian.Little)
print(std.encoding.hex_text(&buffer)?)?
"#,
        "0201c004000000000000\n0201c00400000000803f",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn ieee_float_fields_do_not_allocate_and_failed_growth_is_atomic() {
    native(
        r#"
mut buffer = std.bytes.with_capacity(32)?
buffer.resize(16, 170u8)?
mut full = std.encoding.hex_from_text("abcd")?
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
std.encoding.pack_f32(&mut buffer, 1, -2.5f32, Endian.Big)
std.encoding.pack_f64(&mut buffer, 5, 1.0, Endian.Little)
std.encoding.append_f32(&mut buffer, 1.0f32, Endian.Little)?
std.encoding.append_f64(&mut buffer, -2.5, Endian.Big)?
a = std.encoding.unpack_f32(&buffer, 1, Endian.Big)
b = std.encoding.unpack_f64(&buffer, 5, Endian.Little)
c = std.encoding.append_f32(&mut full, 1.0f32, Endian.Big)
d = std.encoding.append_f64(&mut full, 1.0, Endian.Little)
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(a, b, buffer.len(), buffer.capacity())?
print(str.repr(c)?, str.repr(d)?)?
print(full.len(), full.capacity(), std.encoding.hex_text(&full)?)?
"#,
        "-2.5 1.0 28 32\nResult[(), E].Err(E.Allocation(AllocError.OutOfMemory)) Result[(), E].Err(E.Allocation(AllocError.OutOfMemory))\n2 2 abcd",
    );
}

#[test]
fn float_representation_intrinsics_are_reserved_for_std() {
    for (name, value) in [
        ("f32_bits", "1.0f32"),
        ("f64_bits", "1.0"),
        ("f32_from_bits", "1u32"),
        ("f64_from_bits", "1u64"),
    ] {
        let intrinsic = format!("__encoding_{name}");
        let error = rejected(&program(&format!("drop({intrinsic}({value}))")));
        assert!(
            error.contains("reserved for the standard library"),
            "{error}"
        );
    }
}

#[test]
fn relocated_compiler_keeps_float_encoding_embedded() {
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let compiler = dir.path().join("compiler");
    support::install_executable(
        std::path::Path::new(env!("CARGO_BIN_EXE_plenty")),
        &compiler,
    );
    let source = dir.path().join("main.plenty");
    std::fs::write(&source, program(r#"
mut record = std.bytes.with_capacity(12)?
std.encoding.append_f32(&mut record, -2.5f32, Endian.Big)?
std.encoding.append_f64(&mut record, 1.0, Endian.Little)?
print(std.encoding.hex_text(&record)?)?
print(std.encoding.unpack_f32(&record, 0, Endian.Big), std.encoding.unpack_f64(&record, 4, Endian.Little))?
"#)).unwrap();
    let check = Command::new(&compiler)
        .arg("--check")
        .arg(&source)
        .env("PATH", "")
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let executable = dir.path().join("program");
    let compile = Command::new(&compiler)
        .arg("--compile")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(executable).output().unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"c0200000000000000000f03f\n-2.5 1.0\n");
}

#[test]
fn text_decoders_accept_ranges_without_an_encoded_input_buffer() {
    native(
        r#"
hex = "!c3a900!"
print(std.encoding.hex_from_text(&hex[1:-1])?.to_text()? == "é\0")?
base32 = "!MY======!"
base32hex = "!CO======!"
print(std.encoding.base32_from_text(&base32[1:-1])?.to_text()? == "f")?
print(std.encoding.base32hex_from_text(&base32hex[1:-1])?.to_text()? == "f")?
base64 = "!Zg==!"
url = "!Zg!"
print(std.encoding.base64_from_text(&base64[1:-1])?.to_text()? == "f")?
print(std.encoding.base64url_from_text(&url[1:-1])?.to_text()? == "f")?
mime = "!Zg==\r\n!"
print(std.encoding.base64mime_from_text(&mime[1:-1])?.to_text()? == "f")?
symbols = "!ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/!"
custom = std.encoding.custom(&symbols[1:-1])?
print(custom.from_text(&base64[1:-1])?.to_text()? == "f")?
pem = "!-----BEGIN DATA-----\nZg==\n-----END DATA-----\n!"
print(std.encoding.pem_from_text(&pem[1:-1], b"DATA")?.to_text()? == "f")?
print(std.encoding.hex_from_text(&hex[1:1])?.to_text()? == "")?
"#,
        "True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue",
    );
}

#[test]
fn selected_base64_refusal_order_and_release() {
    let source = r#"
import std.encoding as enc
from std.encoding import EncodingError

def main() -> Result[(), IoError | EncodingError]:
    none = budget("none", 0, AllocError.CapacityOverflow)
    with use(&none):
        match enc.base64_from_text("Zg"):
            case Err(EncodingError.InvalidLength):
                pass
            case _:
                print("expected length error")?
        match enc.base64_decode(b"!!!!"):
            case Err(EncodingError.Allocation(AllocError.CapacityOverflow)):
                pass
            case _:
                print("expected owner refusal")?
    drop(none)
    one = budget("one", 1)
    with use(&one):
        print(enc.base64url_encode(b"x").is_err())?
    drop(one)
    empty = budget("empty", 1)
    with use(&empty):
        print(enc.base64_encode(b"")?.capacity())?
    drop(empty)
    pair = budget("pair", 2)
    with use(&pair):
        match enc.base64_text(b"hello"):
            case Err(EncodingError.Allocation(AllocError.OutOfMemory)):
                pass
            case _:
                print("expected text refusal")?
    drop(pair)
    inline = budget("inline", 2)
    with use(&inline):
        print(enc.base64url_text(b"hello")?)?
    drop(inline)
    late = budget("late", 2)
    framed = "!aGVsbG9!"
    with use(&late):
        match enc.base64url_from_text(&framed[1:-1]):
            case Err(EncodingError.NonCanonical(index)):
                print(index)?
            case _:
                print("expected unused bits")?
    drop(late)
    Ok(())
"#;
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        "refused none\nnone 0 0\nrefused one\nTrue\none 0 1\n0\nempty 0 1\nrefused pair\npair 0 2\naGVsbG8\ninline 0 2\n6\nlate 0 2\n",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn selected_codecs_use_only_preallocated_blocks_and_retain_storage() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.encoding as enc

pub class Pool:
    blocks: list[alloc.ByteBlock]
    pub def allocate(self: &mut Pool, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        if request.size() > 1024:
            return Err(AllocError.CapacityOverflow)
        self.blocks.pop().ok_or(AllocError.OutOfMemory)
    pub def release(self: &mut Pool, block: alloc.ByteBlock) -> ():
        self.blocks.append(block).unwrap()

def main() -> Result[(), IoError | AllocError | enc.EncodingError]:
    root = alloc.system()
    layout = alloc.layout(1024, 64).unwrap()
    mut blocks = list[alloc.ByteBlock]()?
    for _ in range(72):
        blocks.append(root.block(&layout)?)?
    out = alloc.allocator(&root, Pool(blocks)).unwrap()
    data = b"\xfb\xff\xfehello"
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    padded = with use(&out):
        enc.base64_encode(data)?
    bare = with use(&out):
        enc.base64url_encode(data)?
    a = with use(&out):
        enc.base64_decode(&padded)?
    b = with use(&out):
        enc.base64url_decode(&bare)?
    labels = with use(&out):
        (enc.base64_text(data)?, enc.base64url_text(data)?)
    text, url = labels
    c = with use(&out):
        enc.base64_from_text(&text)?
    mut d = with use(&out):
        enc.base64url_from_text(&url)?
    digits = with use(&out):
        enc.hex_encode(data)?
    binary = with use(&out):
        enc.hex_decode(&digits)?
    label = with use(&out):
        enc.hex_text(data)?
    framed = "!FbFfFe68656C6c6F!"
    mut parsed = with use(&out):
        enc.hex_from_text(&framed[1:-1])?
    upper = with use(&out):
        enc.base32_encode(data)?
    extended = with use(&out):
        enc.base32hex_encode(data)?
    plain = with use(&out):
        enc.base32_decode(&upper)?
    alt = with use(&out):
        enc.base32hex_decode(&extended)?
    spellings = with use(&out):
        (enc.base32_text(data)?, enc.base32hex_text(data)?)
    standard, sortable = spellings
    decoded = with use(&out):
        enc.base32_from_text(&standard)?
    mut restored = with use(&out):
        enc.base32hex_from_text(&sortable)?
    symbols = "!abcdefghijklmnopqrstuvwxyz234567!"
    codec = enc.custom_in(&out, &symbols[1:-1], Nothing)?
    packed = with use(&out):
        codec.encode(data)?
    unpacked = with use(&out):
        codec.decode(&packed)?
    lower = with use(&out):
        codec.text(data)?
    mut original = with use(&out):
        codec.from_text(&lower)?
    drop(codec)
    message = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ123456"
    wrapped = enc.base64mime_encode_in(&out, message)?
    mail = enc.base64mime_text_in(&out, message)?
    body = enc.base64mime_decode_in(&out, &wrapped)?
    mut payload = enc.base64mime_from_text_in(&out, &mail)?
    label_bytes = b"!DATA!"
    pem = enc.pem_encode_in(&out, message, &label_bytes[1:-1])?
    pem_text = enc.pem_text_in(&out, message, b"DATA")?
    der = enc.pem_decode_in(&out, &pem, b"DATA")?
    mut parsed_der = enc.pem_from_text_in(&out, &pem_text, b"DATA")?
    drop(out)
    pem_ok = der == parsed_der and der == body and pem.matches(85, b"\n")
    parsed_der.resize(128, 0u8)?
    mime_ok = body == payload and body.matches(0, message) and wrapped.matches(76, b"\r\n")
    payload.resize(128, 0u8)?
    custom_ok = original == a and unpacked == a
    original.resize(64, 0u8)?
    radix_ok = plain == a and alt == a and decoded == a and restored == a
    restored.resize(64, 0u8)?
    hex_ok = binary == parsed and parsed == a
    parsed.resize(64, 0u8)?
    same = a == b and b == c and c == d and a.matches(0, data)
    d.resize(64, 0u8)?
    print("__test_end_no_allocations__")?
    print("__test_restore_allocations__")?
    print(pem_ok, pem.capacity(), der.capacity(), parsed_der.len())?
    print(mime_ok, wrapped.capacity(), body.capacity(), payload.len())?
    print(lower, custom_ok, packed.capacity(), unpacked.capacity(), original.len())?
    print(standard, sortable, radix_ok, upper.capacity(), alt.capacity(), restored.len())?
    print(label, hex_ok, digits.capacity(), binary.capacity(), parsed.len())?
    print(text, url, same, padded.capacity(), bare.capacity(), a.capacity(), d.len())?
    Ok(())
"#,
        concat!(
            "__test_fail_allocations_after_0__\n__test_begin_no_allocations__\n",
            "__test_end_no_allocations__\n__test_restore_allocations__\n",
            "True 122 58 128\n",
            "True 82 58 128\n",
            "7p7742dfnrwg6 True 13 8 64\n",
            "7P7742DFNRWG6=== VFVVSQ35DHM6U=== True 16 8 64\n",
            "fbfffe68656c6c6f True 16 8 64\n",
            "+//+aGVsbG8= -__-aGVsbG8 True 12 11 8 64\n"
        ),
    );
}

#[test]
fn ordinary_codecs_allow_actors_and_selected_calls_observe_provider_locks() {
    super::test_std_alloc::assert_stdout(
        r#"import std.actor as actors
import std.encoding as enc
def main() -> Result[(), IoError | enc.EncodingError]:
    codec = enc.custom("0123456789ABCDEF")?
    block = enc.pem_text(b"hello", b"DATA")?
    print(enc.pem_from_text(&block, b"DATA")?.len())?
    print(enc.base64mime_text(b"hello")?)?
    print(codec.text(b"f")?, enc.base32_text(b"f")?, enc.base32hex_text(b"f")?)?
    print(actors.heaps_live(), enc.base64_text(b"hello")?, enc.hex_text(b"hello")?)?
    Ok(())
"#,
        "5\naGVsbG8=\n66 MY====== CO======\n0 aGVsbG8= 68656c6c6f\n",
    );
    for body in [
        r#"with use(out):
        drop(enc.hex_text(b"hello"))"#,
        r#"with use(out):
        drop(enc.base64_text(b"hello"))"#,
        r#"with use(out):
        drop(enc.base32_text(b"hello"))"#,
        r#"with use(out):
        drop(enc.base32hex_text(b"hello"))"#,
        r#"with use(out):
        drop(enc.base64url_text(b"hello"))"#,
        r#"codec = enc.custom("01").unwrap()
    with use(out):
        drop(codec.text(b"hello"))"#,
        r#"drop(enc.pem_text_in(out, b"hello", b"DATA"))"#,
        r#"drop(enc.pem_from_text_in(out, "-----BEGIN DATA-----\nZg==\n-----END DATA-----", b"DATA"))"#,
        r#"drop(enc.base64mime_text_in(out, b"hello"))"#,
        r#"drop(enc.base64mime_from_text_in(out, "Z g=="))"#,
        r#"drop(enc.custom_in(out, "01"))"#,
    ] {
        super::test_std_alloc_slice_clist::check_provider_join(
            &format!(
                r#"import std.encoding as enc
def work(out: &alloc.Allocator) -> ():
    {body}"#
            ),
            "with spawn(work, &out).drop_job().unwrap() as task:\n        with guard.lock():\n            task.join()",
            "\"ordinary\"",
            true,
            Some("worker can lock a `Mutex[i64]`"),
        );
    }
}

#[test]
fn scoped_hex_checks_the_label_limit_before_using_either_provider() {
    let source = r#"
import std.encoding as enc

def label(data: &[u8], limit: i64, work: &alloc.Allocator, dest: &alloc.Allocator) -> Result[str, enc.EncodingError]:
    if len(data) > limit // 2:
        return Err(enc.EncodingError.Allocation(AllocError.CapacityOverflow))
    encoded = with use(work):
        enc.hex_encode(data)?
    with use(dest):
        encoded.to_text_lossy().map_error(enc.EncodingError.Allocation)

def attempt(limit: i64, blocks: i64) -> Result[(), IoError]:
    work = budget("work", 2)
    dest = budget("dest", blocks)
    result = label(b"maple", limit, &work, &dest)
    drop(work)
    drop(dest)
    match result:
        case Ok(text):
            print(text)?
        case Err(reason):
            print(reason)?
    Ok(())

def main() -> Result[(), IoError]:
    attempt(9, 0)?
    attempt(10, 0)?
    attempt(10, 1)?
    Ok(())
"#;
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        concat!(
            "work 2 0\ndest 0 0\nstd.encoding.EncodingError.Allocation(AllocError.CapacityOverflow)\n",
            "refused dest\nwork 0 2\ndest 0 0\nstd.encoding.EncodingError.Allocation(AllocError.OutOfMemory)\n",
            "work 0 2\n6d61706c65\ndest 0 1\n",
        ),
    );
}

#[test]
fn selected_hex_checks_length_before_storage_and_digits_afterward() {
    let source = r#"
import std.encoding as enc
from std.encoding import EncodingError

def main() -> Result[(), IoError | AllocError | EncodingError]:
    none = budget("none", 0, AllocError.CapacityOverflow)
    with use(&none):
        match enc.hex_from_text("abc"):
            case Err(EncodingError.InvalidLength):
                pass
            case _:
                print("expected length error")?
        match enc.hex_decode(b"zz"):
            case Err(EncodingError.Allocation(AllocError.CapacityOverflow)):
                pass
            case _:
                print("expected owner refusal")?
    drop(none)
    empty = budget("empty", 1)
    with use(&empty):
        print(enc.hex_decode(b"")?.capacity())?
    drop(empty)
    owner = budget("owner", 1)
    with use(&owner):
        print(enc.hex_encode(b"x").is_err())?
    drop(owner)
    small = budget("small", 2)
    with use(&small):
        print(enc.hex_text(b"abc")?)?
    drop(small)
    stage = budget("stage", 2)
    with use(&stage):
        match enc.hex_text(b"abcd"):
            case Err(EncodingError.Allocation(AllocError.OutOfMemory)):
                pass
            case _:
                print("expected text refusal")?
    drop(stage)
    late = budget("late", 4)
    for framed in ["!AAbbZ0!", "!AAbb0Z!"]?:
        with use(&late):
            match enc.hex_from_text(&framed[1:-1]):
                case Err(EncodingError.InvalidByte(index)):
                    print(index)?
                case _:
                    print("expected bad digit")?
    drop(late)
    Ok(())
"#;
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        concat!(
            "refused none\nnone 0 0\n0\nempty 0 1\nrefused owner\nTrue\nowner 0 1\n",
            "616263\nsmall 0 2\nrefused stage\nstage 0 2\n4\n5\nlate 0 4\n"
        ),
    );
}

#[test]
fn selected_base32_checks_shape_before_storage_and_releases_partial_results() {
    let source = r#"
import std.encoding as enc
from std.encoding import EncodingError

def main() -> Result[(), IoError | EncodingError]:
    none = budget("none", 0, AllocError.CapacityOverflow)
    with use(&none):
        match enc.base32_from_text("M======="):
            case Err(EncodingError.InvalidLength):
                pass
            case _:
                print("expected impossible symbol count")?
        match enc.base32hex_decode(b"CO=============="):
            case Err(EncodingError.InvalidPadding(2)):
                pass
            case _:
                print("expected excess padding")?
        match enc.base32_decode(b"M0======"):
            case Err(EncodingError.Allocation(AllocError.CapacityOverflow)):
                pass
            case _:
                print("expected owner refusal")?
    drop(none)
    empty = budget("empty", 1)
    with use(&empty):
        print(enc.base32hex_text(b"")?.byte_len())?
    drop(empty)
    owner = budget("owner", 1)
    with use(&owner):
        print(enc.base32_encode(b"f").is_err())?
    drop(owner)
    stage = budget("stage", 2)
    with use(&stage):
        match enc.base32hex_text(b"f"):
            case Err(EncodingError.Allocation(AllocError.OutOfMemory)):
                pass
            case _:
                print("expected text refusal")?
    drop(stage)
    late = budget("late", 4)
    framed = "!CP======!"
    with use(&late):
        match enc.base32hex_from_text(&framed[1:-1]):
            case Err(EncodingError.NonCanonical(index)):
                print(index)?
            case _:
                print("expected unused bits")?
        match enc.base32_decode(b"MZXW6YQ0"):
            case Err(EncodingError.InvalidByte(index)):
                print(index)?
            case _:
                print("expected bad symbol")?
    drop(late)
    Ok(())
"#;
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        concat!(
            "refused none\nnone 0 0\n0\nempty 0 1\nrefused owner\nTrue\nowner 0 1\n",
            "refused stage\nstage 0 2\n1\n7\nlate 0 4\n"
        ),
    );
}

#[test]
fn selected_custom_tables_and_results_have_independent_lifetimes() {
    let source = r#"
import std.encoding as enc
from std.encoding import EncodingError

def main() -> Result[(), IoError | EncodingError]:
    tables = budget("tables", 4)
    codec = enc.custom_in(&tables, "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")?
    drop(tables)
    print(codec.text(b"f")?)?
    stage = budget("stage", 2)
    with use(&stage):
        match codec.text(b"f"):
            case Err(EncodingError.Allocation(AllocError.OutOfMemory)):
                pass
            case _:
                print("expected text refusal")?
    drop(stage)
    results = budget("results", 4)
    encoded = with use(&results):
        match codec.from_text("MZ======"):
            case Err(EncodingError.NonCanonical(index)):
                print(index)?
            case _:
                print("expected unused bits")?
        codec.encode(b"f")?
    drop(results)
    drop(codec)
    print(encoded.matches(0, b"MY======"))?
    drop(encoded)
    Ok(())
"#;
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        "MY======\nrefused stage\nstage 0 2\n1\ntables 0 4\nTrue\nresults 0 4\n",
    );
}

#[test]
fn selected_custom_releases_partial_tables_and_preserves_validation_order() {
    let source = r#"
import std.encoding as enc
from std.encoding import EncodingError

def main() -> Result[(), IoError | EncodingError]:
    for limit in range(4):
        out = budget("partial", limit, AllocError.CapacityOverflow)
        match enc.custom_in(&out, "01"):
            case Err(EncodingError.Allocation(AllocError.CapacityOverflow)):
                pass
            case _:
                print("expected table refusal")?
    invalid = budget("invalid", 12)
    print(enc.custom_in(&invalid, "012").is_err())?
    print(enc.custom_in(&invalid, "0é").is_err())?
    print(enc.custom_in(&invalid, "01", Some(32u8)).is_err())?
    print(enc.custom_in(&invalid, "0=").is_err())?
    match enc.custom_in(&invalid, "00"):
        case Err(EncodingError.InvalidAlphabet):
            pass
        case _:
            print("expected duplicate symbol")?
    drop(invalid)
    Ok(())
"#;
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        concat!(
            "refused partial\npartial 0 0\nrefused partial\npartial 0 1\n",
            "refused partial\npartial 0 2\nrefused partial\npartial 0 3\n",
            "True\nTrue\nTrue\nTrue\ninvalid 0 12\n"
        ),
    );
}

#[test]
fn selected_mime_releases_staging_and_reports_original_offsets() {
    let source = r#"
import std.encoding as enc
from std.encoding import EncodingError

def main() -> Result[(), IoError | EncodingError]:
    for n in range(5):
        out = budget("encode", n, AllocError.CapacityOverflow)
        match enc.base64mime_text_in(&out, b"hello"):
            case Err(EncodingError.Allocation(AllocError.CapacityOverflow)):
                pass
            case _:
                print("expected encoding refusal")?
    for n in range(4):
        out = budget("decode", n)
        match enc.base64mime_decode_in(&out, b"Z g=="):
            case Err(EncodingError.Allocation(AllocError.OutOfMemory)):
                pass
            case _:
                print("expected decoding refusal")?
    empty = budget("empty", 2)
    print(enc.base64mime_from_text_in(&empty, " \t\r\n")?.len())?
    drop(empty)
    short = budget("short", 2)
    match enc.base64mime_from_text_in(&short, "Z g"):
        case Err(EncodingError.InvalidLength):
            pass
        case _:
            print("expected bad length")?
    drop(short)
    late = budget("late", 12)
    framed = "! Z !g= !"
    match enc.base64mime_from_text_in(&late, &framed[1:-1]):
        case Err(EncodingError.InvalidByte(index)):
            print(index)?
        case _:
            print("expected bad symbol")?
    match enc.base64mime_decode_in(&late, b"Z\tg= =A==="):
        case Err(EncodingError.InvalidPadding(index)):
            print(index)?
        case _:
            print("expected bad padding")?
    match enc.base64mime_from_text_in(&late, " \tZ h==\r\n"):
        case Err(EncodingError.NonCanonical(index)):
            print(index)?
        case _:
            print("expected unused bits")?
    drop(late)
    Ok(())
"#;
    let mut expected = two_stage_codec_refusals();
    expected.push_str("0\nempty 0 2\nshort 0 2\n3\n3\n4\nlate 0 12\n");
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        &expected,
    );
}

fn two_stage_codec_refusals() -> String {
    let mut expected = String::new();
    for (name, requests) in [("encode", 5), ("decode", 4)] {
        for n in 0..requests {
            expected.push_str(&format!("refused {name}\n{name} 0 {n}\n"));
        }
    }
    expected
}

#[test]
fn selected_pem_checks_framing_before_storage_and_releases_partial_results() {
    let source = r#"
import std.encoding as enc
from std.encoding import EncodingError

def main() -> Result[(), IoError | EncodingError]:
    label = b"DATA"
    frame = b"-----BEGIN DATA-----\nZg==\n-----END DATA-----\n"
    none = budget("none", 0)
    match enc.pem_encode_in(&none, b"f", b"BAD  LABEL"):
        case Err(EncodingError.PemLabel):
            pass
        case _:
            print("expected invalid label")?
    match enc.pem_text_in(&none, b"", label):
        case Err(EncodingError.InvalidLength):
            pass
        case _:
            print("expected empty input rejection")?
    match enc.pem_decode_in(&none, frame, b"OTHER"):
        case Err(EncodingError.PemLabel):
            pass
        case _:
            print("expected label mismatch")?
    match enc.pem_decode_in(&none, &frame[:-2], label):
        case Err(EncodingError.InvalidPem(_)):
            pass
        case _:
            print("expected truncated boundary")?
    drop(none)
    for n in range(5):
        out = budget("encode", n, AllocError.CapacityOverflow)
        match enc.pem_text_in(&out, b"f", label):
            case Err(EncodingError.Allocation(AllocError.CapacityOverflow)):
                pass
            case _:
                print("expected encoding refusal")?
    for n in range(4):
        out = budget("decode", n)
        match enc.pem_decode_in(&out, frame, label):
            case Err(EncodingError.Allocation(AllocError.OutOfMemory)):
                pass
            case _:
                print("expected decoding refusal")?
    short = budget("short", 2)
    match enc.pem_from_text_in(&short, "-----BEGIN DATA-----\nZg\n-----END DATA-----", label):
        case Err(EncodingError.InvalidLength):
            pass
        case _:
            print("expected bad length")?
    drop(short)
    late = budget("late", 12)
    text = "!-----BEGIN DATA-----\r\nAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\r\nZ!==\r\n-----END DATA-----!"
    match enc.pem_from_text_in(&late, &text[1:-1], label):
        case Err(EncodingError.InvalidByte(index)):
            print(index)?
        case _:
            print("expected bad symbol")?
    match enc.pem_decode_in(&late, b"-----BEGIN DATA-----\nZ=g=\n-----END DATA-----", label):
        case Err(EncodingError.InvalidPadding(index)):
            print(index)?
        case _:
            print("expected bad padding")?
    match enc.pem_from_text_in(&late, "-----BEGIN DATA-----\nZh==\n-----END DATA-----", label):
        case Err(EncodingError.NonCanonical(index)):
            print(index)?
        case _:
            print("expected unused bits")?
    drop(late)
    Ok(())
"#;
    let expected = format!(
        "none 0 0\n{}short 0 2\n89\n22\n22\nlate 0 12\n",
        two_stage_codec_refusals()
    );
    super::test_std_alloc::assert_stdout(
        &format!("{}{source}", super::test_std_alloc_set_algebra::POLICY),
        &expected,
    );
}
