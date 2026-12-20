//! Scratch classifies the entire type, including every inactive arm.
//! These examples deliberately use ordinary values a programmer could have
//! built independently. Neither the allocation site nor the current contents
//! can change which exits are accepted.
fn check(source: &str) -> Result<(), String> {
    plenty::check_source(source)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[test]
fn structural_scratch_exits() {
    for (ty, value, plain) in [
        ("bool", "True", true),
        ("i64", "7", true),
        ("(i64, bool)", "(7, True)", true),
        ("Option[i64]", "Some(7)", true),
        ("Row[i64]", "Row(7)", true),
        ("Row[Row[i64]]", "Row(Row(7))", true),
        ("str", "\"literal\"", false),
        ("Option[str]", "Nothing", false),
        ("Option[str]", "Some(\"label\")", false),
        ("Row[str]", "Row(\"text\")", false),
        ("list[i64]", "[7].unwrap()", false),
        ("list[str]", "[\"label\"].unwrap()", false),
        ("dict[str, i64]", "{\"item\": 7}.unwrap()", false),
        ("set[i64]", "{7}.unwrap()", false),
        ("Box[i64]", "Box(7).unwrap()", false),
        (
            "Box[list[str]]",
            "Box([\"label\"].unwrap()).unwrap()",
            false,
        ),
    ] {
        for (case, output, body, after, accepted) in [
            ("result", ty, "produce()?", "    Ok(out)", plain),
            (
                "promoted result",
                ty,
                "promote(produce()?)?",
                "    Ok(out)",
                true,
            ),
            ("return", ty, "return produce()", "", plain),
            (
                "promoted return",
                ty,
                "return promote(produce())?",
                "",
                true,
            ),
            (
                "error propagated by `?`",
                "i64",
                "fail()?",
                "    Ok(out)",
                plain,
            ),
            (
                "error promoted at exit",
                "i64",
                "promote(fail())?",
                "",
                true,
            ),
            (
                "error promoted on return",
                "i64",
                "return promote(fail())?",
                "",
                true,
            ),
        ] {
            let error = if case.starts_with("error") {
                format!("AllocError | {ty}")
            } else {
                "AllocError".to_owned()
            };
            let binding = if after.is_empty() { "" } else { "out = " };
            let source = format!(
                r#"class Row[T]:
    value: T

def produce() -> Result[{ty}, AllocError]:
    Ok({value})

def fail() -> Result[i64, {ty}]:
    Err({value})

def run() -> Result[{output}, {error}]:
    {binding}with scratch(8192)?:
        {body}
{after}

def main() -> ():
    drop(run())
"#
            );
            // Going through a local function value cannot change the exit
            // rule, including when a failed call propagates its payload.
            let target = if case.starts_with("error") {
                "fail"
            } else {
                "produce"
            };
            let indirect = source.replace(
                &format!("        {body}"),
                &format!(
                    "        f = {target}\n        {}",
                    body.replace(target, "f")
                ),
            );
            for program in [&source, &indirect] {
                match check(program) {
                    Ok(()) if accepted => {}
                    Err(why) if !accepted && why.contains(&format!("scratch {case}")) => {}
                    actual => panic!(
                        "{ty} {case}, expected acceptance = {accepted}, got {actual:?}\n{program}"
                    ),
                }
            }
        }
    }
}
