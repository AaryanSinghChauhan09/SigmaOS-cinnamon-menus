// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! SigmaOS-cinnamon-menus — Cinnamon/freedesktop menu file tool.
//!
//! Commands:
//!   parse <file.menu>   — dump the parsed menu tree
//!   validate <file>     — check a .menu file parses cleanly
//!   tree <dir>          — parse every *.menu under a directory
//!
//! Also exposes the component's asset registry for API users.

use std::path::Path;
use std::process::ExitCode;

use sigmaos_cinnamon_menus::menu::{self, MenuEntry, MenuFile};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-cinnamon-menus: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-cinnamon-menus <command>\n\
         \n\
         commands:\n\
         \x20 parse <file.menu>\n\
         \x20 validate <file.menu>\n\
         \x20 tree <dir>";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn dump_menu(m: &MenuFile, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    let label = if m.name.is_empty() {
        m.id.as_str()
    } else {
        m.name.as_str()
    };
    out.push_str(&format!("{pad}+ {label}\n"));
    if !m.directory.is_empty() {
        out.push_str(&format!("{pad}  directory: {}\n", m.directory));
    }
    if !m.app_dir.is_empty() {
        out.push_str(&format!("{pad}  appdir: {}\n", m.app_dir));
    }
    for c in &m.children {
        match c {
            MenuEntry::Submenu(sub) => dump_menu(sub, depth + 1, out),
            MenuEntry::Include(r) => out.push_str(&format!("{pad}  include: {}\n", rule_str(r))),
            MenuEntry::Exclude(r) => out.push_str(&format!("{pad}  exclude: {}\n", rule_str(r))),
            MenuEntry::OnlyUnallocated => out.push_str(&format!("{pad}  only-unallocated\n")),
            MenuEntry::NotDeleted => out.push_str(&format!("{pad}  not-deleted\n")),
            MenuEntry::Deleted => out.push_str(&format!("{pad}  deleted\n")),
            MenuEntry::Separator => out.push_str(&format!("{pad}  ---\n")),
            MenuEntry::Move { old, new } => {
                out.push_str(&format!("{pad}  move: {old} -> {new}\n"));
            }
            MenuEntry::Alias { old, new } => {
                out.push_str(&format!("{pad}  alias: {old} -> {new}\n"));
            }
            MenuEntry::DefaultLayout(t) => {
                out.push_str(&format!("{pad}  layout: {}\n", t.replace('\n', " ")));
            }
            MenuEntry::Other { tag, text } => {
                out.push_str(&format!("{pad}  <{tag}> {text}\n"));
            }
        }
    }
}

fn rule_str(r: &menu::Rule) -> String {
    match r {
        menu::Rule::All => "<All/>".to_string(),
        menu::Rule::None => "<None/>".to_string(),
        menu::Rule::Category(c) => format!("Category={c}"),
        menu::Rule::Filename(f) => format!("Filename={f}"),
        menu::Rule::And(v) => format!(
            "And({})",
            v.iter().map(rule_str).collect::<Vec<_>>().join(", ")
        ),
        menu::Rule::Or(v) => format!(
            "Or({})",
            v.iter().map(rule_str).collect::<Vec<_>>().join(", ")
        ),
        menu::Rule::Not(r) => format!("Not({})", rule_str(r)),
        menu::Rule::Other { tag, text } => format!("<{tag}> {text}"),
    }
}

fn parse_file(path: &Path) -> Result<MenuFile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    menu::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn collect_menu_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            collect_menu_files(&p, out)?;
        } else if p.extension().is_some_and(|x| x == "menu") {
            out.push(p);
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        help();
    }
    let Some((cmd, rest)) = args.split_first() else {
        usage();
    };
    match cmd.as_str() {
        "parse" => {
            let Some(path) = rest.first() else {
                return fail("parse requires a file path");
            };
            match parse_file(Path::new(path)) {
                Ok(m) => {
                    let mut s = String::new();
                    dump_menu(&m, 0, &mut s);
                    print!("{s}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        "validate" => {
            let Some(path) = rest.first() else {
                return fail("validate requires a file path");
            };
            match parse_file(Path::new(path)) {
                Ok(m) => {
                    println!("{}: ok ({} submenus)", path, m.walk().len());
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        "tree" => {
            let Some(dir) = rest.first() else {
                return fail("tree requires a directory");
            };
            let mut files = Vec::new();
            if let Err(e) = collect_menu_files(Path::new(dir), &mut files) {
                return fail(format!("{dir}: {e}"));
            }
            files.sort();
            let mut bad = 0;
            for f in &files {
                match parse_file(f) {
                    Ok(m) => println!("{}: ok ({} submenus)", f.display(), m.walk().len()),
                    Err(e) => {
                        bad += 1;
                        eprintln!("{e}");
                    }
                }
            }
            println!("{}: {} files, {} failed", dir, files.len(), bad);
            if bad > 0 {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        _ => usage(),
    }
}
