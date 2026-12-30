//! `atlas dev url <service>`: where one service answers, for a person (`open $(atlas dev url web)`) or a script (`--json`).

use anyhow::Result;
use atlas_core::util::expand_tilde;
use atlas_i18n::t;
use atlas_tui::status::{UrlError, service_url};
use clap::Args;

use super::AtlasCommand;

/// Exit code when the service runs nowhere and `--running` asked for a live one.
const EXIT_NOT_RUNNING: i32 = 1;
/// Exit code for a name that is no service of this project.
const EXIT_UNKNOWN: i32 = 3;

#[derive(Debug, Args)]
pub struct UrlArgs {
    /// The service, as named in atlas.yaml
    pub service: String,
    /// Print {service, hostname, url, port, state} as JSON
    #[arg(long)]
    pub json: bool,
    /// Exit 1 unless the service is running in a live atlas dev
    #[arg(long)]
    pub running: bool,
    #[arg(short, long, default_value = ".")]
    pub dir: String,
}

impl AtlasCommand for UrlArgs {
    async fn run(self) -> Result<()> {
        let dir = std::path::PathBuf::from(expand_tilde(&self.dir));
        let root = atlas_config::find_root(&dir).unwrap_or(dir);
        let info = match service_url(&root, &self.service) {
            Ok(i) => i,
            Err(UrlError::Unknown { known }) => {
                if self.json {
                    println!(
                        "{}",
                        serde_json::json!({ "error": "unknown_service", "service": self.service, "known": known })
                    );
                } else {
                    let unknown = t!(
                        "cmd_misc_url_unknown",
                        service = self.service.as_str(),
                        known = known.join(", ")
                    );
                    eprintln!("{} {unknown}", atlas_i18n::chrome::error());
                }
                std::process::exit(EXIT_UNKNOWN);
            }
            Err(UrlError::Config(e)) => anyhow::bail!(e),
        };
        let running = info.state.as_deref() == Some("running");
        if self.json {
            println!("{}", serde_json::to_string_pretty(&info)?);
        } else if let Some(url) = &info.url {
            println!("{url}");
        } else {
            let none = t!("cmd_misc_url_no_port", service = self.service.as_str());
            eprintln!("{} {none}", atlas_i18n::chrome::error());
            std::process::exit(EXIT_NOT_RUNNING);
        }
        if self.running && !running {
            if !self.json {
                let stopped = t!("cmd_misc_url_not_running", service = self.service.as_str());
                eprintln!("{} {stopped}", atlas_i18n::chrome::warning());
            }
            std::process::exit(EXIT_NOT_RUNNING);
        }
        Ok(())
    }
}
