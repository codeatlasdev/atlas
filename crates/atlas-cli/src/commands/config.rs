use std::path::PathBuf;

use anyhow::Result;
use atlas_core::util::expand_tilde;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum ConfigCommands {
    /// Validate atlas.yaml (+ atlas.local.yaml); prints OK or every error, exit 1 on errors
    Check {
        #[arg(short, long, default_value = ".")]
        dir: String,
        #[arg(long)]
        json: bool,
    },
    /// Print the JSON Schema for atlas.yaml to stdout
    Schema,
    /// Rewrite values that repeat a service's port into references to that port; comments and layout stay
    Migrate {
        /// Show what would change and write nothing
        #[arg(long)]
        dry_run: bool,
        /// Print JSON (file, written, edits, skipped)
        #[arg(long)]
        json: bool,
        #[arg(short, long, default_value = ".")]
        dir: String,
    },
    /// Show the config a run would use: every value with the file that set it, and the command that will run
    Explain {
        /// Only this service
        service: Option<String>,
        /// Print it as JSON (what the MCP tool atlas_config_explain returns)
        #[arg(long)]
        json: bool,
        #[arg(short, long, default_value = ".")]
        dir: String,
    },
    /// Show or set the display language (en, pt-BR); `ATLAS_LANG` overrides it per command
    Lang {
        /// Language to save in ~/.atlas/language (en, pt-BR); omit to show the current one
        #[arg(value_name = "TAG", conflicts_with = "unset")]
        tag: Option<String>,
        /// Remove the saved language: follow the system language
        #[arg(long)]
        unset: bool,
        /// Print JSON (language, source, preference, supported); machine output is never translated
        #[arg(long, conflicts_with_all = ["tag", "unset"])]
        json: bool,
    },
}

/// `atlas config explain` for a person: one line per value, `key  value  [source]`, the source as `atlas.yaml:12`
/// when the line is known. Keys and sources are config identifiers (`atlas.yaml`, `auto`), the same words `--json` uses.
fn print_explain(v: &serde_json::Value) {
    let show = |x: &serde_json::Value| match x {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => "-".into(),
        other => other.to_string(),
    };
    let from = |f: &serde_json::Value| match f["line"].as_u64() {
        Some(line) => format!("{}:{line}", show(&f["source"])),
        None => show(&f["source"]),
    };
    let out = Out::stdout();
    let source = |f: &serde_json::Value| out.dim(&format!("[{}]", from(f)));
    for (name, svc) in v["services"].as_object().into_iter().flatten() {
        println!("  {}  {}", out.strong(name), out.accent(&show(&svc["url"])));
        for key in [
            "port",
            "dir",
            "health",
            "ready_log",
            "enabled",
            "autostart",
            "depends_on",
        ] {
            let f = &svc[key];
            println!("    {key:<11} {}  {}", show(&f["value"]), source(f));
        }
        let cmd = &svc["command"];
        println!(
            "    {:<11} {}  {}",
            "command",
            show(&cmd["written"]),
            source(cmd)
        );
        if cmd["runs"] != cmd["written"] {
            println!("    {:<11} {}", "  runs", show(&cmd["runs"]));
        }
        for (k, e) in svc["env"].as_object().into_iter().flatten() {
            // i18n-ignore: `env` is the config key and the bracket a source identifier, the words `--json` uses
            println!("    env {k}={}  {}", show(&e["value"]), source(e));
        }
    }
}

/// `atlas config lang`: show, set or unset the display language.
fn lang(tag: Option<String>, unset: bool, json: bool) -> Result<()> {
    use atlas_core::lang;
    use atlas_i18n::t;
    if unset {
        lang::set_preference(None)?;
        println!("{}", t!("config_lang_unset"));
        return Ok(());
    }
    if let Some(tag) = tag {
        let Some(saved) = lang::normalize(&tag) else {
            anyhow::bail!(
                "{}",
                t!(
                    "config_lang_unsupported",
                    tag = tag.as_str(),
                    langs = lang::supported().join(", ")
                )
            );
        };
        lang::set_preference(Some(saved))?;
        println!("{}", t!("config_lang_set", lang = saved));
        if let Some(env) = std::env::var(lang::ENV)
            .ok()
            .filter(|v| !v.trim().is_empty())
        {
            eprintln!(
                "{}",
                t!("config_lang_set_env_warning", value = env.as_str())
            );
        }
        return Ok(());
    }
    let now = lang::resolve_source();
    let saved = lang::preference();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "language": now.tag,
                "source": now.source.as_str(),
                "preference": saved,
                "supported": lang::supported(),
            })
        );
        return Ok(());
    }
    println!("{}", t!("config_lang_current", lang = now.tag));
    println!("{}", t!("config_lang_source", source = now.source.as_str()));
    match saved {
        Some(saved) => println!("{}", t!("config_lang_saved", lang = saved)),
        None => println!("{}", t!("config_lang_saved_none")),
    }
    println!(
        "{}",
        t!(
            "config_lang_available",
            count = lang::supported().len(),
            langs = lang::supported().join(", ")
        )
    );
    Ok(())
}

impl ConfigCommands {
    pub fn run(self) -> Result<()> {
        match self {
            Self::Lang { tag, unset, json } => lang(tag, unset, json),
            Self::Schema => {
                println!("{}", atlas_config::json_schema());
                Ok(())
            }
            Self::Migrate { dry_run, json, dir } => {
                let root = PathBuf::from(expand_tilde(&dir));
                let root = atlas_config::find_root(&root).unwrap_or(root);
                let plan = atlas_config::migrate::plan(&root).map_err(anyhow::Error::msg)?;
                let written = !dry_run && atlas_config::migrate::apply(&plan)?;
                let file = plan.file.display().to_string();
                if json {
                    let out = serde_json::json!({
                        "file": file,
                        "written": written,
                        "edits": plan.edits,
                        "skipped": plan.skipped,
                    });
                    println!("{}", serde_json::to_string_pretty(&out)?);
                    return Ok(());
                }
                for e in &plan.edits {
                    // i18n-ignore: line, config path and the two texts, the fields `--json` prints
                    println!("  {}  {}  {} -> {}", e.line, e.path, e.from, e.to);
                }
                for s in &plan.skipped {
                    eprintln!(
                        "{} {}",
                        atlas_i18n::chrome::warning(),
                        t!(
                            "cmd_misc_config_migrate_skipped",
                            line = s.line.to_string(),
                            path = s.path.clone(),
                            to = s.to.clone()
                        )
                    );
                }
                let count = plan.edits.len().to_string();
                println!(
                    "{}",
                    if plan.edits.is_empty() {
                        t!("cmd_misc_config_migrate_none", file = file)
                    } else if written {
                        t!(
                            "cmd_misc_config_migrate_written",
                            file = file,
                            count = count
                        )
                    } else {
                        t!(
                            "cmd_misc_config_migrate_dry_run",
                            file = file,
                            count = count
                        )
                    }
                );
                Ok(())
            }
            Self::Explain { service, json, dir } => {
                let root = PathBuf::from(expand_tilde(&dir));
                let root = atlas_config::find_root(&root).unwrap_or(root);
                match atlas_tui::explain::explain(&root, service.as_deref()) {
                    Ok(v) if json => println!("{}", serde_json::to_string_pretty(&v)?),
                    Ok(v) => print_explain(&v),
                    Err(atlas_tui::explain::ExplainError::Unknown { known }) => {
                        eprintln!(
                            "{}",
                            t!(
                                "cmd_misc_url_unknown",
                                service = service.unwrap_or_default(),
                                known = known.join(", ")
                            )
                        );
                        std::process::exit(3);
                    }
                    Err(atlas_tui::explain::ExplainError::Config(e)) => anyhow::bail!(e),
                }
                Ok(())
            }
            Self::Check { dir, json } => check(&dir, json),
        }
    }
}

/// `atlas config check`: every problem at once; exit 1 when there is one.
fn check(dir: &str, json: bool) -> Result<()> {
    let root = PathBuf::from(expand_tilde(dir));
    let (config, errors) = atlas_config::load_checked(&root)?;
    if json {
        let warnings: Vec<String> = atlas_config::warnings(&config)
            .iter()
            .map(|w| w.render())
            .collect();
        let errors: Vec<_> = errors
            .iter()
            .map(|e| {
                serde_json::json!({"file": e.file, "path": e.path, "code": e.code,
                                "args": e.args, "message": e.message})
            })
            .collect();
        let ok = errors.is_empty();
        println!(
            "{}",
            serde_json::json!({"ok": ok, "errors": errors, "warnings": warnings})
        );
        if !ok {
            std::process::exit(1);
        }
        return Ok(());
    }
    if errors.is_empty() {
        for w in atlas_config::warnings(&config) {
            eprintln!("{} {}", atlas_i18n::chrome::warning(), w.render());
        }
        let valid = t!(
            "cmd_misc_config_valid",
            path = atlas_look::tilde(&root.join("atlas.yaml"))
        );
        println!("{}", Out::stdout().said(Mark::Done, &valid));
        if config.port_offset > 0 {
            let mut ports: Vec<_> = config
                .services
                .iter()
                .filter_map(|(n, s)| Some((n, s.port?)))
                .collect();
            ports.sort();
            let offset = t!(
                "cmd_misc_config_ports",
                offset = u64::from(config.port_offset)
            );
            println!("    {}", Out::stdout().dim(&offset));
            for (name, port) in ports {
                println!("    {name}: {port}");
            }
        }
        return Ok(());
    }
    eprintln!("{}", atlas_config::render_errors(&errors, "atlas.yaml"));
    std::process::exit(1);
}
