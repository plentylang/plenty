//! Offline help. Only the help subcommand reads the embedded book excerpts or
//! asks the parser for a standard-library declaration.
use std::error::Error;
use std::fmt::Write;
use std::path::PathBuf;

const USAGE: &str = "plenty help [TOPIC | std.MODULE.NAME | --search TEXT]";
const CATALOGUE: &str = include_str!("../book/src/design/stdlib/index.md");

struct Topic {
    name: &'static str,
    path: &'static str,
    page: &'static str,
    heading: &'static str,
}

macro_rules! topic {
    ($name:literal, $path:literal, $heading:literal) => {
        Topic {
            name: $name,
            path: $path,
            page: include_str!(concat!("../book/src/", $path)),
            heading: $heading,
        }
    };
}

const TOPICS: &[Topic] = &[
    topic!(
        "ownership",
        "tutorial/04-collections/element-borrows.md",
        "## Borrow part of a list"
    ),
    topic!(
        "errors",
        "tutorial/03-absence/propagation.md",
        "# Pass a failure back with `?`"
    ),
    topic!(
        "allocation",
        "tutorial/04-collections/allocation.md",
        "# Handle allocation failures"
    ),
];

impl Topic {
    // Include exactly the first complete tested example under the heading.
    fn excerpt(&self) -> Result<String, String> {
        let page = self.page.replace("\r\n", "\n");
        let body = page
            .split_once(self.heading)
            .map(|(_, rest)| rest)
            .and_then(|s| s.split_once("\n```output\n"))
            .and_then(|(example, rest)| rest.split_once("\n```").map(|(out, _)| (example, out)))
            .filter(|(example, _)| example.contains("\n```plenty\n") && !example.contains("\n## "))
            .ok_or_else(|| format!("missing tested example in {}", self.path))?;
        Ok(format!(
            "{}{}\n```output\n{}\n```\n",
            self.heading, body.0, body.1
        ))
    }
}

fn reference(path: &str) -> String {
    // A book source tree is optional. Never follow a path supplied as a query.
    let root = std::env::var_os("PLENTY_BOOK").map(PathBuf::from);
    let (file, anchor) = path
        .split_once('#')
        .map_or((path, ""), |(file, _)| (file, &path[file.len()..]));
    let local = root.map(|root| root.join(file)).filter(|p| p.is_file());
    match local {
        Some(file) => format!("Book: {}{anchor}\n", file.display()),
        None => format!("Book: book/src/{path}\n"),
    }
}

fn lookup(query: &str) -> Result<String, Box<dyn Error>> {
    let matches = plenty::standard_declarations(query)?;
    let Some((name, _)) = matches.first() else {
        return Err(
            format!("unknown topic or public declaration `{query}`. Try `plenty help`").into(),
        );
    };
    if matches.iter().any(|(other, _)| other != name) {
        let mut names = matches
            .iter()
            .map(|(item, _)| item.as_str())
            .collect::<Vec<_>>();
        names.dedup();
        return Err(format!(
            "ambiguous name `{query}`. Choose a qualified name\n  {}",
            names.join("\n  ")
        )
        .into());
    }
    let mut result = format!("{name}\n");
    for (_, declaration) in &matches {
        writeln!(result, "{declaration}")?;
    }
    if name == "std.text.join" {
        let page = include_str!("../book/src/design/stdlib/text.md").replace("\r\n", "\n");
        let (_, description) = page
            .split_once("## Joining pieces\n\n")
            .ok_or("missing join contract")?;
        writeln!(result, "\n{}", description.split("\n\n").next().unwrap())?;
    }
    let page = CATALOGUE
        .lines()
        .filter_map(|line| {
            let (module, link) = line.strip_prefix("| [`")?.split_once("`](")?;
            let (path, _) = link.split_once(')')?;
            name.strip_prefix(module)?
                .starts_with('.')
                .then_some((module, path))
        })
        .max_by_key(|(module, _)| module.len());
    if let Some((_, path)) = page {
        result.push_str(&reference(&format!("design/stdlib/{path}")));
    }
    Ok(result)
}

pub fn render(args: &[String]) -> Result<String, Box<dyn Error>> {
    let mut result = format!(
        "plenty {} ({})\n",
        env!("CARGO_PKG_VERSION"),
        plenty::native_target()
    );
    match args {
        [] => {
            writeln!(result, "{USAGE}\n\nTopics")?;
            for topic in TOPICS {
                writeln!(
                    result,
                    "  {}  {}",
                    topic.name,
                    topic.heading.trim_start_matches('#').trim()
                )?;
            }
            result.push_str("\nTry `plenty help --search slice` or `plenty help std.text.join`.\n");
        }
        [flag, term] if flag == "--search" && !term.trim().is_empty() => {
            let term = term.trim().to_lowercase();
            let mut found = false;
            for topic in TOPICS {
                let body = topic.excerpt()?;
                if topic.name.contains(&term) || body.to_lowercase().contains(&term) {
                    writeln!(
                        result,
                        "  {}  {}",
                        topic.name,
                        topic.heading.trim_start_matches('#').trim()
                    )?;
                    found = true;
                }
            }
            if !found {
                return Err(format!("no help topic matches `{term}`").into());
            }
        }
        [name] if !name.starts_with('-') && !name.is_empty() => {
            if let Some(topic) = TOPICS.iter().find(|t| t.name == name) {
                result.push_str(&topic.excerpt()?);
                result.push_str(&reference(topic.path));
            } else {
                result.push_str(&lookup(name)?);
            }
        }
        _ => return Err(format!("usage: {USAGE}").into()),
    }
    Ok(result)
}
