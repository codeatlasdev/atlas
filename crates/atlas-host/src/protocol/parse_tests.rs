//! Commands parsed under their wire names.

use super::*;

#[test]
fn github_commands_parse_under_their_wire_names() {
    let status: Request =
        serde_json::from_str(r#"{"id":1,"cmd":"crew_github_status","args":{}}"#).unwrap();
    assert!(matches!(status.cmd, HostCmd::CrewGithubStatus {}));
    let start: Request =
        serde_json::from_str(r#"{"id":2,"cmd":"crew_github_login_start","args":{}}"#).unwrap();
    assert!(matches!(start.cmd, HostCmd::CrewGithubLoginStart { .. }));
    let poll: Request =
        serde_json::from_str(r#"{"id":3,"cmd":"crew_github_login_poll","args":{}}"#).unwrap();
    assert!(matches!(poll.cmd, HostCmd::CrewGithubLoginPoll {}));
    let logout: Request =
        serde_json::from_str(r#"{"id":4,"cmd":"crew_github_logout","args":{}}"#).unwrap();
    assert!(matches!(logout.cmd, HostCmd::CrewGithubLogout {}));
}
