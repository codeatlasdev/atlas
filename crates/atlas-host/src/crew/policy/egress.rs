//! The `egress` section of a crewmate's policy file (#693): what its processes may reach on the network, besides what
//! every crewmate may (public TCP 80 and 443, DNS, hostd).
//!
//! ```json
//! { "version": 1, "rules": [], "egress": { "ssh": "deny", "deny_hosts": ["prod.example.com", "203.0.113.0/24"], "allow_ports": [8080] } }
//! ```
//!
//! * `ssh`: `deny` or `allow`: TCP 22 (git over ssh, `ssh host`). Left out, a crewmate that has an enabled automatic
//!   trigger (a schedule, a GitHub event, a webhook, a file or service watch, another crewmate) is **denied** and any
//!   other is allowed: unattended work gets its git over HTTPS with the GitHub App's credential, and a person at the
//!   keyboard keeps what they always had.
//! * `deny_hosts`: up to 64 host names, addresses or CIDRs the crewmate cannot reach. A name is resolved to addresses
//!   when the rules are written and again every few minutes, so the rule follows the name but is **not exact**: nftables
//!   matches addresses, and a host behind a CDN shares them with other sites. Write the address or the CIDR when you know it.
//! * `allow_ports`: up to 32 more TCP ports open to public addresses. Port 22 is `ssh`'s.
//!
//! Only a crewmate's own file carries it (`crew_policy_set` with `scope: "crewmate"`); the crew's and a project's file
//! cannot. Hostd turns it into the crewmate's firewall chain through the provisioning service, and records what was
//! applied in the audit as `egress_applied`.

use serde::{Deserialize, Serialize};

use crate::crew::spawn::egress::{MAX_HOSTS, MAX_PORTS, Spec, Target};

/// `ssh` of the section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Ssh {
    Deny,
    Allow,
}

/// The section as it is on disk and on the wire (`crew_policy_set`'s `egress`, `crew_policy_get`'s reply).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Egress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<Ssh>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny_hosts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_ports: Vec<u16>,
}

impl Egress {
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.deny_hosts.len() > MAX_HOSTS {
            return Err(format!(
                "egress.deny_hosts holds at most {MAX_HOSTS} entries"
            ));
        }
        if self.allow_ports.len() > MAX_PORTS {
            return Err(format!(
                "egress.allow_ports holds at most {MAX_PORTS} ports"
            ));
        }
        for h in &self.deny_hosts {
            Target::parse(h).map_err(|e| format!("egress.deny_hosts: {e}"))?;
        }
        if self.allow_ports.contains(&0) {
            return Err("egress.allow_ports: port 0 is not a port".into());
        }
        if self.allow_ports.contains(&22) {
            return Err("egress.allow_ports: port 22 is `ssh`'s: set \"ssh\": \"allow\"".into());
        }
        Ok(())
    }
}

/// The [`Spec`] of a crewmate with this section (or none) and these triggers.
pub(crate) fn spec_of(egress: Option<&Egress>, automatic: bool) -> Spec {
    let Some(e) = egress else {
        return Spec {
            ssh: !automatic,
            ..Spec::default()
        };
    };
    Spec {
        ssh: match e.ssh {
            Some(Ssh::Allow) => true,
            Some(Ssh::Deny) => false,
            None => !automatic,
        },
        deny_hosts: e.deny_hosts.clone(),
        allow_ports: e.allow_ports.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn egress(v: serde_json::Value) -> Result<Egress, String> {
        let e: Egress = serde_json::from_value(v).map_err(|e| e.to_string())?;
        e.check()?;
        Ok(e)
    }

    #[test]
    fn ssh_left_out_is_denied_for_unattended_crewmates_and_allowed_for_the_others() {
        assert!(!spec_of(None, true).ssh);
        assert!(spec_of(None, false).ssh);
        let e = egress(serde_json::json!({"deny_hosts": ["prod.example.com"]})).unwrap();
        assert!(!spec_of(Some(&e), true).ssh && spec_of(Some(&e), false).ssh);
        // Said outright, it wins over the default, both ways.
        let allow = egress(serde_json::json!({"ssh": "allow"})).unwrap();
        assert!(spec_of(Some(&allow), true).ssh);
        let deny = egress(serde_json::json!({"ssh": "deny"})).unwrap();
        assert!(!spec_of(Some(&deny), false).ssh);
        let s = spec_of(Some(&deny), false);
        assert!(
            s.check().is_ok(),
            "what the policy says passes the service's own check"
        );
    }

    #[test]
    fn what_cannot_be_applied_is_refused_when_it_is_written() {
        for (bad, why) in [
            (serde_json::json!({"ssh": "maybe"}), "unknown variant"),
            (serde_json::json!({"deny": []}), "unknown field"),
            (
                serde_json::json!({"deny_hosts": ["https://prod"]}),
                "deny_hosts",
            ),
            (
                serde_json::json!({"deny_hosts": ["127.0.0.1"]}),
                "own address",
            ),
            (serde_json::json!({"allow_ports": [0]}), "port 0"),
            (serde_json::json!({"allow_ports": [22]}), "ssh"),
            (serde_json::json!({"allow_ports": [70000]}), "invalid value"),
        ] {
            let e = egress(bad.clone()).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
        let many: Vec<String> = (0..65).map(|i| format!("h{i}.example.com")).collect();
        assert!(egress(serde_json::json!({"deny_hosts": many})).is_err());
    }
}
