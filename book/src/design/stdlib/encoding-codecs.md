# Base32, MIME, PEM and custom alphabets

These operations extend [`std.encoding`](encoding.md). They are implemented in
Plenty over [`Bytes`](bytes.md), without another runtime primitive or native
dependency. Inputs are whole buffers; there is no streaming state.

```plenty
import std.bytes
import std.encoding
from std.encoding import EncodingError

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | EncodingError]:
    data = std.bytes.from_text("hello")?
    print(std.encoding.base32_text(&data)?)?
    print(std.encoding.base32_from_text("NBSWY3DP")?.to_text()?)?
    lower = std.encoding.custom("abcdefghijklmnopqrstuvwxyz234567", Nothing)?
    text = lower.text(&data)?
    print(text, lower.from_text(&text)?.to_text()?)?
    Ok(())
```
```output
NBSWY3DP
hello
nbswy3dp hello
```

## Base32

`base32` uses the uppercase alphabet `ABCDEFGHIJKLMNOPQRSTUVWXYZ234567` from
[RFC 4648 section 6](https://www.rfc-editor.org/rfc/rfc4648.html#section-6).
`base32hex` uses `0123456789ABCDEFGHIJKLMNOPQRSTUV` from section 7. Both require
`=` padding to complete eight-symbol groups. They are case-sensitive and do
not accept whitespace, `0`/`1` substitutions, or nonzero unused trailing bits.

| Function suffix, for both `base32` and `base32hex` | Result |
|---|---|
| `_encode(source: &[u8])` | `Result[Bytes, EncodingError]` |
| `_decode(source: &[u8])` | `Result[Bytes, EncodingError]` |
| `_text(source: &[u8])` | `Result[str, EncodingError]` |
| `_from_text(text: &strview)` | `Result[Bytes, EncodingError]` |

To [choose storage](alloc.md), append `_in` to any of these functions
and pass a borrowed allocator first. Both alphabets keep the same input
and result types.

| Base32 | Base32hex | Selected storage |
|---|---|---|
| `base32_encode_in(&out, source)` | `base32hex_encode_in(&out, source)` | Encoded bytes |
| `base32_decode_in(&out, source)` | `base32hex_decode_in(&out, source)` | Decoded bytes |
| `base32_text_in(&out, source)` | `base32hex_text_in(&out, source)` | Temporary bytes and nonempty output text |
| `base32_from_text_in(&out, text)` | `base32hex_from_text_in(&out, text)` | Decoded bytes from borrowed UTF-8 |

For example, `f` encodes as `MY======` or `CO======`. Unpadded forms are
available through `custom` below; a decoder never guesses the padding policy.
The empty input encodes as empty, not a group of padding characters.

Range validation comes first. Padded lengths must be a multiple of eight.
After stripping trailing padding, the number of symbols must describe whole
bytes with fewer unused bits than a symbol. Padding must fill exactly one
partial group. The decoder then reserves output before checking individual
symbols and unused bits. For example, with an exhausted allocator,
`base32_from_text_in(&out, "MY")` reports `InvalidLength`, while
`base32_from_text_in(&out, "M0======")` reports `Allocation`.
Impossible lengths produce `InvalidLength`. Excessive or misplaced padding
produces `InvalidPadding(index)` when the preceding length checks pass.

## MIME line wrapping

`base64mime_encode`, `base64mime_decode`, `base64mime_text` and
`base64mime_from_text` have the corresponding base64 signatures.
To choose storage, pass the allocator first in `base64mime_encode_in`,
`base64mime_decode_in`, `base64mime_text_in` or `base64mime_from_text_in`.

The encoder produces padded standard base64 with CRLF **between** lines of at
most 76 symbols, following the line width of
[RFC 2045 section 6.8](https://www.rfc-editor.org/rfc/rfc2045.html#section-6.8).
It adds no final CRLF and emits nothing for empty input. Add the surrounding
message headers and any final line termination in the enclosing protocol.

The decoder skips only ASCII space, tab, CR and LF. It then applies ordinary
strict base64 length, alphabet, padding and trailing-bit validation. It accepts
unwrapped text and does not enforce a line width. This is deliberately narrower
than RFC 2045's permissive recovery from arbitrary non-alphabet bytes: punctuation,
non-ASCII whitespace, and damaged padding remain errors. Error indexes still
refer to the original buffer, including skipped whitespace; `_from_text` indexes
are UTF-8 byte offsets. It does not parse MIME headers or multipart messages.

## PEM

```text
pem_encode(source: &[u8], label: &[u8])
    -> Result[Bytes, EncodingError]
pem_text(source: &[u8], label: &[u8])
    -> Result[str, EncodingError]
pem_decode(source: &[u8], label: &[u8])
    -> Result[Bytes, EncodingError]
pem_from_text(text: &strview, label: &[u8]) -> Result[Bytes, EncodingError]
```

To choose storage, pass a borrowed allocator before the same arguments
in `pem_encode_in`, `pem_text_in`, `pem_decode_in` or `pem_from_text_in`.
For example, `pem_from_text_in(&out, &pem, b"PUBLIC KEY")` uses `out`
for both the compact Base64 body and the returned bytes.

These functions read and write one block in the strict form of
[RFC 7468](https://www.rfc-editor.org/rfc/rfc7468.html) (section 3,
`stricttextualmsg`), the textual wrapping of DER keys and certificates.
`label` is the text between `BEGIN ` and the dashes, such as `b"PUBLIC KEY"`
or `b"PRIVATE KEY"`; a `bytes` literal costs no allocation. The decoder takes
the label it expects, so a private key cannot be read where a public key was
meant.

```plenty
import std.bytes
import std.encoding
from std.encoding import EncodingError

def main() -> Result[(), AllocError | IoError | std.bytes.BytesError | EncodingError]:
    pem = "-----BEGIN PUBLIC KEY-----\nMCowBQYDK2VwAyEA11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=\n-----END PUBLIC KEY-----\n"
    der = std.encoding.pem_from_text(pem, b"PUBLIC KEY")?
    print(der.len(), std.encoding.pem_text(&der, b"PUBLIC KEY")? == pem)?
    print(str.repr(std.encoding.pem_from_text(pem, b"PRIVATE KEY"))?)?
    Ok(())
```
```output
44 True
Result[std.bytes.Bytes, std.encoding.EncodingError].Err(std.encoding.EncodingError.PemLabel)
```

The decoder accepts exactly:

- `-----BEGIN LABEL-----` at the start of the view, with the expected label;
- one line terminator, LF or CRLF, used for every line that follows;
- padded standard base64 in lines of exactly 64 symbols, except a final line of
  1 to 64 symbols, with at least one symbol in all;
- `-----END LABEL-----` with the same label;
- at most one final line terminator, then the end of the view.

Explanatory text around the block, RFC 1421 headers such as `Proc-Type`,
blank lines, spaces, tabs, and other line widths are errors. A label that is
not an RFC 7468 label (printable ASCII except `-`, with single spaces or
hyphens only between other characters) or a BEGIN label other than `label` is
`PemLabel`. Other structural errors are `InvalidPem(index)`; base64 errors give
the same variants as `base64_decode`. Every index is a position in `source`.
The decoder does not interpret the DER it returns; the
[key import functions](crypto-keys.md) do.

The encoder writes that form with LF terminators, including a final one. An
empty range has no strict PEM form and is `InvalidLength`.

## Reusable custom encoding

```text
custom(symbols: &strview, padding: Option[u8] = Some(61u8))
    -> Result[Encoding, EncodingError]
custom_in[A](storage: &A, symbols: &strview, padding: Option[u8] = Some(61u8))
    -> Result[Encoding, EncodingError]
```

`symbols` lists digits in increasing value order. It must contain 2, 4, 8, 16,
32 or 64 distinct printable ASCII bytes (`!` through `~`). A padding byte must
also be printable ASCII and must not occur in the alphabet. Invalid settings
return `InvalidAlphabet`. `Some(61u8)` means `=`; `Nothing` forbids padding.
With no configured padding, `=` may itself be an alphabet symbol.

`Encoding` owns its validated tables and has four methods:

| Method | Result |
|---|---|
| `encode(source: &[u8])` | `Result[Bytes, EncodingError]` |
| `decode(source: &[u8])` | `Result[Bytes, EncodingError]` |
| `text(source: &[u8])` | `Result[str, EncodingError]` |
| `from_text(text: &strview)` | `Result[Bytes, EncodingError]` |

Choose table storage with `custom_in(&tables, symbols, padding)`. Choose
result storage separately on each call. The methods above use ordinary
storage even when `tables` supplied the alphabet.

| Method | Storage selected by `out` |
|---|---|
| `encode_in(&out, source)` | Encoded bytes |
| `decode_in(&out, source)` | Decoded bytes |
| `text_in(&out, source)` | Temporary encoded bytes and any string allocation |
| `from_text_in(&out, text)` | Decoded bytes from borrowed UTF-8 |

Bits are read most significant first. Padding completes the smallest group of
symbols representing whole bytes. Decoding accepts only the selected alphabet
and policy, with zero unused trailing bits; it does not fold case, translate
lookalike characters, ignore whitespace, or automatically detect a radix.
If no padding is configured, a byte outside the alphabet is `InvalidByte`,
including `=`. If configured, misplaced occurrences of that padding byte are
`InvalidPadding`.

For a known protocol, prefer the named codec. Construct a custom encoding once
and reuse it when the protocol requires a different alphabet or padding. The
[tutorial](../../tutorial/07-modules/07-standard-encoding.md) demonstrates this.

## Allocation and limits

Base32 and custom encode/decode allocate one result buffer of exactly its final
length. Fixed Base32 alphabets need no temporary table. Even empty output
needs a byte owner. Nonempty Base32 text has at least eight symbols and
always needs a string allocation. The `_in` forms release temporary storage
on success or refusal and never retry with another allocator. Returned byte
buffers keep the selected allocator for growth.

Each encoding owns a copy of the alphabet and a 128-byte decoding table.
Construction releases partial tables on failure. Construction and all codec
operations report allocation failures as `EncodingError.Allocation`.
The source and existing encoding remain unchanged on failure.

MIME encoding holds padded Base64 bytes while building the wrapped buffer.
Text output then copies the wrapped bytes into a string. MIME decoding
borrows the input bytes and allocates a compact copy before checking the
Base64 length, so allocation can fail even for malformed input. The compact
copy stays live while decoding the result. The MIME `_in` forms use the
same allocator for every buffer and any string allocation.

PEM encoding checks the label and rejects empty input before allocating.
It holds the Base64 body while building the framed buffer. Text output
then copies the framed bytes into a string. Decoding validates the label
and framing before allocating a compact body, then checks Base64 length
before reserving decoded output. The PEM `_in` forms use the selected
allocator throughout and release temporary buffers on success or failure.
The codec does not erase [key material](crypto-keys.md#allocation-and-key-material)
before releasing buffers.

All operations take linear time in input length. Base32 output is
`8 * ceil(n / 5)` bytes. Unpadded custom output is `ceil(8n / bits_per_symbol)`;
padded output rounds that to a whole symbol group. New radix encoders reject
unrepresentable size arithmetic with `InvalidLength`. No custom bit order,
case folding, ignored-character configuration, or arbitrary wrapping is exposed.
