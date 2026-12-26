//! The user documentation in `docs/` against the program, so that it cannot drift:
//! `docs/cli.md` carries `kisi help` verbatim and names every command and option (those of `kisi parasitics`
//! are in `docs/parasitics.md`),
//! `docs/preparing-a-board.md` names every gap of `kisi gaps`.
//!
//! `KISI_BLESS_DOCS=1 cargo test -p kisi-core --test docs` writes the current help texts into
//! these pages (the descriptions of new commands, options and gaps are written by hand).

use kisi_core::commands::{COMMANDS, HELP, HELP_PARASITICS};

fn doc_path(name: &str) -> String {
    format!("{}/../../docs/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn read(name: &str) -> String {
    std::fs::read_to_string(doc_path(name)).unwrap_or_else(|e| panic!("docs/{name}: {e}"))
}

/// Options that `commands::parse_args` accepts: the match arms `"--name" =>` in its source and in that of
/// `kisi parasitics` (`kisi_parasitics::Args::set`).
fn parsed_options() -> Vec<&'static str> {
    let src = [include_str!("../src/commands.rs"), include_str!("../../kisi-parasitics/src/options.rs")];
    let v: Vec<&str> = src
        .iter()
        .flat_map(|s| s.lines())
        .map(str::trim_start)
        .filter(|l| l.starts_with("\"--"))
        .filter_map(|l| l[1..].split_once("\" =>").map(|(o, _)| o))
        .collect();
    assert!(v.len() > 10, "options not found in commands.rs ({v:?})");
    v
}

/// The block between the markers of a help text in `docs/<file>` is that text; `KISI_BLESS_DOCS` writes it.
fn check_help_block(file: &str, name: &str, help: &str) -> String {
    let (begin, end) = (format!("<!-- BEGIN {name} (generated"), format!("<!-- END {name} -->"));
    let doc = read(file);
    let b = doc.find(&begin).unwrap_or_else(|| panic!("docs/{file}: BEGIN marker"));
    let b = b + doc[b..].find('\n').expect("line end") + 1;
    let e = doc.find(&end).unwrap_or_else(|| panic!("docs/{file}: END marker"));
    let want = format!("```text\n{help}\n```\n");
    if doc[b..e] != want {
        if std::env::var_os("KISI_BLESS_DOCS").is_some() {
            std::fs::write(doc_path(file), format!("{}{want}{}", &doc[..b], &doc[e..])).expect("write the help text");
        } else {
            panic!("docs/{file}: the block of `{name}` differs from the program – run `KISI_BLESS_DOCS=1 cargo test -p kisi-core --test docs`");
        }
    }
    doc
}

#[test]
fn docs_cli_help() {
    let doc = check_help_block("cli.md", "kisi help", HELP);
    let parasitics = check_help_block("parasitics.md", "kisi help parasitics", HELP_PARASITICS);
    for c in COMMANDS {
        assert!(doc.contains(&format!("### `{c}`")), "docs/cli.md: no section \"### `{c}`\"");
    }
    for o in parsed_options() {
        assert!(HELP.contains(o) || HELP_PARASITICS.contains(o), "kisi help does not mention {o}");
        let row = format!("| `{o}");
        assert!(
            doc.contains(&row) || parasitics.contains(&row),
            "docs/cli.md, docs/parasitics.md: no table row for {o}"
        );
    }
}

#[test]
fn docs_gap_ids() {
    // the gap ids: the first string after every `gap(` call in gaps.rs
    let src = include_str!("../src/gaps.rs");
    let mut ids = vec![];
    for (i, _) in src.match_indices("gap(") {
        if src[..i].ends_with("fn ") || src[..i].ends_with('_') {
            continue;
        }
        let rest = &src[i + 4..];
        let t = rest.trim_start();
        if let Some(t) = t.strip_prefix('"') {
            ids.push(&t[..t.find('"').unwrap()]);
        }
    }
    assert!(ids.len() >= 10, "gap ids not found in gaps.rs ({ids:?})");
    let doc = read("preparing-a-board.md");
    for id in ids {
        assert!(doc.contains(&format!("`{id}`")), "docs/preparing-a-board.md: gap `{id}` is not described");
    }
}
