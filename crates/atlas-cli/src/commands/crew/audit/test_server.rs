//! The test server: real chains, and `hostd --audit-tool` answered in this process.

use super::*;

pub(super) fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/audit")
        .join(name)
}

pub(super) fn scope(args: &[&str]) -> (Option<Vec<String>>, bool, bool) {
    #[derive(clap::Parser)]
    struct W {
        #[command(flatten)]
        s: Selection,
    }
    let w = <W as clap::Parser>::parse_from(std::iter::once("w").chain(args.iter().copied()));
    w.s.scope()
}

pub(super) fn proof_fixture() -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/crew/crew_audit_proof.json"),
        )
        .unwrap(),
    )
    .unwrap()
}

pub(super) async fn judged(pin: &Pin, reply: &Value) -> ac::PinStatus {
    match decide_pin(pin, reply, &mut 0, |_| async { Ok(json!({"pins": []})) })
        .await
        .unwrap()
        .0
    {
        Decided::Status(s) => s,
        Decided::Progress(p) => panic!("proven only up to {}", p.seq),
    }
}

/// A chain of `n` lines the way the writer leaves it, and a reply that carries its first page for a pin at line 1.
pub(super) fn long_chain(n: usize) -> (Vec<String>, Pin, Value) {
    let mut lines: Vec<String> = vec![];
    let mut prev = "0".repeat(64);
    for i in 1..=n {
        let l = json!({"kind": "k", "seq": i, "prev_hash": prev}).to_string();
        prev = ac::hash_line(&l);
        lines.push(l);
    }
    let pin = Pin {
        log: "crew".into(),
        seq: 1,
        hash: ac::hash_line(&lines[0]),
    };
    let heads = json!([{"log": "crew", "seq": n, "hash": ac::hash_line(&lines[n - 1])}]);
    let reply = |page: usize, from: usize| {
        let end = (from + page).min(n);
        json!({"heads": heads, "pins": [{"log": "crew", "seq": from + 1, "status": "ok",
            "proof": {"lines": &lines[from..end], "truncated": end < n}}]})
    };
    let first = reply(ac::PROOF_MAX_LINES, 0);
    (lines, pin, first)
}

// ── against the real `--audit-tool` over a hostd directory ───────────────────────────────────────────────

/// A chained log on disk, the way the writer leaves it: each line names the hash of the one before.
pub(super) struct Chained {
    pub(super) path: PathBuf,
    pub(super) lines: Vec<String>,
}

impl Chained {
    pub(super) fn new(path: PathBuf) -> Self {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        Self {
            path,
            lines: vec![],
        }
    }

    pub(super) fn push(&mut self, kind: &str, extra: Value) {
        let prev = self
            .lines
            .last()
            .map_or("0".repeat(64), |l| ac::hash_line(l));
        let mut v = json!({"ts": 1_700_000_000 + self.lines.len(), "kind": kind,
                           "seq": self.lines.len() + 1, "prev_hash": prev});
        for (k, x) in extra.as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        self.lines.push(v.to_string());
        std::fs::write(&self.path, format!("{}\n", self.lines.join("\n"))).unwrap();
    }

    /// `n` more lines in one write.
    pub(super) fn bulk(&mut self, n: usize) {
        for _ in 0..n {
            let prev = self
                .lines
                .last()
                .map_or("0".repeat(64), |l| ac::hash_line(l));
            self.lines.push(
                json!({"ts": 1_700_000_000, "kind": "k", "seq": self.lines.len() + 1, "prev_hash": prev})
                    .to_string(),
            );
        }
        std::fs::write(&self.path, format!("{}\n", self.lines.join("\n"))).unwrap();
    }

    pub(super) fn head(&self) -> Value {
        json!({"seq": self.lines.len(), "hash": ac::hash_line(self.lines.last().unwrap())})
    }
}

pub(super) fn clone_parts(m: &(String, Chained)) -> (String, Chained) {
    (
        m.0.clone(),
        Chained {
            path: m.1.path.clone(),
            lines: m.1.lines.clone(),
        },
    )
}

pub(super) struct Hostd {
    pub(super) dir: tempfile::TempDir,
    pub(super) crew: Chained,
    pub(super) mates: Vec<(String, Chained)>,
}

impl Hostd {
    pub(super) fn new(mates: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut crew = Chained::new(dir.path().join("crew-audit.jsonl"));
        for _ in 0..3 {
            crew.push("paused", json!({}));
        }
        let mates = (0..mates)
            .map(|i| {
                let id = format!("m{i:03}");
                let cdir = dir.path().join("crew").join(&id);
                std::fs::create_dir_all(&cdir).unwrap();
                std::fs::write(
                    cdir.join("crewmate.json"),
                    json!({"id": id, "name": id, "role": "r", "agent": "claude", "mode": "ask", "created_at": 1})
                        .to_string(),
                )
                .unwrap();
                let mut log = Chained::new(cdir.join("audit.jsonl"));
                for _ in 0..3 {
                    log.push("tool_call", json!({"crewmate_id": id}));
                }
                (id, log)
            })
            .collect();
        Self { dir, crew, mates }
    }

    /// A crewmate the store lists, with a log of three lines.
    pub(super) fn enroll(&self, id: &str) -> Chained {
        let cdir = self.dir.path().join("crew").join(id);
        std::fs::create_dir_all(&cdir).unwrap();
        std::fs::write(
            cdir.join("crewmate.json"),
            json!({"id": id, "name": id, "role": "r", "agent": "claude", "mode": "ask", "created_at": 1})
                .to_string(),
        )
        .unwrap();
        let mut log = Chained::new(cdir.join("audit.jsonl"));
        for _ in 0..3 {
            log.push("tool_call", json!({"crewmate_id": id}));
        }
        log
    }

    /// One request to the real tool, as `hostd --audit-tool` takes it.
    pub(super) fn tool(&self) -> impl Fn(Value) -> std::future::Ready<Result<Value>> + '_ {
        move |req: Value| {
            std::future::ready(
                atlas_host::crew::audit_tool::run(self.dir.path(), &req.to_string())
                    .and_then(|out| serde_json::from_str(&out).map_err(Into::into)),
            )
        }
    }

    /// The pins a first look makes: the head of every log.
    pub(super) fn pin_everything(&self) -> Vec<PinRec> {
        let first = self.tool()(json!({"op": "verify"})).into_inner().unwrap();
        first["heads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| PinRec {
                log: h["log"].as_str().unwrap().into(),
                seq: h["seq"].as_u64().unwrap(),
                hash: h["hash"].as_str().unwrap().into(),
                seen: 1,
            })
            .collect()
    }

    pub(super) fn grow(&mut self) {
        self.crew.push("resumed", json!({}));
        for (id, log) in &mut self.mates {
            log.push("tool_call", json!({"crewmate_id": id}));
        }
    }
}

/// Edit the third line of a log: the one the first look pinned (every log had three then).
pub(super) fn tamper_pinned_line(path: &Path) {
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    lines[2] = lines[2].replacen("tool_call", "tool_calls", 1);
    std::fs::write(path, format!("{}\n", lines.join("\n"))).unwrap();
}

pub(super) async fn statuses(h: &Hostd, pins: &[PinRec]) -> Vec<(String, &'static str)> {
    let ask = h.tool();
    // What a `verify` sends: the first batch of pins along with the request.
    let first = ask(json!({"op": "verify", "pins": pins.iter().take(BATCH).map(PinRec::pin).collect::<Vec<_>>()}))
        .into_inner()
        .unwrap();
    check_pins(&ask, pins, Some(&first), &[], &[], &[])
        .await
        .unwrap()
        .0
        .into_iter()
        .map(|c| (c.rec.log, c.status))
        .collect()
}

/// One `atlas crew audit verify` against the real tool: the pins are decided and what is proven is remembered.
pub(super) async fn sync(h: &Hostd, known: &mut ServerPins) -> Judged {
    let ask = h.tool();
    let first = ask(json!({"op": "verify",
        "pins": known.pins.iter().take(BATCH).map(PinRec::pin).collect::<Vec<_>>()}))
    .into_inner()
    .unwrap();
    judge_answer(&ask, known, &first, true, true).await.unwrap()
}

pub(super) fn ids(c: &[Contradiction]) -> Vec<&str> {
    c.iter().map(|c| c.id.as_str()).collect()
}

/// A crewmate the crew log wrongly calls deleted, after a first sync that pinned everything.
pub(super) async fn planted(h: &mut Hostd, known: &mut ServerPins) -> String {
    sync(h, known).await;
    let (id, _) = clone_parts(&h.mates[0]);
    h.crew.push(
        "crewmate_deleted",
        json!({"id": id, "audit_head": {"seq": 999_999, "hash": "f".repeat(64)}}),
    );
    id
}
