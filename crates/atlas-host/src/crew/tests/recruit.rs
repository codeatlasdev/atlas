//! `crew_recruit_turn` through a real hostd: the crewmate being recruited answers through the server's engine. The fake
//! `claude` records the prompt it was given, so what the engine was shown is asserted, not assumed.

use atlas_core::progress::Coded;
use serde_json::json;

use super::fixture::{daemon, fake_agent, lock_agent_bin, stop_daemon};

fn coded(e: &anyhow::Error) -> Coded {
    e.chain()
        .find_map(|c| c.downcast_ref::<Coded>())
        .unwrap_or_else(|| panic!("not coded: {e:#}"))
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_crewmate_answers_in_the_locale_and_the_engine_is_shown_the_step_and_the_capped_conversation()
 {
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let seen = tmp.path().join("prompt.txt");
    // claude is run as `claude -p <prompt> --model <m> --output-format text`.
    let engine = fake_agent(
        tmp.path(),
        "claude",
        &format!(
            r#"printf '%s' "$2" > '{}'
printf '%s' '```json
{{"say": "Prazer! E qual vai ser o meu nome?", "role": "Escrever os testes da API", "name": "Bia", "vibe": "calm"}}
```'"#,
            seen.display(),
        ),
    );
    crate::crew::runner::set_test_summarizer_bin(Some(&engine.to_string_lossy()));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;

    let history: Vec<_> = (0..20)
        .map(|i| {
            json!({
                "from": if i % 2 == 0 { "person" } else { "crewmate" },
                "text": format!("line-{i:02}-{}", "x".repeat(2100)),
            })
        })
        .chain([json!({"from": "person", "text": "Quero testes da API"})])
        .collect();
    let reply = client
        .call(
            "crew_recruit_turn",
            json!({
                "agent": "claude",
                "locale": "pt-BR",
                "asking": "name",
                "draft": {"role": "Escrever os testes da API"},
                "history": history,
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        reply["say"], "Prazer! E qual vai ser o meu nome?",
        "{reply}"
    );
    assert_eq!(reply["role"], "Escrever os testes da API", "{reply}");
    assert_eq!(reply["name"], "Bia", "{reply}");
    assert!(
        reply.get("vibe").is_none(),
        "a crewmate has no vibe: what the engine says of it is left out: {reply}"
    );
    assert_eq!(reply["engine"], "claude", "{reply}");
    assert_eq!(reply["model"], "claude-haiku-4-5", "{reply}");
    super::contract::check("crew_recruit_turn.json", &reply);

    let prompt = std::fs::read_to_string(&seen).unwrap();
    assert!(prompt.contains("Locale: pt-BR"), "{prompt}");
    assert!(prompt.contains("asks right now for: name"), "{prompt}");
    assert!(prompt.contains("Still missing: name"), "{prompt}");
    let transcript = prompt.split_once("\n---\n").unwrap().1;
    assert!(
        transcript.ends_with("Person: Quero testes da API\n"),
        "the person's new message is last: {transcript}"
    );
    let lines: Vec<&str> = transcript.lines().collect();
    assert_eq!(lines.len(), 16, "only the last 16 lines are shown");
    // 21 lines were sent: the first five (line-00 .. line-04) are out, each kept line is cut to 2000 characters.
    assert!(!transcript.contains("line-04"), "{transcript}");
    assert!(lines[0].starts_with("You: line-05-"), "{}", &lines[0][..30]);
    assert!(
        lines[..15]
            .iter()
            .all(|l| l.chars().count() <= "Person: ".len() + 2000)
    );

    crate::crew::runner::set_test_summarizer_bin(None);
    stop_daemon(client, &dir).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_engine_and_an_engine_that_cannot_be_driven_are_coded_and_an_empty_conversation_is_refused()
 {
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let ask = |agent: &'static str, history: serde_json::Value| {
        client.call(
            "crew_recruit_turn",
            json!({"agent": agent, "locale": "en", "asking": "role", "draft": {}, "history": history}),
        )
    };
    let said = json!([{"from": "person", "text": "hi"}]);

    for (body, why) in [
        (
            "echo 'Not logged in' >&2; exit 3",
            "exited with 3: Not logged in",
        ),
        ("echo 'hello, what is the job?'", "not a JSON object"),
        (r#"echo '{"role": "x"}'"#, "no \"say\""),
    ] {
        let engine = fake_agent(tmp.path(), "claude", body);
        crate::crew::runner::set_test_summarizer_bin(Some(&engine.to_string_lossy()));
        let e = coded(&ask("claude", said.clone()).await.unwrap_err());
        assert_eq!(e.code, "crew.recruit.engine_failed", "{e:?}");
        assert_eq!(e.args["engine"], "claude", "{e:?}");
        assert!(e.args["why"].as_str().unwrap().contains(why), "{e:?}");
    }
    crate::crew::runner::set_test_summarizer_bin(None);

    let e = coded(&ask("codex", said.clone()).await.unwrap_err());
    assert_eq!(e.code, "crew.recruit.unsupported_engine", "{e:?}");
    assert_eq!(e.args["engine"], "codex", "{e:?}");

    let e = coded(&ask("claude", json!([])).await.unwrap_err());
    assert_eq!(e.code, "hostd.invalid_argument", "{e:?}");
    assert_eq!(e.args["field"], "history", "{e:?}");

    stop_daemon(client, &dir).await;
}
