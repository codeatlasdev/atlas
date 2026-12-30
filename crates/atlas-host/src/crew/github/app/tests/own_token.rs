//! `gh` of a crewmate whose token hostd holds.

use super::*;

// A crewmate with a token of its own that hostd holds: its `GH_TOKEN` is nobody's, the shim asks hostd for every command,
// and a refusal is said in words with nothing run.
#[tokio::test(flavor = "multi_thread")]
async fn gh_of_a_crewmate_with_its_own_token_asks_hostd_and_never_runs_on_another_login() {
    let hook = fake::serve(|r| {
        if r.body["path"] == "acme/web" || r.body["path"] == "" {
            (
                200,
                json!({"username": "x-access-token", "password": "ghp_leased", "expires_at": 1})
                    .to_string(),
            )
        } else {
            (
                403,
                json!({"error": "the secret GITHUB_TOKEN was revoked"}).to_string(),
            )
        }
    })
    .await;
    let tmp = tempfile::tempdir().unwrap();
    let real = fake_gh(&tmp.path().join("real"));
    let path = std::env::join_paths([real.parent().unwrap()]).unwrap();
    let me = std::env::current_exe().unwrap();
    let port = hook.port;
    let cwd = tmp.path().to_path_buf();
    let (covered, no_repo, refused, version) = tokio::task::spawn_blocking(move || {
        let pairs = helper_env(port);
        let env = env_of(&pairs);
        let signed_out = |k: &str| {
            matches!(k, "GH_TOKEN" | "GITHUB_TOKEN")
                .then(|| gh_shim::NO_LOGIN.to_string())
                .or_else(|| env(k))
        };
        let plan = |a: &[&str]| gh_shim::plan(&args(a), &signed_out, &cwd, &path, &me);
        (
            plan(&["api", "repos/acme/web/issues/5"]),
            plan(&["auth", "status"]),
            plan(&["api", "repos/other/repo/issues/1"]),
            plan(&["--version"]),
        )
    })
    .await
    .unwrap();

    assert_eq!(covered.unwrap().token.as_deref(), Some("ghp_leased"));
    assert_eq!(no_repo.unwrap().token.as_deref(), Some("ghp_leased"));
    let why = refused.unwrap_err();
    assert!(why.contains("GITHUB_TOKEN was revoked"), "{why}");
    assert!(why.contains("do not look for another login"), "{why}");
    assert_eq!(version.unwrap().token, None);
}
