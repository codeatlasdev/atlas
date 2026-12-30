use anyhow::Result;
use atlas_i18n::t;
use atlas_look::Out;

pub fn handle() -> Result<()> {
    let skills = atlas_skills::embedded::all();
    let out = Out::stdout();
    let rows: Vec<[String; 3]> = skills
        .iter()
        .map(|s| {
            [
                out.strong(&s.name),
                s.version.clone(),
                out.dim(&s.description),
            ]
        })
        .collect();
    for line in out.columns(2, &rows) {
        println!("{line}");
    }

    println!();
    let total = t!(
        "cmd_skills_list_total",
        count = skills.len(),
        version = env!("CARGO_PKG_VERSION")
    );
    println!("  {}", out.dim(&total));
    let hint = t!(
        "cmd_skills_install_hint",
        command = out.accent("atlas skills install")
    );
    println!("  {hint}");

    Ok(())
}
