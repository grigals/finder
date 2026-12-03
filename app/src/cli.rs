//! Searches from the command line. `sfind.exe` starts this and passes on what it prints.
use crate::mcp::Server;
use serde_json::{Value, json};
use std::io::Write;

const HELP: &str = "\
Finds files and folders by name.

Usage: sfind [options] <search>

  -n, --limit <number>   at most this many results (default 100; 0 = all)
  -s, --sort <column>    name, path, size, extension, modified or created
  -r, --reverse          the other way round
  -p, --match-path       look at the whole path
  -c, --match-case       tell upper from lower case
  -w, --whole-word       whole words only
  -x, --regex            the search is a regular expression
  -l, --long             size and date before each path
      --json             one JSON object per line
      --count            only the number of results
      --root <folder>    look only in this folder (can be repeated); reads it anew
  -h, --help             this text
  -v, --version          the version

Put a search in quotes when it contains | < > or &, for example
  sfind \"ext:pdf size:>1mb dm:thisweek\"
It ends with 0 when something was found, 1 when nothing was, and 2 on an error.";

#[derive(Default, Debug, PartialEq)]
struct Options {
    words: Vec<String>,
    roots: Vec<String>,
    limit: Option<u64>,
    sort: Option<String>,
    reverse: bool,
    path: bool,
    case: bool,
    word: bool,
    regex: bool,
    long: bool,
    json: bool,
    count: bool,
    help: bool,
    version: bool,
}

fn options(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args;
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "-n" | "--limit" => {
                o.limit = Some(
                    value()?
                        .parse()
                        .map_err(|_| format!("{a} needs a number"))?,
                )
            }
            "-s" | "--sort" => o.sort = Some(value()?),
            "--root" => o.roots.push(value()?),
            "-r" | "--reverse" => o.reverse = true,
            "-p" | "--match-path" => o.path = true,
            "-c" | "--match-case" => o.case = true,
            "-w" | "--whole-word" => o.word = true,
            "-x" | "--regex" => o.regex = true,
            "-l" | "--long" => o.long = true,
            "--json" => o.json = true,
            "--count" => o.count = true,
            "-h" | "--help" | "/?" => o.help = true,
            "-v" | "--version" => o.version = true,
            "--" => o.words.extend(it.by_ref()),
            x if x.len() > 1 && x.starts_with('-') => {
                return Err(format!(
                    "There is no option {x}. Try --help, or put -- before the search."
                ));
            }
            _ => o.words.push(a),
        }
    }
    Ok(o)
}

pub fn main(args: impl Iterator<Item = String>) -> i32 {
    match options(args).and_then(|o| search(&o, &mut std::io::BufWriter::new(std::io::stdout()))) {
        Ok(found) => !found as i32,
        Err(m) => {
            eprintln!("{m}");
            2
        }
    }
}

fn search(o: &Options, out: &mut impl Write) -> Result<bool, String> {
    if o.version {
        let _ = writeln!(out, "Swiftfind {}", env!("CARGO_PKG_VERSION"));
        return Ok(true);
    }
    if o.help || o.words.is_empty() {
        let _ = writeln!(out, "{HELP}");
        return Ok(o.help);
    }
    let sort = o.sort.as_deref().unwrap_or("name");
    let biggest_first = matches!(sort, "size" | "modified" | "created");
    let limit = match o.limit {
        Some(0) => u64::MAX,
        l => l.unwrap_or(100),
    };
    let mut server = Server::new(o.roots.clone(), None);
    server.wait = true;
    server.contents = o
        .words
        .iter()
        .any(|w| w.to_lowercase().contains("content:"));
    let mut done = 0;
    loop {
        let r = server.tool(
            "search_files",
            &json!({
                "query": o.words.join(" "), "sort": sort, "descending": biggest_first != o.reverse,
                "limit": if o.count { 1 } else { (limit - done).min(500) }, "offset": done,
                "match_path": o.path, "match_case": o.case, "whole_word": o.word, "regex": o.regex,
            }),
        )?;
        let total = r["total"].as_u64().unwrap_or(0);
        if o.count {
            let _ = writeln!(out, "{total}");
            return Ok(total > 0);
        }
        for x in r["results"].as_array().into_iter().flatten() {
            if writeln!(out, "{}", line(x, o)).is_err() {
                return Ok(true); // nobody is reading any more
            }
            done += 1;
        }
        if done >= limit || r["next_offset"].is_null() {
            let _ = out.flush();
            if done < total && o.limit.is_none() {
                eprintln!("{done} of {total} shown; -n 0 shows all");
            }
            return Ok(total > 0);
        }
    }
}

fn line(x: &Value, o: &Options) -> String {
    if o.json {
        return x.to_string();
    }
    let path = x["path"].as_str().unwrap_or("");
    if !o.long {
        return path.to_string();
    }
    let size = x["size"]
        .as_u64()
        .map_or("<DIR>".into(), crate::shell::thousands);
    let date: String = x["modified"]
        .as_str()
        .unwrap_or("")
        .replace('T', " ")
        .chars()
        .take(16)
        .collect();
    format!("{size:>18}  {date:16}  {path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Options, String> {
        options(line.split(' ').map(String::from))
    }

    #[test]
    fn understands_options() {
        let o = parse("-n 5 --sort size report -p 2024 -- -x").unwrap();
        assert_eq!(
            (o.limit, o.sort.as_deref(), o.path, o.regex),
            (Some(5), Some("size"), true, false)
        );
        assert_eq!(o.words, ["report", "2024", "-x"]);
        assert!(parse("-n").is_err() && parse("-n x").is_err() && parse("--nope a").is_err());
    }
    #[test]
    fn prints_results() {
        let d = std::env::temp_dir().join(format!("swiftfind-cli-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for k in 0..7 {
            std::fs::write(d.join(format!("file {k}.txt")), vec![b'x'; 1500 + k]).unwrap();
        }
        let root = d.to_string_lossy().into_owned();
        let run = |line: &str| {
            let mut o = parse(line).unwrap();
            o.roots = vec![root.clone()];
            let mut out = vec![];
            let found = search(&o, &mut out).unwrap();
            (found, String::from_utf8(out).unwrap())
        };
        let (found, text) = run("-n 2 -s size ext:txt");
        assert!(found);
        assert_eq!(text, format!("{root}\\file 6.txt\n{root}\\file 5.txt\n"));
        std::fs::write(d.join("copy of 3.txt"), vec![b'x'; 1503]).unwrap();
        assert_eq!(run("dupecontent:").1.lines().count(), 2);
        assert_eq!(run("--count content:xxx").1, "8\n");
        std::fs::remove_file(d.join("copy of 3.txt")).unwrap();
        assert_eq!(run("--count ext:txt"), (true, "7\n".into()));
        assert_eq!(run("nothing-like-it"), (false, String::new()));
        assert!(
            run("-l -n 1 ext:txt")
                .1
                .trim_start()
                .starts_with("1,500  20")
        );
        assert!(run("--json -n 1 ext:txt").1.starts_with('{'));
        std::fs::remove_dir_all(d).unwrap();
    }
}
