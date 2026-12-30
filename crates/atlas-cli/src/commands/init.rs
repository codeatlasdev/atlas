use std::path::Path;

use anyhow::Result;
use atlas_core::domain::project::initial_config;
use atlas_i18n::t;
use clap::Args;

use super::AtlasCommand;

#[derive(Debug, Args)]
pub struct InitArgs {
    #[arg(short, long, default_value = ".")]
    pub dir: String,
    /// Print the atlas.yaml it would write and write nothing (works when one exists, to compare)
    #[arg(long)]
    pub dry_run: bool,
    /// Print JSON (file, written, yaml, and what was detected with the reason for each service)
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for InitArgs {
    async fn run(self) -> Result<()> {
        if self.dry_run || self.json {
            return preview(&self.dir, self.dry_run, self.json);
        }
        handle(&self.dir).await
    }
}

/// `--dry-run` and/or `--json`: the file `atlas init` writes, for a person (`--dry-run`) or a program (`--json`, the
/// detection with the reason behind every service). `--json` alone still writes the file.
fn preview(dir: &str, dry_run: bool, json: bool) -> Result<()> {
    let root = Path::new(dir);
    let config_path = root.join("atlas.yaml");
    if !dry_run && config_path.exists() {
        anyhow::bail!(t!(
            "cmd_misc_init_exists",
            dir = root
                .canonicalize()
                .unwrap_or(root.to_path_buf())
                .display()
                .to_string()
        ));
    }
    let (yaml, detection) = initial_config(root);
    if !dry_run {
        std::fs::write(&config_path, &yaml)?;
    }
    if json {
        let out = serde_json::json!({
            "file": config_path.display().to_string(),
            "written": !dry_run,
            "yaml": yaml,
            "detection": detection,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        print!("{yaml}");
    }
    Ok(())
}

pub async fn handle(dir: &str) -> Result<()> {
    let root = Path::new(dir);

    let config_path = root.join("atlas.yaml");
    if config_path.exists() {
        anyhow::bail!(t!(
            "cmd_misc_init_exists",
            dir = root
                .canonicalize()
                .unwrap_or(root.to_path_buf())
                .display()
                .to_string()
        ));
    }

    let (yaml, detection) = initial_config(root);

    std::fs::write(&config_path, &yaml)?;

    let out = atlas_look::Out::stdout();
    let done = atlas_look::Mark::Done;
    println!(
        "{}",
        out.said(done, &out.strong(&t!("cmd_misc_init_created")))
    );

    if detection.language != "unknown" {
        let detail = match detection.framework.as_deref() {
            Some(fw) => format!("{} ({})", detection.language, fw),
            None => detection.language.clone(),
        };
        println!("  {}", t!("cmd_misc_init_detected", detail = detail));
    }

    if detection.services.is_empty() {
        println!("  {}", t!("cmd_misc_init_no_services"));
    } else {
        let names: Vec<&str> = detection.services.iter().map(|s| s.name.as_str()).collect();
        println!(
            "  {}",
            t!("cmd_misc_init_services", names = names.join(", "))
        );
    }
    println!("{}", out.next("atlas dev", ""));

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_init_creates_file() {
        let dir = tempfile::TempDir::new().unwrap();
        handle(dir.path().to_str().unwrap()).await.unwrap();
        assert!(dir.path().join("atlas.yaml").exists());
    }

    #[tokio::test]
    async fn test_init_fails_if_exists() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(dir.path().join("atlas.yaml"), "name: x\n").unwrap();
        assert!(handle(dir.path().to_str().unwrap()).await.is_err());
    }
}
