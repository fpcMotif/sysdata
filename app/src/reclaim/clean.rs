use crate::inventory::byte_string;
use crate::scan::item::StorageItem;

#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    NotRequested,
    Plan,
    Apply,
    Invalid(String),
}

pub fn parse(arguments: &[String]) -> Request {
    let flags: std::collections::BTreeSet<&str> =
        arguments.iter().skip(1).map(String::as_str).filter(|a| a.starts_with("--")).collect();
    let asked = flags.contains("--clean") || flags.contains("--apply");
    if asked && let Some(unknown) = flags.iter().find(|f| !matches!(**f, "--clean" | "--apply")) {
        return Request::Invalid(format!("Unknown option {unknown}. Usage: sysdata-scan --clean [--apply]"));
    }
    if !flags.contains("--clean") {
        return if flags.contains("--apply") {
            Request::Invalid("--apply only works with --clean. Usage: sysdata-scan --clean [--apply]".to_owned())
        } else {
            Request::NotRequested
        };
    }
    if flags.contains("--apply") { Request::Apply } else { Request::Plan }
}

pub fn plan(items: &[StorageItem]) -> String {
    if items.is_empty() {
        return "Nothing marked Safe is taking space right now.".to_owned();
    }
    let total: i64 = items.iter().filter_map(|i| i.size_bytes).sum();
    let mut lines = vec![format!("{} Safe items, {}:", items.len(), byte_string(total))];
    for item in items {
        lines.push(format!("  {}  {}", byte_string(item.size_bytes.unwrap_or(0)), item.name));
        lines.extend(item.action.plan().into_iter().map(|operation| format!("      {operation}")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Safety};
    use crate::scan::item::ReclaimAction;

    fn args(list: &[&str]) -> Vec<String> {
        std::iter::once("sysdata-scan").chain(list.iter().copied()).map(str::to_owned).collect()
    }

    fn item(name: &str, bytes: i64) -> StorageItem {
        StorageItem::new(
            name,
            Category::Packages,
            name,
            "",
            Some(bytes),
            Safety::Safe,
            ReclaimAction::RemovePaths(vec![format!("/tmp/sysdata-clean/{name}").into()]),
        )
    }

    #[test]
    fn no_flags_means_the_scan_runs_normally() {
        assert_eq!(parse(&args(&[])), Request::NotRequested);
        assert_eq!(parse(&args(&["--json"])), Request::NotRequested);
    }

    #[test]
    fn clean_alone_only_plans() {
        assert_eq!(parse(&args(&["--clean"])), Request::Plan);
    }

    #[test]
    fn deleting_has_to_be_asked_for_by_name() {
        assert_eq!(parse(&args(&["--clean", "--apply"])), Request::Apply);
        assert!(matches!(parse(&args(&["--apply"])), Request::Invalid(_)));
    }

    #[test]
    fn an_unknown_option_is_refused_rather_than_ignored() {
        let Request::Invalid(message) = parse(&args(&["--clean", "--force"])) else { panic!("expected invalid") };
        assert!(message.contains("--force"));
    }

    #[test]
    fn the_plan_names_every_item_and_its_command() {
        let text = plan(&[item("npm cache", 2_000_000_000), item("pip cache", 500_000_000)]);
        assert!(text.starts_with("2 Safe items, "));
        assert!(text.contains("npm cache"));
        assert!(text.contains("Delete /tmp/sysdata-clean/pip cache"));
    }

    #[test]
    fn an_empty_plan_says_so() {
        assert_eq!(plan(&[]), "Nothing marked Safe is taking space right now.");
    }
}
