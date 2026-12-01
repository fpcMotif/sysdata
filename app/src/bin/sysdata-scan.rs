use std::process::ExitCode;

use sysdata_menu::inventory::byte_string;
use sysdata_menu::reclaim::{batch, clean};

fn main() -> anyhow::Result<ExitCode> {
    let arguments: Vec<String> = std::env::args().collect();
    let apply = match clean::parse(&arguments) {
        clean::Request::NotRequested => {
            println!("{}", serde_json::to_string_pretty(&sysdata_menu::scan::snapshot())?);
            return Ok(ExitCode::SUCCESS);
        }
        clean::Request::Invalid(message) => {
            eprintln!("{message}");
            return Ok(ExitCode::from(2));
        }
        clean::Request::Plan => false,
        clean::Request::Apply => true,
    };

    let mut items = batch::safe_auto_items(&sysdata_menu::scan::inventory());
    items.sort_by_key(|i| std::cmp::Reverse(i.size_bytes.unwrap_or(0)));
    println!("{}", clean::plan(&items));
    if items.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    if !apply {
        println!("\nDry run: nothing was deleted. Run again with --apply to delete these.");
        return Ok(ExitCode::SUCCESS);
    }
    let outcome = batch::run(&items, true, batch::Settings::default());
    if let Some(message) = outcome.error_message() {
        eprintln!("{message}");
        return Ok(ExitCode::FAILURE);
    }
    println!("\nFreed {}.", byte_string(outcome.reclaimed_bytes));
    Ok(ExitCode::SUCCESS)
}
