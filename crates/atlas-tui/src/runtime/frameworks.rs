//! Servers that ignore `PORT` (#872): Vite, Astro, Angular, Expo, React Native, Wrangler and friends start on their
//! own default port, so a `port: auto` service would listen somewhere the route and the health probe never look.
//! For those, the command gets the leased port (and the loopback host) as flags, the way portless does
//! (`packages/portless/src/frameworks.ts`).
//!
//! Only plain commands are rewritten: one program and its arguments, optionally behind a package runner. A compound
//! command (`&&`, `|`, `;`, redirections, a subshell), or one that already passes a port, is left as written; it can
//! pass `--port ${self.port}` itself.

use std::path::Path;

/// One framework: the binary, the subcommands that serve (empty: any first argument but the ones in `never`), and
/// the flags to add.
struct Framework {
    bin: &'static str,
    serve: &'static [&'static str],
    never: &'static [&'static str],
    flags: fn(u16) -> Vec<String>,
}

fn port_host_strict(p: u16) -> Vec<String> {
    vec![
        "--port".into(),
        p.to_string(),
        "--strictPort".into(),
        "--host".into(),
        "127.0.0.1".into(),
    ]
}
fn port_host(p: u16) -> Vec<String> {
    vec![
        "--port".into(),
        p.to_string(),
        "--host".into(),
        "127.0.0.1".into(),
    ]
}
fn port_only(p: u16) -> Vec<String> {
    vec!["--port".into(), p.to_string()]
}
fn port_ip(p: u16) -> Vec<String> {
    vec![
        "--port".into(),
        p.to_string(),
        "--ip".into(),
        "127.0.0.1".into(),
    ]
}

const FRAMEWORKS: &[Framework] = &[
    // `vite`, `vite dev`, `vite serve`, `vite preview`, `vite <root>`; never `vite build` / `vite optimize`.
    Framework {
        bin: "vite",
        serve: &[],
        never: &["build", "optimize"],
        flags: port_host_strict,
    },
    Framework {
        bin: "vitepress",
        serve: &["dev", "preview"],
        never: &[],
        flags: port_host_strict,
    },
    Framework {
        bin: "react-router",
        serve: &["dev"],
        never: &[],
        flags: port_host_strict,
    },
    Framework {
        bin: "astro",
        serve: &["dev", "preview"],
        never: &[],
        flags: port_host,
    },
    Framework {
        bin: "rsbuild",
        serve: &["dev", "preview"],
        never: &[],
        flags: port_host,
    },
    Framework {
        bin: "ng",
        serve: &["serve", "s", "dev"],
        never: &[],
        flags: port_host,
    },
    Framework {
        bin: "expo",
        serve: &["start"],
        never: &[],
        flags: port_only,
    },
    Framework {
        bin: "react-native",
        serve: &["start"],
        never: &[],
        flags: port_only,
    },
    Framework {
        bin: "wrangler",
        serve: &["dev"],
        never: &[],
        flags: port_ip,
    },
];

/// Runners that put a binary or a package script in front: `npx vite`, `bunx astro dev`, `pnpm exec ng serve`.
const EXEC: &[&[&str]] = &[
    &["npx"],
    &["bunx"],
    &["pnpx"],
    &["pnpm", "exec"],
    &["pnpm", "dlx"],
    &["yarn", "exec"],
];

/// Characters that make a command more than one plain program call.
const COMPOUND: &[&str] = &["&&", "||", "|", ";", ">", "<", "$(", "`", "\n", "#"];

/// `command` with the port flags its framework needs, or `command` itself when it has no known framework, is not a
/// plain call, or already names a port or host. `dir` is where it runs (for `npm run <script>`, read from its
/// `package.json`).
pub fn adapt(command: &str, port: u16, dir: &Path) -> String {
    if COMPOUND.iter().any(|c| command.contains(c)) {
        return command.to_string();
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    let Some((target, script_runner)) = target_of(&words, dir) else {
        return command.to_string();
    };
    let Some(fw) = framework_of(&target) else {
        return command.to_string();
    };
    let given = |w: &str| {
        matches!(w, "--port" | "-p" | "--host" | "--ip")
            || w.starts_with("--port=")
            || w.starts_with("--host=")
    };
    if words
        .iter()
        .copied()
        .chain(target.iter().map(String::as_str))
        .any(given)
    {
        return command.to_string();
    }
    let flags = (fw.flags)(port).join(" ");
    // `npm run dev` hands extra arguments to the script only after `--`; bun, pnpm and yarn pass them through.
    if script_runner == Some("npm") {
        format!("{command} -- {flags}")
    } else {
        format!("{command} {flags}")
    }
}

/// The words of the program that actually serves, and which package manager ran it as a script (`npm run dev`).
fn target_of(words: &[&str], dir: &Path) -> Option<(Vec<String>, Option<&'static str>)> {
    let first = *words.first()?;
    if first.contains('=') {
        return None; // `FOO=1 vite`: an environment prefix, leave it alone
    }
    for exec in EXEC {
        if words.len() > exec.len() && words[..exec.len()] == **exec {
            return Some((
                words[exec.len()..].iter().map(|s| s.to_string()).collect(),
                None,
            ));
        }
    }
    let script = match words {
        ["npm", "run" | "run-script", s, ..] => Some(("npm", *s)),
        ["npm", "start", ..] => Some(("npm", "start")),
        ["bun" | "pnpm" | "yarn", "run", s, ..] => Some(("bun", *s)),
        ["pnpm" | "yarn", s, ..]
            if !s.starts_with('-') && !matches!(*s, "install" | "add" | "exec" | "dlx") =>
        {
            Some(("bun", *s))
        }
        _ => None,
    };
    if let Some((runner, name)) = script {
        // Only the script's own extra words follow; anything after the script name already went to it.
        if words.len() > script_len(words) {
            return None;
        }
        let pkg = std::fs::read_to_string(dir.join("package.json")).ok()?;
        let v: serde_json::Value = serde_json::from_str(&pkg).ok()?;
        let body = v["scripts"][name].as_str()?;
        if COMPOUND.iter().any(|c| body.contains(c)) {
            return None;
        }
        let words: Vec<String> = body.split_whitespace().map(str::to_string).collect();
        let runner = if runner == "npm" {
            Some("npm")
        } else {
            Some("other")
        };
        return Some((words, runner));
    }
    Some((words.iter().map(|s| s.to_string()).collect(), None))
}

/// How many words `npm run dev` / `pnpm dev` / `npm start` take.
fn script_len(words: &[&str]) -> usize {
    match words {
        ["npm", "start", ..] => 2,
        ["pnpm" | "yarn", s, ..] if *s != "run" => 2,
        _ => 3,
    }
}

fn framework_of(target: &[String]) -> Option<&'static Framework> {
    let bin = target.first()?;
    let bin = bin.rsplit('/').next().unwrap_or(bin);
    let fw = FRAMEWORKS.iter().find(|f| f.bin == bin)?;
    let sub = target
        .get(1)
        .map(String::as_str)
        .filter(|s| !s.starts_with('-'));
    let serves = if fw.serve.is_empty() {
        sub.is_none_or(|s| !fw.never.contains(&s))
    } else {
        sub.is_some_and(|s| fw.serve.contains(&s))
    };
    serves.then_some(fw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapt_in(command: &str, scripts: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            format!("{{\"scripts\": {scripts}}}"),
        )
        .unwrap();
        adapt(command, 20005, dir.path())
    }

    #[test]
    fn each_framework_gets_its_flags_and_only_on_a_serving_subcommand() {
        let none = std::path::Path::new("/nonexistent");
        for (cmd, want) in [
            ("vite", "vite --port 20005 --strictPort --host 127.0.0.1"),
            (
                "vite dev",
                "vite dev --port 20005 --strictPort --host 127.0.0.1",
            ),
            (
                "vite ./site",
                "vite ./site --port 20005 --strictPort --host 127.0.0.1",
            ),
            ("vite build", "vite build"),
            ("astro dev", "astro dev --port 20005 --host 127.0.0.1"),
            ("astro build", "astro build"),
            ("ng serve", "ng serve --port 20005 --host 127.0.0.1"),
            ("expo start", "expo start --port 20005"),
            ("wrangler dev", "wrangler dev --port 20005 --ip 127.0.0.1"),
            ("wrangler deploy", "wrangler deploy"),
            (
                "npx vite",
                "npx vite --port 20005 --strictPort --host 127.0.0.1",
            ),
            (
                "pnpm exec astro dev",
                "pnpm exec astro dev --port 20005 --host 127.0.0.1",
            ),
            (
                "./node_modules/.bin/vite",
                "./node_modules/.bin/vite --port 20005 --strictPort --host 127.0.0.1",
            ),
            ("next dev", "next dev"),
            ("bun run server.ts", "bun run server.ts"),
        ] {
            assert_eq!(adapt(cmd, 20005, none), want, "{cmd}");
        }
    }

    #[test]
    fn a_port_or_host_already_given_or_a_compound_command_is_left_as_written() {
        let none = std::path::Path::new("/nonexistent");
        for cmd in [
            "vite --port 3000",
            "vite --port=3000",
            "vite --host 0.0.0.0",
            "astro dev -p 4321",
            "cd web && vite",
            "vite | tee log",
            "FOO=1 vite",
            "vite # local",
        ] {
            assert_eq!(adapt(cmd, 20005, none), cmd);
        }
    }

    #[test]
    fn a_package_script_is_read_and_npm_gets_the_double_dash() {
        let s = r#"{"dev": "vite", "start": "astro dev", "both": "vite && tsc -w", "api": "node server.js"}"#;
        assert_eq!(
            adapt_in("npm run dev", s),
            "npm run dev -- --port 20005 --strictPort --host 127.0.0.1"
        );
        assert_eq!(
            adapt_in("npm start", s),
            "npm start -- --port 20005 --host 127.0.0.1"
        );
        assert_eq!(
            adapt_in("bun run dev", s),
            "bun run dev --port 20005 --strictPort --host 127.0.0.1"
        );
        assert_eq!(
            adapt_in("pnpm dev", s),
            "pnpm dev --port 20005 --strictPort --host 127.0.0.1"
        );
        assert_eq!(
            adapt_in("yarn dev", s),
            "yarn dev --port 20005 --strictPort --host 127.0.0.1"
        );
        assert_eq!(
            adapt_in("npm run both", s),
            "npm run both",
            "a compound script is left alone"
        );
        assert_eq!(adapt_in("npm run api", s), "npm run api", "no framework");
        assert_eq!(
            adapt_in("npm run nope", s),
            "npm run nope",
            "unknown script"
        );
        assert_eq!(
            adapt_in("npm run dev --silent", s),
            "npm run dev --silent",
            "extra words already go to the script"
        );
    }
}
