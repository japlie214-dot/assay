//! Assay checks every commit the way a careful person would, and asks one more question that tests
//! cannot answer: is this still true to what the project wants to be?

mod audit;
mod auditor;
mod case;
mod commands;
mod config;
mod depth;
mod files;
mod hooks;
mod identity;
mod loaded;
mod mask;
mod memb;
mod project;
mod record;
mod recorder;
mod runner;
mod sandbox;
mod shell;
mod state;
mod stats;
mod verdict;
mod weaker;

pub const HELP: &str = "Assay checks every commit in the background and opens `git push` once it has passed.

  assay init [--name <name>]          switch it on for this repository
  assay status                        what is checked, what is open, what runs now
  assay audit [<commit>] [--deep]     check a commit now and wait for the result
  assay audit --release [<commit>]    check everything since the last release, by using it
  assay findings [--all]              what audits found and what is still open
  assay allow <commit> --reason \"...\" let a commit through without a pass (only you can)
  assay identity show                 what this project wants to be
  assay identity set <layer> <file>   save one layer: soul, craft, voice, glossary or ui
  assay identity check                what could be better about it
  assay runcard show                  how the auditor runs this project
  assay runcard set <file>            save it as a draft
  assay runcard approve               the user agrees with it
  assay loaded [--session <id>]       which identity a chat was given, and what has changed since
  assay stats [--json]                what the audits found and what they cost
  assay doctor                        is everything in place?
  assay off                           stop checking this repository (nothing is deleted)
  assay --version";

/// How to call this program with these words, in a shell that may not know its name.
pub fn command(words: &str) -> String {
    let path =
        std::env::current_exe().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| "assay".into());
    // Only PowerShell needs the `&`, and Bash would take it for something else.
    let call = if cfg!(windows) { "& " } else { "" };
    if path.contains(' ') { format!("{call}\"{path}\" {words}") } else { format!("{path} {words}") }
}

/// A command in a message is one that can be copied: nobody has `assay` on the search path.
pub fn runnable(text: &str) -> String {
    text.replace("`assay ", &format!("`{}", command("")))
}

fn main() {
    // Not `args`, which ends the process at a name that is no proper Unicode.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if let Some(code) = sandbox::inner(&words) {
        std::process::exit(code);
    }
    if let ["hook", name] = words.as_slice() {
        std::process::exit(hooks::run(name));
    }
    if let ["runner", name] = words.as_slice() {
        if let Err(why) = runner::run(name) {
            files::note_error("runner", &why);
            std::process::exit(1);
        }
        return;
    }
    if let ["start-runner", name] = words.as_slice() {
        std::process::exit(i32::from(runner::start_and_leave(name).is_err()));
    }
    // `assay doctor | head -3`: whoever reads has heard enough, and that is no crash.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if info.payload_as_str().is_some_and(|t| t.starts_with("failed printing to stdout")) {
            std::process::exit(1);
        }
        usual(info);
    }));
    match commands::run(&words) {
        Ok(code) => std::process::exit(code),
        Err(why) => {
            eprintln!("{}", runnable(&why));
            std::process::exit(1);
        }
    }
}
