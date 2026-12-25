/// Where the site serves the JSON Schema of `atlas.yaml` (`site/public/schema/atlas.json`, kept equal to
/// `atlas_tui::config::json_schema()` by a test). Every file `atlas init` writes starts with it, so editors and agents get
/// autocomplete and validation without running anything.
pub const SCHEMA_URL: &str = "https://atlas.codeatlas.com.br/schema/atlas.json";

/// The first line of a generated `atlas.yaml`: the YAML language server (and the VS Code YAML extension) reads it.
pub const SCHEMA_HEADER: &str =
    "# yaml-language-server: $schema=https://atlas.codeatlas.com.br/schema/atlas.json\n";

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDetection {
    pub language: String,
    pub framework: Option<String>,
    pub package_manager: Option<String>,
    pub scripts: HashMap<String, String>,
    pub services: Vec<DetectedService>,
    pub deploy_strategy: Option<String>,
    pub monorepo: bool,
    /// The service whose hostname is the project's own (`shop.localhost`): the frontend app of a monorepo (#879).
    #[serde(default)]
    pub primary: Option<String>,
    /// A compose file at the root, offered (commented out) as `infra.compose_file`.
    #[serde(default)]
    pub compose_file: Option<String>,
    /// The compose file a workspace package brings up as its dev script: written as `infra.compose_file`.
    #[serde(default)]
    pub infra_compose: Option<String>,
}

/// The names a compose file is looked for under, in order.
pub(super) const COMPOSE_NAMES: [&str; 4] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
];

impl Default for ProjectDetection {
    fn default() -> Self {
        Self {
            language: "unknown".into(),
            framework: None,
            package_manager: None,
            scripts: HashMap::new(),
            services: Vec::new(),
            deploy_strategy: None,
            monorepo: false,
            primary: None,
            compose_file: None,
            infra_compose: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedService {
    pub name: String,
    pub command: String,
    /// A port the command names (`vite --port 5173`); `None` is written `port: auto`.
    pub port: Option<u16>,
    /// The folder it runs in, relative to the root (`apps/web`); `None` for the root.
    #[serde(default)]
    pub dir: Option<String>,
    /// Peer wiring found in its `.env.example` (`VITE_API_URL: ${api.url}`).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Why it was picked, for `atlas init --json` (`apps/web/package.json script dev (vite)`).
    #[serde(default)]
    pub reason: String,
}

pub fn detect_project(path: &Path) -> ProjectDetection {
    let mut detection = ProjectDetection::default();
    // Services of workspace packages that serve pages (#879), for the primary.
    let mut frontends: Vec<String> = Vec::new();

    // Rust project
    if path.join("Cargo.toml").exists() {
        detection.language = "rust".into();
        detection.package_manager = Some("cargo".into());
        if let Ok(content) = std::fs::read_to_string(path.join("Cargo.toml")) {
            if content.contains("[workspace]") {
                detection.monorepo = true;
            }
            if content.contains("axum") {
                detection.framework = Some("axum".into());
            } else if content.contains("actix") {
                detection.framework = Some("actix".into());
            }
        }
    }

    // Node/TypeScript project
    if path.join("package.json").exists() {
        detection.language = "typescript".into();

        if path.join("bun.lock").exists() || path.join("bun.lockb").exists() {
            detection.package_manager = Some("bun".into());
        } else if path.join("pnpm-lock.yaml").exists() {
            detection.package_manager = Some("pnpm".into());
        } else if path.join("yarn.lock").exists() {
            detection.package_manager = Some("yarn".into());
        } else {
            detection.package_manager = Some("npm".into());
        }

        if let Ok(content) = std::fs::read_to_string(path.join("package.json"))
            && let Ok(pkg) = serde_json::from_str::<serde_json::Value>(&content)
        {
            detection.framework = js_framework(&pkg).map(str::to_string);

            if let Some(scripts) = pkg.get("scripts").and_then(|s| s.as_object()) {
                for (name, cmd) in scripts {
                    if let Some(c) = cmd.as_str() {
                        detection.scripts.insert(name.clone(), c.to_string());
                    }
                }
            }
        }

        // Detect services from scripts
        // `scripts` is a HashMap: sort, or the same folder gets another service order (and `4010 + index` ports)
        // on every launch.
        let mut scripts: Vec<(String, String)> = detection
            .scripts
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        scripts.sort();
        let packages = super::workspaces::packages(path);
        if packages.is_empty() {
            for (name, cmd) in &scripts {
                if name == "dev"
                    || name.starts_with("dev:")
                    || name == "start"
                    || name.starts_with("start:")
                    || name.contains("serve")
                {
                    detection.services.push(DetectedService {
                        name: name.clone(),
                        command: cmd.clone(),
                        port: extract_port(cmd),
                        dir: None,
                        env: BTreeMap::new(),
                        reason: format!("package.json script {name}"),
                    });
                }
            }
        } else {
            // A workspace: one service per package that runs, from its own folder. The root's own `dev` (usually
            // `turbo dev`, everything at once) would start them all again under one name.
            detection.monorepo = true;
            let pm = detection
                .package_manager
                .clone()
                .unwrap_or_else(|| "npm".into());
            let packages = super::infra::split(path, packages, &mut detection);
            frontends = workspace_services(&pm, &packages, &mut detection);
        }
    }

    detect_cargo_service(path, &mut detection);
    detection.compose_file = COMPOSE_NAMES
        .into_iter()
        .find(|f| path.join(f).is_file())
        .map(str::to_string);

    // Python project
    if path.join("pyproject.toml").exists() || path.join("requirements.txt").exists() {
        if detection.language == "unknown" {
            detection.language = "python".into();
        }
        if path.join("uv.lock").exists() {
            detection.package_manager = Some("uv".into());
        } else if path.join("poetry.lock").exists() {
            detection.package_manager = Some("poetry".into());
        } else if path.join("Pipfile.lock").exists() {
            detection.package_manager = Some("pipenv".into());
        } else {
            detection.package_manager = Some("pip".into());
        }
        if let Ok(content) = std::fs::read_to_string(path.join("pyproject.toml")) {
            detection.framework = if content.contains("fastapi") {
                Some("fastapi".into())
            } else if content.contains("django") {
                Some("django".into())
            } else if content.contains("flask") {
                Some("flask".into())
            } else {
                None
            };
        }
    }
    detect_python_service(path, &mut detection);

    // Go project
    if path.join("go.mod").exists() {
        if detection.language == "unknown" {
            detection.language = "go".into();
        }
        detection.package_manager = Some("go".into());
        if let Ok(content) = std::fs::read_to_string(path.join("go.mod")) {
            detection.framework = if content.contains("github.com/gin-gonic/gin") {
                Some("gin".into())
            } else if content.contains("github.com/gofiber/fiber") {
                Some("fiber".into())
            } else if content.contains("github.com/labstack/echo") {
                Some("echo".into())
            } else {
                None
            };
        }
        detect_go_service(path, &mut detection);
    }
    go_work_services(path, &mut detection);
    if detection.services.iter().any(|s| s.dir.is_some()) {
        wire_workspace(path, &frontends, &mut detection);
    }
    super::infra::add_services(path, &mut detection);

    // Monorepo detection
    if path.join("turbo.json").exists()
        || path.join("pnpm-workspace.yaml").exists()
        || path.join("lerna.json").exists()
        || path.join("nx.json").exists()
    {
        detection.monorepo = true;
    }

    // Deploy strategy detection
    detection.deploy_strategy =
        if path.join("Dockerfile").exists() || path.join("docker-compose.yml").exists() {
            Some("docker".into())
        } else if path.join("fly.toml").exists() {
            Some("fly".into())
        } else if path.join("vercel.json").exists() {
            Some("vercel".into())
        } else if path.join("netlify.toml").exists() {
            Some("netlify".into())
        } else if path.join("render.yaml").exists() {
            Some("render".into())
        } else {
            None
        };

    detection
}

/// The web framework a `package.json` depends on, most specific first.
pub(crate) fn js_framework(pkg: &serde_json::Value) -> Option<&'static str> {
    let has = |name: &str| {
        ["dependencies", "devDependencies"]
            .iter()
            .any(|k| pkg[k].as_object().is_some_and(|d| d.contains_key(name)))
    };
    [
        ("next", "nextjs"),
        ("astro", "astro"),
        ("elysia", "elysia"),
        ("@tanstack/start", "tanstack-start"),
        ("nuxt", "nuxt"),
        ("svelte", "sveltekit"),
        ("@sveltejs/kit", "sveltekit"),
        ("vue", "vue"),
        ("react", "react"),
        ("hono", "hono"),
        ("express", "express"),
    ]
    .into_iter()
    .find_map(|(dep, fw)| has(dep).then_some(fw))
}

/// Frameworks that serve pages: the app among them becomes the project's primary (its own hostname).
const FRONTENDS: &[&str] = &[
    "nextjs",
    "astro",
    "tanstack-start",
    "nuxt",
    "sveltekit",
    "vue",
    "react",
];
/// Folder or package names a frontend app usually has, in the order they win.
const APP_NAMES: &[&str] = &["web", "app", "site", "frontend", "www", "client"];
/// Prefixes frameworks put on variables they expose to the browser (`VITE_API_URL` is `API_URL`).
const PUBLIC_PREFIXES: &[&str] = &[
    "VITE_",
    "NEXT_PUBLIC_",
    "NUXT_PUBLIC_",
    "PUBLIC_",
    "EXPO_PUBLIC_",
    "REACT_APP_",
];

/// One service per workspace package (`port: auto` unless its script names one). Returns the ones that serve pages,
/// for [`wire_workspace`].
fn workspace_services(
    pm: &str,
    packages: &[super::workspaces::Package],
    detection: &mut ProjectDetection,
) -> Vec<String> {
    let mut taken: Vec<String> = Vec::new();
    let mut frontends = Vec::new();
    for p in packages {
        // Two packages with one name (`@a/web`, `@b/web`) get their folder's path as the name instead.
        let mut name = service_key(&p.name, &p.dir.replace('/', "-"));
        if taken.contains(&name) {
            name = service_key(&p.dir.replace('/', "-"), "app");
        }
        taken.push(name.clone());
        if p.framework
            .as_deref()
            .is_some_and(|f| FRONTENDS.contains(&f))
        {
            frontends.push(name.clone());
        }
        let fw = p
            .framework
            .as_deref()
            .map_or(String::new(), |f| format!(" ({f})"));
        detection.services.push(DetectedService {
            name,
            command: format!("{pm} run {}", p.script),
            port: extract_port(&p.command),
            dir: Some(p.dir.clone()),
            env: BTreeMap::new(),
            reason: format!("{}/package.json script {}{fw}", p.dir, p.script),
        });
    }
    frontends
}

/// For a monorepo, once every service is known (JS packages and `go.work` modules): the frontend app as primary, and
/// the peers each service's `.env.example` points at as `${service.url}`.
fn wire_workspace(root: &Path, frontends: &[String], detection: &mut ProjectDetection) {
    let primary = APP_NAMES
        .iter()
        .find(|n| frontends.iter().any(|f| f == *n))
        .map(|n| (*n).to_string())
        .or_else(|| frontends.first().cloned());
    super::infra::fixed_ports(root, frontends, primary.as_deref(), detection);
    if detection.services.len() > 1 {
        detection.primary = primary;
    }
    let peers: Vec<(String, Option<u16>)> = detection
        .services
        .iter()
        .map(|s| (s.name.clone(), s.port))
        .collect();
    for svc in &mut detection.services {
        let Some(dir) = &svc.dir else { continue };
        for (key, value) in super::infra::env_example(&root.join(dir)) {
            if let Some(peer) = wired_peer(&key, &value, &svc.name, &peers) {
                svc.env.insert(key, format!("${{{peer}.url}}"));
            }
        }
    }
}

/// The peer a `.env.example` line points at: a value on a peer's fixed port (`http://localhost:3001`), or a key named
/// after it (`API_URL`, `VITE_API_ORIGIN` for a service `api`).
fn wired_peer(
    key: &str,
    value: &str,
    own: &str,
    peers: &[(String, Option<u16>)],
) -> Option<String> {
    let by_port = peers.iter().find(|(name, port)| {
        name != own
            && port.is_some_and(|p| {
                value.contains(&format!("localhost:{p}"))
                    || value.contains(&format!("127.0.0.1:{p}"))
            })
    });
    if let Some((name, _)) = by_port {
        return Some(name.clone());
    }
    let bare = PUBLIC_PREFIXES
        .iter()
        .find_map(|p| key.strip_prefix(p))
        .unwrap_or(key);
    peers
        .iter()
        .find(|(name, _)| {
            let upper = name.to_ascii_uppercase().replace('-', "_");
            name != own && (bare == format!("{upper}_URL") || bare == format!("{upper}_ORIGIN"))
        })
        .map(|(name, _)| name.clone())
}

/// `name = "value"` on one line (TOML basic string); `None` for anything fancier.
fn quoted_value(line: &str, key: &str) -> Option<String> {
    let rest = line
        .trim()
        .strip_prefix(key)?
        .trim_start()
        .strip_prefix('=')?;
    let v = rest.trim().strip_prefix('"')?;
    Some(v[..v.find('"')?].to_owned())
}

/// A service key that is safe as a YAML mapping key (`my-app`, `api_2`); anything else falls back to `fallback`.
fn service_key(raw: &str, fallback: &str) -> String {
    let ok = !raw.is_empty()
        && raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        raw.to_owned()
    } else {
        fallback.to_owned()
    }
}

/// The one binary `cargo run` would build, when the answer is unambiguous: a `[package]` (not a virtual workspace)
/// with exactly one bin (`[[bin]]`, `src/bin/*`, or `src/main.rs`). Anything else gets no service.
fn detect_cargo_service(path: &Path, detection: &mut ProjectDetection) {
    let Ok(content) = std::fs::read_to_string(path.join("Cargo.toml")) else {
        return;
    };
    let (mut section, mut package_name) = (String::new(), None);
    let mut bins: Vec<String> = Vec::new();
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            section = t.to_owned();
            if t == "[[bin]]" {
                bins.push(String::new());
            }
        } else if section == "[package]" && package_name.is_none() {
            package_name = quoted_value(t, "name");
        } else if section == "[[bin]]"
            && let Some(n) = quoted_value(t, "name")
            && let Some(last) = bins.last_mut()
        {
            *last = n;
        }
    }
    // A virtual workspace has no `[package]`: `cargo run` has nothing to run there.
    let Some(package_name) = package_name else {
        return;
    };
    // A `[[bin]]` without a name is not understood: skip rather than guess.
    if bins.iter().any(String::is_empty) {
        return;
    }
    if path.join("src/main.rs").is_file() && !bins.contains(&package_name) {
        bins.push(package_name);
    }
    if let Ok(dir) = std::fs::read_dir(path.join("src/bin")) {
        for e in dir.flatten() {
            let p = e.path();
            let is_bin = (p.is_file() && p.extension().is_some_and(|x| x == "rs"))
                || (p.is_dir() && p.join("main.rs").is_file());
            if is_bin
                && let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().into_owned())
                && !bins.contains(&stem)
            {
                bins.push(stem);
            }
        }
    }
    if let [name] = bins.as_slice() {
        detection.services.push(DetectedService {
            name: service_key(name, "app"),
            command: "cargo run".into(),
            port: None,
            dir: None,
            env: BTreeMap::new(),
            reason: "Cargo.toml: one binary".into(),
        });
    }
}

/// `go run .` when the module root holds a `package main` (a non-test `.go` file declaring it). A `cmd/*` layout or a
/// library root gets no service: which program to run is the user's call.
fn detect_go_service(path: &Path, detection: &mut ProjectDetection) {
    if let Some(module) = go_main(path) {
        detection.services.push(DetectedService {
            name: service_key(&module, "app"),
            command: "go run .".into(),
            port: None,
            dir: None,
            env: BTreeMap::new(),
            reason: "go.mod: package main at the root".into(),
        });
    }
}

/// The last segment of the module's path when `path` holds a `package main`; `None` for a library.
fn go_main(path: &Path) -> Option<String> {
    let has_main = std::fs::read_dir(path).ok()?.flatten().any(|e| {
        let p = e.path();
        p.is_file()
            && p.extension().is_some_and(|x| x == "go")
            && !p
                .file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with("_test.go"))
            && std::fs::read_to_string(&p)
                .is_ok_and(|s| s.lines().any(|l| l.trim() == "package main"))
    });
    if !has_main {
        return None;
    }
    Some(
        std::fs::read_to_string(path.join("go.mod"))
            .ok()
            .and_then(|s| {
                s.lines().find_map(|l| {
                    l.trim()
                        .strip_prefix("module ")
                        .map(|m| m.trim().to_owned())
                })
            })
            .and_then(|m| m.rsplit('/').next().map(str::to_owned))
            .unwrap_or_default(),
    )
}

/// The module folders a `go.work` uses: `use ./apps/api` and `use ( ./a ./b )`, relative, with `/`.
fn go_work_uses(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut block = false;
    for line in text.lines() {
        let t = line.split("//").next().unwrap_or_default().trim();
        if block {
            if t == ")" {
                block = false;
            } else if !t.is_empty() {
                out.push(t.to_string());
            }
        } else if let Some(rest) = t.strip_prefix("use") {
            let rest = rest.trim();
            if rest == "(" {
                block = true;
            } else if !rest.is_empty() {
                out.push(rest.to_string());
            }
        }
    }
    out.into_iter()
        .map(|d| {
            d.trim_matches('"')
                .trim_start_matches("./")
                .trim_end_matches('/')
                .replace('\\', "/")
        })
        .filter(|d| !d.is_empty() && d != "." && !d.starts_with(".."))
        .collect()
}

/// One `go run .` service per `go.work` module with a `package main`, run from its folder (#879).
fn go_work_services(root: &Path, detection: &mut ProjectDetection) {
    let Ok(text) = std::fs::read_to_string(root.join("go.work")) else {
        return;
    };
    for dir in go_work_uses(&text) {
        if let Some(module) = go_main(&root.join(&dir)) {
            let fallback = dir.replace('/', "-");
            detection.services.push(DetectedService {
                name: service_key(&module, &fallback),
                command: "go run .".into(),
                port: None,
                dir: Some(dir.clone()),
                env: BTreeMap::new(),
                reason: format!("go.work use {dir}: package main"),
            });
            detection.monorepo = true;
        }
    }
}

/// The interpreter command: Windows installs `python` (and the `py` launcher), while macOS and Debian/Ubuntu often
/// ship only `python3`.
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

/// The port both Python dev servers are told to listen on. They default to 8000 and ignore `$PORT`, so the command
/// names it and the service declares the same one for the health probe.
const PYTHON_PORT: u16 = 8000;

/// Python dev servers, only when the command is unambiguous: Django's `manage.py`, or FastAPI + uvicorn declared in
/// `pyproject.toml` with exactly one of `main.py`/`app.py`/`api.py` defining `app`.
fn detect_python_service(path: &Path, detection: &mut ProjectDetection) {
    if path.join("manage.py").is_file() {
        detection.services.push(DetectedService {
            name: "web".into(),
            command: format!("{PYTHON} manage.py runserver {PYTHON_PORT}"),
            port: Some(PYTHON_PORT),
            dir: None,
            env: BTreeMap::new(),
            reason: "manage.py: Django".into(),
        });
        return;
    }
    let Ok(pyproject) = std::fs::read_to_string(path.join("pyproject.toml")) else {
        return;
    };
    if !(pyproject.contains("fastapi") && pyproject.contains("uvicorn")) {
        return;
    }
    let defines_app = |m: &str| {
        std::fs::read_to_string(path.join(format!("{m}.py"))).is_ok_and(|s| {
            s.lines()
                .any(|l| l.starts_with("app =") || l.starts_with("app:"))
        })
    };
    let modules: Vec<&str> = ["main", "app", "api"]
        .into_iter()
        .filter(|m| defines_app(m))
        .collect();
    if let [module] = modules.as_slice() {
        let name = pyproject
            .lines()
            .scan(String::new(), |section, l| {
                if l.trim().starts_with('[') {
                    *section = l.trim().to_owned();
                }
                Some((section.clone(), l))
            })
            .find_map(|(s, l)| {
                (s == "[project]")
                    .then(|| quoted_value(l, "name"))
                    .flatten()
            })
            .unwrap_or_default();
        detection.services.push(DetectedService {
            name: service_key(&name, "api"),
            command: format!("{PYTHON} -m uvicorn {module}:app --reload --port {PYTHON_PORT}"),
            port: Some(PYTHON_PORT),
            dir: None,
            env: BTreeMap::new(),
            reason: format!("pyproject.toml: FastAPI + uvicorn, app in {module}.py"),
        });
    }
}

/// What was detected, for the UI: `Rust project (Cargo.toml, axum)`; `None` when nothing was recognised.
pub fn detection_label(root: &Path, d: &ProjectDetection) -> Option<String> {
    let (kind, manifest) = match d.language.as_str() {
        "rust" => ("Rust", "Cargo.toml"),
        "typescript" => ("Node", "package.json"),
        "go" => ("Go", "go.mod"),
        "python" => (
            "Python",
            ["pyproject.toml", "requirements.txt"]
                .into_iter()
                .find(|f| root.join(f).is_file())?,
        ),
        _ => return None,
    };
    Some(match &d.framework {
        Some(fw) => format!("{kind} project ({manifest}, {fw})"),
        None => format!("{kind} project ({manifest})"),
    })
}

/// The port a dev command announces: `--port N`, `-p N`, `--port=N`, `PORT=N` or `.listen(N)`.
pub fn extract_port(cmd: &str) -> Option<u16> {
    if let Some(i) = cmd.find(".listen(") {
        let digits: String = cmd[i + ".listen(".len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(port) = digits.parse::<u16>() {
            return Some(port);
        }
    }
    let parts: Vec<&str> = cmd.split_whitespace().collect();
    for (i, part) in parts.iter().enumerate() {
        if (*part == "--port" || *part == "-p")
            && i + 1 < parts.len()
            && let Ok(port) = parts[i + 1].parse::<u16>()
        {
            return Some(port);
        }
        // --port=3000
        if let Some(val) = part.strip_prefix("--port=")
            && let Ok(port) = val.parse::<u16>()
        {
            return Some(port);
        }
        // PORT=3000 in env prefix
        if let Some(val) = part.strip_prefix("PORT=")
            && let Ok(port) = val.parse::<u16>()
        {
            return Some(port);
        }
    }
    None
}

/// `s` as one YAML scalar: as is when a plain scalar would read back as exactly this string, else double-quoted.
/// Folder names, script names and commands come from the user's disk (`my: app`, `#todo`, `123`, `vite --host: x #y`);
/// written bare they broke the file or changed type.
fn yaml_scalar(s: &str) -> String {
    const WORDS: [&str; 10] = [
        "true", "false", "null", "yes", "no", "on", "off", "y", "n", "~",
    ];
    let first = s.chars().next();
    let plain = first.is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '/' | '_'))
        && s.trim() == s
        && !s.chars().any(|c| c.is_control())
        && !s.contains(": ")
        && !s.contains(" #")
        && !s.ends_with(':')
        && !WORDS.contains(&s.to_ascii_lowercase().as_str())
        // numbers, `1e3`, `0x1F`, `.inf`, `.nan` and dates read back as non-strings
        && s.parse::<f64>().is_err()
        && !s.starts_with("0x")
        && !s.starts_with("0o")
        && !s.to_ascii_lowercase().starts_with(".inf")
        && !s.to_ascii_lowercase().starts_with(".nan")
        && !(s.len() >= 8 && s.as_bytes()[..4].iter().all(u8::is_ascii_digit) && s.as_bytes()[4] == b'-');
    if plain {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `atlas.yaml` that `atlas init` writes for `root`, and what was detected there. The one place the file is
/// rendered: the CLI writes it, Atlas Desktop previews it before creating the project.
pub fn initial_config(root: &Path) -> (String, ProjectDetection) {
    let detection = detect_project(root);
    let name = root
        .canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .file_name()
        .map_or_else(
            || "my-project".to_string(),
            |n| n.to_string_lossy().into_owned(),
        );

    let mut yaml = format!("{SCHEMA_HEADER}name: {}\n", yaml_scalar(&name));
    if let Some(primary) = &detection.primary {
        yaml.push_str(&format!("primary: {}\n", yaml_scalar(primary)));
    }
    if let Some(compose) = &detection.infra_compose {
        yaml.push_str(&format!(
            "\ninfra:\n  compose_file: {}\n",
            yaml_scalar(compose)
        ));
    } else if let Some(compose) = &detection.compose_file {
        // Commented out: a compose file is often for deployment, and starting containers is the user's call.
        yaml.push_str(&format!(
            "\n# Uncomment to have atlas dev start these containers first:\n# infra:\n#   compose_file: {}\n",
            yaml_scalar(compose)
        ));
    }
    yaml.push_str("\nservices:\n");
    if detection.services.is_empty() {
        yaml.push_str("  # app:\n");
        yaml.push_str("  #   command: npm run dev\n");
        yaml.push_str("  #   port: auto\n");
    } else {
        for svc in &detection.services {
            yaml.push_str(&format!("  {}:\n", yaml_scalar(&svc.name)));
            if let Some(dir) = &svc.dir {
                yaml.push_str(&format!("    dir: {}\n", yaml_scalar(dir)));
            }
            // Infra has no command: compose runs it and atlas waits on the port.
            if !svc.command.is_empty() {
                yaml.push_str(&format!("    command: {}\n", yaml_scalar(&svc.command)));
            }
            // A port the command names is the one it listens on; otherwise Atlas leases one (`port: auto`) and hands
            // it over as `PORT` or as flags.
            match svc.port {
                Some(p) => yaml.push_str(&format!("    port: {p}\n")),
                None => yaml.push_str("    port: auto\n"),
            }
            if !svc.env.is_empty() {
                yaml.push_str("    env:\n");
                for (k, v) in &svc.env {
                    yaml.push_str(&format!("      {}: {}\n", yaml_scalar(k), yaml_scalar(v)));
                }
            }
        }
    }
    (yaml, detection)
}

#[cfg(test)]
mod tests {
    use super::*;

    // #879: what `atlas init` writes for real monorepo layouts, byte for byte (`testdata/init/<case>/`, golden
    // `testdata/init/<case>.yaml`; `UPDATE_FIXTURES=1` rewrites them). One service per runnable package from its own
    // folder, `port: auto` unless a script names one, the frontend app as primary, peers from `.env.example` as
    // `${service.url}`, `go.work` modules with a `package main`, a compose file offered commented out; a package that only
    // brings up compose is the `infra`, and the ports the env examples name are fixed.
    #[test]
    fn monorepo_fixtures_give_their_golden_atlas_yaml() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/init");
        let mut cases: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        cases.sort();
        assert_eq!(cases.len(), 4, "{cases:?}");
        for case in cases {
            let (yaml, _) = initial_config(&case);
            let golden = case.with_extension("yaml");
            if std::env::var_os("UPDATE_FIXTURES").is_some() {
                std::fs::write(&golden, &yaml).unwrap();
            }
            let want = std::fs::read_to_string(&golden)
                .unwrap_or_else(|_| panic!("{}: run with UPDATE_FIXTURES=1", golden.display()));
            assert_eq!(yaml, want, "{}", case.display());
        }
    }

    // Incident (#65): the desktop could only add a folder that already had an atlas.yaml. Its "set up this folder"
    // flow previews exactly what `atlas init` will write, so both must come from this one function.
    #[test]
    fn initial_config_of_an_unknown_folder_is_named_after_the_folder_with_only_commented_hints() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("my-api");
        std::fs::create_dir_all(&dir).unwrap();
        let (yaml, d) = initial_config(&dir);
        assert_eq!(d.language, "unknown");
        assert!(
            yaml.starts_with(&format!("{SCHEMA_HEADER}name: my-api\n\nservices:\n")),
            "{yaml}"
        );
        // No service line is active: every line after `services:` is a comment.
        let active: Vec<&str> = yaml
            .lines()
            .skip(4)
            .filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty())
            .collect();
        assert!(active.is_empty(), "{active:?}");
    }

    #[test]
    fn initial_config_lists_every_detected_service_with_a_command_and_a_port() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(
            t.path().join("package.json"),
            r#"{"name":"x","scripts":{"dev":"vite --port 5173"}}"#,
        )
        .unwrap();
        let (yaml, d) = initial_config(t.path());
        assert!(!d.services.is_empty(), "{d:?}");
        for svc in &d.services {
            assert!(yaml.contains(&format!("  {}:\n", svc.name)), "{yaml}");
            assert!(
                yaml.contains(&format!("    command: {}\n", svc.command)),
                "{yaml}"
            );
        }
        assert_eq!(
            yaml.matches("    port: ").count(),
            d.services.len(),
            "{yaml}"
        );
    }

    // Ordinary names and commands stay readable: the desktop previews this file before "Save as atlas.yaml".
    #[test]
    fn yaml_scalar_leaves_ordinary_values_plain() {
        for s in [
            "my-app",
            "api_2",
            "web",
            "dev:watch",
            "vite --port 5173",
            "cargo run",
            "./run.sh --x",
            "ünï-项目",
            "emoji-🚀",
            "v1.2.3",
            "a-b",
            "node server.js && echo hi",
            "key=value",
            "PORT=3000 node x.js",
        ] {
            assert_eq!(yaml_scalar(s), s);
        }
    }

    // Incident class: a folder or script that is special in YAML broke or retyped the generated file.
    #[test]
    fn yaml_scalar_quotes_what_a_plain_scalar_would_misread() {
        for (raw, quoted) in [
            ("my: app", r#""my: app""#),
            ("#todo", r##""#todo""##),
            ("app #1", r##""app #1""##),
            ("[draft]", r#""[draft]""#),
            ("{x}", r#""{x}""#),
            ("@scope/p", r#""@scope/p""#),
            ("*star", r#""*star""#),
            ("& co", r#""& co""#),
            ("!bang", r#""!bang""#),
            ("'q'", r#""'q'""#),
            ("- item", r#""- item""#),
            ("%dir", r#""%dir""#),
            ("> fold", r#""> fold""#),
            ("| lit", r#""| lit""#),
            ("trailing:", r#""trailing:""#),
            ("true", r#""true""#),
            ("Null", r#""Null""#),
            ("NO", r#""NO""#),
            ("~", r#""~""#),
            ("123", r#""123""#),
            ("1.5", r#""1.5""#),
            ("1e3", r#""1e3""#),
            ("0x1F", r#""0x1F""#),
            (".inf", r#"".inf""#),
            ("2024-01-31", r#""2024-01-31""#),
            (" lead", r#"" lead""#),
            ("trail ", r#""trail ""#),
            ("", r#""""#),
        ] {
            assert_eq!(yaml_scalar(raw), quoted, "{raw:?}");
        }
    }

    #[test]
    fn yaml_scalar_escapes_quotes_backslashes_and_control_characters() {
        // Mid-scalar quotes are literal in plain YAML; a leading quote must be escaped.
        assert_eq!(yaml_scalar(r#"say "hi""#), r#"say "hi""#);
        assert_eq!(yaml_scalar(r#""hi" there"#), r#""\"hi\" there""#);
        assert_eq!(yaml_scalar(r"a\b: c"), r#""a\\b: c""#);
        assert_eq!(yaml_scalar("two\nlines"), r#""two\nlines""#);
        assert_eq!(yaml_scalar("tab\there"), r#""tab\there""#);
        assert_eq!(yaml_scalar("bell\u{7}"), r#""bell\u0007""#);
    }

    #[test]
    fn extract_port_reads_flags_env_prefix_and_node_listen_calls() {
        assert_eq!(extract_port("vite --port 5173"), Some(5173));
        assert_eq!(extract_port("next dev -p 3001"), Some(3001));
        assert_eq!(extract_port("serve --port=8080"), Some(8080));
        assert_eq!(extract_port("PORT=4000 node x.js"), Some(4000));
        assert_eq!(
            extract_port(r#"node -e "require('http').createServer().listen(4123)""#),
            Some(4123)
        );
        assert_eq!(extract_port("node -e \"x.listen(port)\""), None);
        assert_eq!(extract_port("bun dev"), None);
    }

    fn fixture(files: &[(&str, &str)]) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        for (name, body) in files {
            let p = t.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        t
    }

    fn commands(d: &ProjectDetection) -> Vec<(&str, &str)> {
        d.services
            .iter()
            .map(|s| (s.name.as_str(), s.command.as_str()))
            .collect()
    }

    // Incident: a brand-new user opened a Rust/Go/Python folder and Atlas said "found nothing to run".
    #[test]
    fn a_cargo_package_with_one_bin_runs_with_cargo_run() {
        let t = fixture(&[
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
            ),
            ("src/main.rs", "fn main() {}\n"),
        ]);
        assert_eq!(commands(&detect_project(t.path())), [("app", "cargo run")]);
    }

    #[test]
    fn a_cargo_package_with_a_named_bin_runs_with_cargo_run() {
        let t = fixture(&[
            (
                "Cargo.toml",
                "[package]\nname = \"lib-name\"\n\n[[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\n",
            ),
            ("src/tool.rs", "fn main() {}\n"),
        ]);
        assert_eq!(commands(&detect_project(t.path())), [("tool", "cargo run")]);
    }

    #[test]
    fn cargo_folders_without_exactly_one_bin_get_no_service() {
        // Library only.
        let lib = fixture(&[
            ("Cargo.toml", "[package]\nname = \"l\"\n"),
            ("src/lib.rs", ""),
        ]);
        assert!(detect_project(lib.path()).services.is_empty());
        // Virtual workspace: `cargo run` would fail with no package.
        let ws = fixture(&[("Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\"]\n")]);
        assert!(detect_project(ws.path()).services.is_empty());
        // Two binaries: `cargo run` is ambiguous.
        let two = fixture(&[
            ("Cargo.toml", "[package]\nname = \"t\"\n"),
            ("src/main.rs", "fn main() {}\n"),
            ("src/bin/other.rs", "fn main() {}\n"),
        ]);
        assert!(detect_project(two.path()).services.is_empty());
        let two_decl = fixture(&[(
            "Cargo.toml",
            "[package]\nname = \"t\"\n[[bin]]\nname = \"a\"\npath = \"a.rs\"\n[[bin]]\nname = \"b\"\npath = \"b.rs\"\n",
        )]);
        assert!(detect_project(two_decl.path()).services.is_empty());
    }

    #[test]
    fn a_go_module_with_a_main_package_at_the_root_runs_with_go_run() {
        let t = fixture(&[
            ("go.mod", "module example.com/app\n\ngo 1.22\n"),
            ("main.go", "package main\n\nfunc main() {}\n"),
        ]);
        assert_eq!(commands(&detect_project(t.path())), [("app", "go run .")]);
    }

    #[test]
    fn go_modules_without_a_root_main_package_get_no_service() {
        // main lives under cmd/: which one to run is the user's call.
        let cmd = fixture(&[
            ("go.mod", "module example.com/app\n"),
            ("cmd/app/main.go", "package main\n"),
        ]);
        assert!(detect_project(cmd.path()).services.is_empty());
        // A library package at the root.
        let lib = fixture(&[
            ("go.mod", "module example.com/lib\n"),
            ("lib.go", "package lib\n"),
        ]);
        assert!(detect_project(lib.path()).services.is_empty());
        // A test file alone is not a program.
        let test_only = fixture(&[
            ("go.mod", "module example.com/lib\n"),
            ("x_test.go", "package main\n"),
        ]);
        assert!(detect_project(test_only.path()).services.is_empty());
    }

    /// Incident (PR #158 review): a detected Django/FastAPI service had `port: None`, so `initial_config` gave it
    /// `4010+i` and the health probe waited there while the server listened on 8000 (it ignores `$PORT`): the stack
    /// never turned healthy. The declared port and the one in the command must be the same, and the interpreter is
    /// the one the OS has (`python` on Windows, `python3` elsewhere).
    #[test]
    fn a_django_manage_py_runs_the_dev_server_on_its_declared_port() {
        let t = fixture(&[
            ("manage.py", "import django\n"),
            ("requirements.txt", "django\n"),
        ]);
        let d = detect_project(t.path());
        let py = if cfg!(windows) { "python" } else { "python3" };
        assert_eq!(
            commands(&d),
            [("web", format!("{py} manage.py runserver 8000").as_str())]
        );
        assert_eq!(d.services[0].port, Some(8000));
        // The yaml the user gets probes that same port, not 4010.
        let (yaml, _) = initial_config(t.path());
        assert!(yaml.contains("    port: 8000\n"), "{yaml}");
    }

    #[test]
    fn fastapi_with_one_obvious_app_module_runs_uvicorn_on_its_declared_port() {
        let t = fixture(&[
            (
                "pyproject.toml",
                "[project]\nname = \"api\"\ndependencies = [\"fastapi\", \"uvicorn\"]\n",
            ),
            ("main.py", "from fastapi import FastAPI\napp = FastAPI()\n"),
        ]);
        let d = detect_project(t.path());
        let py = if cfg!(windows) { "python" } else { "python3" };
        assert_eq!(
            commands(&d),
            [(
                "api",
                format!("{py} -m uvicorn main:app --reload --port 8000").as_str()
            )]
        );
        assert_eq!(d.services[0].port, Some(8000));
        assert_eq!(extract_port(&d.services[0].command), Some(8000));
    }

    #[test]
    fn fastapi_without_one_unambiguous_app_gets_no_service() {
        let deps = "[project]\nname = \"api\"\ndependencies = [\"fastapi\", \"uvicorn\"]\n";
        // No module with an `app` object.
        let none = fixture(&[("pyproject.toml", deps), ("main.py", "print('hi')\n")]);
        assert!(detect_project(none.path()).services.is_empty());
        // Two candidates.
        let two = fixture(&[
            ("pyproject.toml", deps),
            ("main.py", "app = FastAPI()\n"),
            ("app.py", "app = FastAPI()\n"),
        ]);
        assert!(detect_project(two.path()).services.is_empty());
        // fastapi without uvicorn: the server to run is not known.
        let no_server = fixture(&[
            (
                "pyproject.toml",
                "[project]\nname = \"api\"\ndependencies = [\"fastapi\"]\n",
            ),
            ("main.py", "app = FastAPI()\n"),
        ]);
        assert!(detect_project(no_server.path()).services.is_empty());
    }

    #[test]
    fn package_json_services_are_unchanged_next_to_a_cargo_manifest() {
        let t = fixture(&[
            (
                "package.json",
                r#"{"scripts":{"dev":"vite --port 5173","build":"vite build"}}"#,
            ),
            ("Cargo.toml", "[package]\nname = \"native\"\n"),
            ("src/main.rs", "fn main() {}\n"),
        ]);
        let d = detect_project(t.path());
        let names: Vec<&str> = d.services.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["dev", "native"], "{d:?}");
        assert_eq!(d.services[0].port, Some(5173));
    }

    #[test]
    fn detection_label_names_the_stack_and_its_manifest() {
        let rust = fixture(&[(
            "Cargo.toml",
            "[package]\nname = \"x\"\n[dependencies]\naxum = \"1\"\n",
        )]);
        assert_eq!(
            detection_label(rust.path(), &detect_project(rust.path())).as_deref(),
            Some("Rust project (Cargo.toml, axum)")
        );
        let node = fixture(&[("package.json", "{}")]);
        assert_eq!(
            detection_label(node.path(), &detect_project(node.path())).as_deref(),
            Some("Node project (package.json)")
        );
        let go = fixture(&[("go.mod", "module x\n")]);
        assert_eq!(
            detection_label(go.path(), &detect_project(go.path())).as_deref(),
            Some("Go project (go.mod)")
        );
        let py = fixture(&[("requirements.txt", "flask\n")]);
        assert_eq!(
            detection_label(py.path(), &detect_project(py.path())).as_deref(),
            Some("Python project (requirements.txt)")
        );
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            detection_label(empty.path(), &detect_project(empty.path())),
            None
        );
    }
}
