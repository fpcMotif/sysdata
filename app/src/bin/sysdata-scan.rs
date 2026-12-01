fn main() -> anyhow::Result<()> {
    let inventory = sysdata_menu::scan::snapshot();
    println!("{}", serde_json::to_string_pretty(&inventory)?);
    Ok(())
}
