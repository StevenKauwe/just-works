//! searchworks on the command line: build a site's index, saved as `searchworks.index`, and search it.
use clap::{Parser, Subcommand};
use jw_store::cli::Save;
use jw_store::{Spec, Store};
use searchworks::{Index, Page};
use serde_json::json;
use std::fs;
use std::path::Path;

const TOOL: &str = "searchworks";

#[derive(Parser)]
#[command(name = "searchworks", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build the index of a site's pages.
    Build {
        /// The pages: a JSON array of {"url", "title", "text"}, the text without markup. Path, store id or @name.
        pages: String,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        save: Save,
    },
    /// Print the pages that match every word of a query, best first.
    Search {
        /// The index: path, store id or @name.
        index: String,
        /// The words to look for.
        #[arg(required = true)]
        query: Vec<String>,
        /// The most pages to print.
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Print the results as JSON.
        #[arg(long)]
        json: bool,
    },
    #[command(flatten)]
    Store(jw_store::cli::Verb),
}

fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("searchworks: {error}");
        std::process::exit(1);
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Store(verb) => verb.run(TOOL),
        Command::Build { pages, json, save } => {
            let (path, recorded) = Store::open().input(TOOL, "pages", &pages)?;
            let pages: Vec<Page> = serde_json::from_slice(&read(&path)?)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let index = Index::build(pages);
            let bytes = index.to_bytes();
            let saved = save.file(
                Spec::new("searchworks.index", env!("CARGO_PKG_VERSION"), json!({}))
                    .input(recorded),
                "search.idx",
                |path| fs::write(path, &bytes).map_err(|e| format!("{}: {e}", path.display())),
            )?;
            let (pages, words) = (index.pages().len(), index.words());
            saved.print(
                json,
                json!({"pages": pages, "words": words, "bytes_out": bytes.len()}),
            );
            if !json {
                eprintln!(
                    "{pages} pages, {words} different words, {} bytes",
                    bytes.len()
                );
            }
            Ok(())
        }
        Command::Search {
            index,
            query,
            limit,
            json,
        } => {
            let (path, _) = Store::open().input(TOOL, "index", &index)?;
            let index =
                Index::from_bytes(&read(&path)?).map_err(|e| format!("{}: {e}", path.display()))?;
            let results = index.search(&query.join(" "), limit);
            if json {
                println!("{}", json!(results));
                return Ok(());
            }
            for hit in &results.hits {
                let snippet: String = hit.snippet.iter().map(|p| p.text.as_str()).collect();
                println!("{}  {}\n    {snippet}", hit.url, hit.title);
            }
            eprintln!("{} of {} matching pages", results.hits.len(), results.total);
            Ok(())
        }
    }
}
