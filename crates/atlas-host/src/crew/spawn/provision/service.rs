//! The provisioning service: who may ask, and what each request does.

use super::*;

// ---- the service ------------------------------------------------------------------------------

/// The provisioning service's loop. Sequential: account changes are rare, and two `useradd`s at once
/// would fight over `/etc/passwd`'s lock anyway.
pub struct Service {
    pub cfg: PlanCfg,
    pub crew_uid: u32,
    pub(super) host: Box<dyn Host + Send + Sync>,
    serial: Mutex<()>,
}

impl Service {
    pub fn new(cfg: PlanCfg, crew_uid: u32, host: Box<dyn Host + Send + Sync>) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            crew_uid,
            host,
            serial: Mutex::new(()),
        })
    }

    /// The production service for crew user `crew` (uid `crew_uid`).
    pub fn production(crew: &str, crew_uid: u32) -> Arc<Self> {
        let cfg = PlanCfg {
            crew: crew.to_string(),
            cm_root: CM_ROOT.to_string(),
        };
        let system = System::new(cfg.clone());
        // A state file from the build that offered containers loses that switch (#1003).
        let _ = netns::drop_legacy_containers(&system.net_state);
        // (the lock file of the first build that had one, created world-readable)
        let _ = std::fs::remove_file(system.net_state.with_extension("json.lock"));
        // ... and the subuid ranges it wrote into /etc/subuid and /etc/subgid.
        if let Err(e) = system.purge_legacy_subids() {
            // i18n-ignore: log
            eprintln!("atlas crew-spawn --provision: {e}");
        }
        // The namespaces systemd kept across a restart of this service: agents running in them keep their network.
        system.nets.adopt_recovered();
        Self::new(cfg, crew_uid, Box::new(system))
    }

    pub fn serve(self: &Arc<Self>, listener: UnixListener) -> io::Result<()> {
        for conn in listener.incoming() {
            let conn = conn?;
            let me = self.clone();
            std::thread::spawn(move || {
                if let Err(e) = me.connection(conn) {
                    // i18n-ignore: log
                    eprintln!("atlas crew-spawn --provision: connection ended: {e}");
                }
            });
        }
        Ok(())
    }

    fn connection(&self, conn: UnixStream) -> io::Result<()> {
        let who = atlas_core::sys::peer_cred(&conn)?;
        if !peer::allowed(who, self.crew_uid) {
            return Ok(());
        }
        while let Some(f) = wire::recv::<ProvRequest>(&conn)? {
            let (resp, fd) = self.handle_from(who.uid, f.msg);
            let fds: Vec<_> = fd.iter().map(|f| f.as_raw_fd()).collect();
            wire::send(&conn, &resp, &fds)?;
        }
        Ok(())
    }

    /// One request from the crew user (hostd). What only root may ask is refused.
    pub fn handle(&self, req: ProvRequest) -> ProvResponse {
        self.handle_from(self.crew_uid, req).0
    }

    /// One request from `peer_uid`. A reply may carry a descriptor ([`ProvRequest::NetnsFd`]).
    pub fn handle_from(&self, peer_uid: u32, req: ProvRequest) -> (ProvResponse, Option<OwnedFd>) {
        let _one_at_a_time = self.serial.lock();
        let error = |reason: String| (ProvResponse::Error { reason }, None);
        let (user, plan) = match &req {
            ProvRequest::Version => {
                return (
                    ProvResponse::Version {
                        version: env!("CARGO_PKG_VERSION").to_string(),
                    },
                    None,
                );
            }
            ProvRequest::SetEgress { user, spec } => {
                return match self.host.set_egress(user, spec) {
                    Ok(applied) => (ProvResponse::Applied(applied), None),
                    Err(e) => error(e.to_string()),
                };
            }
            ProvRequest::NetInfo { user } => {
                return match self.host.net_info(user) {
                    Ok(info) => (
                        ProvResponse::Net(info.unwrap_or(NetInfo {
                            enabled: false,
                            gateway: None,
                            peer: None,
                            prefix: None,
                        })),
                        None,
                    ),
                    Err(e) => error(e.to_string()),
                };
            }
            ProvRequest::NetnsFd { user } => {
                if peer_uid != 0 {
                    return error("only the spawn helper may ask for a namespace".to_string());
                }
                let info = match self.host.net_info(user) {
                    Ok(Some(i)) => i,
                    Ok(None) => {
                        return (
                            ProvResponse::Net(NetInfo {
                                enabled: false,
                                gateway: None,
                                peer: None,
                                prefix: None,
                            }),
                            None,
                        );
                    }
                    Err(e) => return error(e.to_string()),
                };
                // Both tables, before any helper joins the namespace: a crewmate (or its containers) in a namespace nothing judges
                // would reach the other crewmates' namespaces and the services on the host's side of the veth.
                if let Err(e) = self.host.egress_ready() {
                    return error(e.to_string());
                }
                return match self.host.net_fd(user) {
                    Ok(fd) => (ProvResponse::Net(info), Some(fd)),
                    Err(e) => error(e.to_string()),
                };
            }
            ProvRequest::Subids { user } => {
                if peer_uid != 0 {
                    return error(
                        "only the containers helper may ask for a subuid range".to_string(),
                    );
                }
                return match self.host.subids(user) {
                    Ok(()) => (ProvResponse::Done, None),
                    Err(e) => error(e.to_string()),
                };
            }
            ProvRequest::Provision { user } => (user, provision_plan(&self.cfg, user)),
            ProvRequest::Deprovision { user, purge } => {
                (user, deprovision_plan(&self.cfg, user, *purge))
            }
        };
        let steps = match plan {
            Ok(s) => s,
            Err(r) => return error(r.to_string()),
        };
        match execute(self.host.as_ref(), &self.cfg, user, &steps) {
            Ok(()) => (ProvResponse::Done, None),
            Err(e) => error(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    // ---- per-crewmate egress (#693) ---------------------------------------------------------------

    use super::egress::tests::FakeResolver;

    // Service level: a request is validated, planned and executed, and the answer is Done or a reason.
    #[test]
    fn the_service_answers_done_or_a_reason_and_refuses_bad_users_without_running_anything() {
        let svc = Service::new(cfg(), 990, Box::new(Rec::default()));
        assert_eq!(
            svc.handle(ProvRequest::Provision { user: USER.into() }),
            ProvResponse::Done
        );
        match svc.handle(ProvRequest::Deprovision {
            user: "root".into(),
            purge: true,
        }) {
            ProvResponse::Error { reason } => {
                assert!(reason.contains("not a provisioned"), "{reason}")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn users_come_from_the_passwd_text_and_only_crewmate_shaped_names_count() {
        let passwd = "root:x:0:0::/root:/bin/bash\n\
atlas-crew:x:990:990::/var/lib/atlas-crew:/bin/bash\n\
atlas-cm-bbbbbbbbbbbb:x:992:992::/var/lib/atlas-cm/bbbbbbbbbbbb/home:/usr/sbin/nologin\n\
atlas-cm-aaaaaaaaaaaa:x:991:991::/var/lib/atlas-cm/aaaaaaaaaaaa/home:/usr/sbin/nologin\n\
atlas-cm-tooshort:x:993:993::/x:/bin/false\n\
atlas-cm-AAAAAAAAAAAA:x:994:994::/x:/bin/false\n";
        assert_eq!(
            crewmate_users_in(passwd),
            ["atlas-cm-aaaaaaaaaaaa", "atlas-cm-bbbbbbbbbbbb"]
        );
    }

    // The wire: a request the service answers over its socket, the way hostd asks.
    #[test]
    fn the_service_answers_an_egress_request_with_what_it_applied_and_a_version() {
        let host = super::super::testing::TreeHost::for_egress_test(&[A]);
        host.resolver.set("prod.example.com", &["203.0.113.7"]);
        let svc = Service::new(cfg(), atlas_core::sys::euid(), Box::new(host));
        let ProvResponse::Applied(a) = svc.handle(ProvRequest::SetEgress {
            user: A.into(),
            spec: spec(false, &["prod.example.com"], &[]),
        }) else {
            panic!("no Applied")
        };
        assert_eq!(a.hosts["prod.example.com"], ["203.0.113.7"]);
        assert!(matches!(
            svc.handle(ProvRequest::SetEgress {
                user: "root".into(),
                spec: Spec::default()
            }),
            ProvResponse::Error { .. }
        ));
        assert_eq!(
            svc.handle(ProvRequest::Version),
            ProvResponse::Version {
                version: env!("CARGO_PKG_VERSION").to_string()
            }
        );
    }

    // ---- namespace mode (#968) ----------------------------------------------------------------------------------------

    fn turn_on(sb: &Sandbox) {
        let st = netns::NetState {
            enabled: true,
            ..Default::default()
        };
        st.save(&sb.system.net_state).unwrap();
    }

    // A server that was never put in namespace mode keeps exactly the old behaviour: no address, no table, no file.
    #[test]
    fn a_server_not_in_namespace_mode_has_no_addresses_and_no_net_table() {
        let sb = sandbox(&[A]);
        sb.system.net(A).unwrap();
        assert_eq!(sb.system.net_info(A).unwrap(), None);
        sb.system.egress().unwrap();
        assert!(
            !sb.system.net_rules.exists(),
            "no table of the namespace mode"
        );
        assert!(
            sb.rules().contains("ip daddr 127.0.0.0/8 drop"),
            "the old chain is what runs"
        );
        assert!(sb.system.net_fd(A).is_err(), "no namespace to hand out");
    }

    // In namespace mode a crewmate gets a stable address, and the rules text for the veths is written and checked beside the
    // old one, which is still written, unchanged (the rollback path: an older service rewrites only its own table).
    #[test]
    fn in_namespace_mode_each_crewmate_gets_an_address_and_both_tables_are_written() {
        let sb = sandbox(&[A, B]);
        turn_on(&sb);
        sb.system.net(A).unwrap();
        sb.system.net(B).unwrap();
        let ia = sb.system.net_info(A).unwrap().unwrap();
        let ib = sb.system.net_info(B).unwrap().unwrap();
        assert_eq!(ia.gateway.unwrap().to_string(), "198.18.0.1");
        assert_eq!(ib.gateway.unwrap().to_string(), "198.18.0.5");
        assert_eq!(ia.prefix.as_deref(), Some("198.18.0.0/15"));
        sb.system.egress().unwrap();
        let old = sb.rules();
        assert!(
            old.contains("table inet atlas_crew")
                && old.contains("ip daddr 127.0.0.1 tcp dport 47631 accept")
        );
        let net = std::fs::read_to_string(&sb.system.net_rules).unwrap();
        assert!(
            net.contains("table inet atlas_crew_net") && net.contains("chain fwd_aaaaaaaaaaaa"),
            "{net}"
        );
        assert!(
            net.contains("ip daddr 198.18.0.1 tcp dport 47631 accept"),
            "{net}"
        );
        // Both files were checked with `nft -c` before they replaced anything.
        let calls = sb.nft_calls();
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with("-c -f") && c.contains("netns.nft")),
            "{calls:?}"
        );
        // A deleted crewmate gives its address back and leaves the table.
        sb.system.net_remove(A).unwrap();
        sb.system.egress().unwrap();
        assert_eq!(
            sb.system
                .net_info(A)
                .unwrap()
                .unwrap()
                .gateway
                .unwrap()
                .to_string(),
            "198.18.0.1",
            "the freed slot is the next one's"
        );
    }

    // The namespace's descriptor goes to the spawn helper (root) and to nobody else: the crew user (hostd) asks for where a
    // crewmate sits, never for the namespace.
    #[test]
    fn only_root_may_ask_for_a_namespace_and_hostd_may_ask_where_a_crewmate_sits() {
        let sb = sandbox(&[A]);
        turn_on(&sb);
        let svc = Service::new(cfg(), 990, Box::new(sb.system));
        let (r, fd) = svc.handle_from(990, ProvRequest::NetnsFd { user: A.into() });
        assert!(
            matches!(r, ProvResponse::Error { ref reason } if reason.contains("spawn helper")),
            "{r:?}"
        );
        assert!(fd.is_none());
        let (r, _) = svc.handle_from(990, ProvRequest::NetInfo { user: A.into() });
        match r {
            ProvResponse::Net(i) => assert!(i.enabled && i.gateway.is_some() && i.peer.is_some()),
            other => panic!("{other:?}"),
        }
        let (r, _) = svc.handle_from(
            990,
            ProvRequest::NetInfo {
                user: "root".into(),
            },
        );
        assert!(matches!(r, ProvResponse::Error { .. }));
    }

    // Rootless containers need a subuid range: given when a crewmate's daemon starts, and only to that crewmate.
    #[test]
    fn a_crewmate_gets_a_subuid_range_only_when_its_containers_start_and_never_one_that_overlaps() {
        let mut sb = sandbox(&[A, B]);
        sb.system.subids_enabled = true;
        let bin = sb.system.sbin[0].clone();
        let log = std::path::Path::new(&bin).join("usermod.log");
        let um = std::path::Path::new(&bin).join("usermod");
        std::fs::write(
            &um,
            format!("#!/bin/sh\necho \"$@\" >> {}\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&um, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A server not in namespace mode has no ranges to give.
        assert!(sb.system.subids(A).is_err());
        turn_on(&sb);
        // Provisioning and asking for the network give no range: only the request does.
        sb.system.net(A).unwrap();
        sb.system.net(B).unwrap();
        sb.system.net_info(A).unwrap();
        assert!(
            !log.exists(),
            "a crewmate that never starts containers has no range"
        );
        // Someone else already holds the first block in /etc/subuid: the range is the next one.
        let first = netns::SUBID_BASE;
        std::fs::write(&sb.system.subuid, format!("alice:{}:10\n", first + 3)).unwrap();
        sb.system.subids(A).unwrap();
        let next = first + netns::SUBID_COUNT;
        let said = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            said.trim(),
            format!(
                "--add-subuids {next}-{} --add-subgids {next}-{} {A}",
                next + netns::SUBID_COUNT - 1,
                next + netns::SUBID_COUNT - 1
            )
        );
        // Again: the range is the same one, and the files already have it, so usermod is not asked for it again.
        std::fs::write(
            &sb.system.subuid,
            format!("{A}:{next}:{}\n", netns::SUBID_COUNT),
        )
        .unwrap();
        std::fs::write(
            &sb.system.subgid,
            format!("{A}:{next}:{}\n", netns::SUBID_COUNT),
        )
        .unwrap();
        sb.system.subids(A).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
        // B's range is not A's, even though both used slot numbers 0 and 1.
        sb.system.subids(B).unwrap();
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .contains(&format!("{}-", next + netns::SUBID_COUNT))
        );
    }

    /// A sandbox in namespace mode with the first account of the machine at `id` (a line in its passwd file).
    fn with_account(id: u32) -> Sandbox {
        let mut sb = sandbox(&[A]);
        sb.system.subids_enabled = false;
        let text = std::fs::read_to_string(&sb.system.passwd).unwrap();
        std::fs::write(
            &sb.system.passwd,
            format!("{text}alice:x:{id}:100::/home/alice:/bin/sh\n"),
        )
        .unwrap();
        turn_on(&sb);
        sb.system.net(A).unwrap();
        sb
    }

    fn range_of(sb: &Sandbox) -> Option<(u32, u32)> {
        netns::NetState::load(&sb.system.net_state)
            .unwrap()
            .subids_of(A)
    }

    // F3: the block is chosen against the machine's accounts, read whole, not sampled: an account anywhere in a block, not only
    // at a probed id, keeps the block from being given.
    #[test]
    fn a_range_is_not_given_over_any_id_of_a_local_account() {
        let sb = with_account(netns::SUBID_BASE + 5);
        sb.system.subids(A).unwrap();
        assert_eq!(
            range_of(&sb),
            Some((netns::SUBID_BASE + netns::SUBID_COUNT, netns::SUBID_COUNT))
        );
    }

    // F3a: where NSS lists a directory service, the default base is not given; the admin's base is, and a range SSSD maps into
    // is skipped.
    #[test]
    fn with_a_directory_service_the_default_base_is_refused_and_an_admin_base_is_given_outside_its_ranges()
     {
        let sb = with_account(1);
        std::fs::write(&sb.system.nsswitch, "passwd: files sss\ngroup: files sss\n").unwrap();
        let e = sb.system.subids(A).unwrap_err().to_string();
        assert!(
            e.contains("sss in nsswitch.conf") && e.contains("--subid-base"),
            "{e}"
        );
        assert_eq!(range_of(&sb), None, "nothing was given");
        // The admin names a base (the install records it), and SSSD maps the first block of it: the second is given.
        let mut net = netns::NetState::load(&sb.system.net_state).unwrap();
        net.subid_base = Some(0x6000_0000);
        net.save(&sb.system.net_state).unwrap();
        std::fs::write(
            &sb.system.sssd_conf,
            "[domain/corp]\nid_provider = ldap\nldap_idmap_range_min = 1610612736\nldap_idmap_range_max = 1610678271\n",
        )
        .unwrap();
        sb.system.subids(A).unwrap();
        assert_eq!(range_of(&sb), Some((0x6001_0000, netns::SUBID_COUNT)));
    }

    // F3a: any source of accounts a file does not list is a reason to ask for a base (oslogin, aad, nis ...), and the accounts of
    // `extrausers`, the drop-ins of sssd and the files smb.conf includes are part of what the block is checked against.
    #[test]
    fn any_unlisted_account_source_needs_a_base_and_extrausers_and_drop_ins_are_read() {
        for src in ["cache_oslogin oslogin", "aad", "nis", "db", "vendorx"] {
            let sb = with_account(1);
            std::fs::write(
                &sb.system.nsswitch,
                format!("passwd: files {src}\ngroup: files\n"),
            )
            .unwrap();
            let e = sb.system.subids(A).unwrap_err().to_string();
            assert!(e.contains("--subid-base"), "{src}: {e}");
            assert_eq!(range_of(&sb), None, "{src}");
        }
        // extrausers is local: listed, and its accounts are read from its own files.
        let sb = with_account(1);
        std::fs::write(
            &sb.system.nsswitch,
            "passwd: files extrausers\ngroup: files extrausers\n",
        )
        .unwrap();
        std::fs::create_dir(&sb.system.extrausers).unwrap();
        std::fs::write(
            sb.system.extrausers.join("passwd"),
            format!("eve:x:{}:100::/h:/bin/sh\n", netns::SUBID_BASE + 5),
        )
        .unwrap();
        sb.system.subids(A).unwrap();
        assert_eq!(
            range_of(&sb),
            Some((netns::SUBID_BASE + netns::SUBID_COUNT, netns::SUBID_COUNT)),
            "the block of eve's id is skipped"
        );
        // A domain in a conf.d drop-in of sssd and an smb.conf include, both mapping into blocks of the admin's base.
        let sb = with_account(2);
        let mut net = netns::NetState::load(&sb.system.net_state).unwrap();
        net.subid_base = Some(0x6000_0000);
        net.save(&sb.system.net_state).unwrap();
        let conf_d = sb.system.sssd_conf.with_file_name("conf.d");
        std::fs::create_dir(&conf_d).unwrap();
        std::fs::write(
            conf_d.join("corp.conf"),
            "[domain/corp]\nid_provider = ldap\nldap_idmap_range_min = 1610612736\nldap_idmap_range_max = 1610678271\n",
        )
        .unwrap();
        let inc = sb.system.smb_conf.with_file_name("idmap.conf");
        std::fs::write(&inc, "idmap config X : range = 1610678272-1610743807\n").unwrap();
        std::fs::write(
            &sb.system.smb_conf,
            format!("[global]\ninclude = {}\n", inc.display()),
        )
        .unwrap();
        sb.system.subids(A).unwrap();
        assert_eq!(range_of(&sb), Some((0x6002_0000, netns::SUBID_COUNT)));
    }

    // #1127: with `compat`, a line starting with `+` in /etc/passwd or /etc/group pulls in NIS accounts no file lists, so the
    // default base is not given; `files` ignores that line, and a base the admin names lifts the refusal.
    #[test]
    fn a_plus_line_behind_compat_needs_a_base() {
        let give = |nsswitch: &str, passwd: &str, group: &str| {
            let sb = with_account(1);
            std::fs::write(&sb.system.nsswitch, nsswitch).unwrap();
            let p = std::fs::read_to_string(&sb.system.passwd).unwrap();
            std::fs::write(&sb.system.passwd, format!("{p}{passwd}")).unwrap();
            std::fs::write(&sb.system.group, group).unwrap();
            let r = sb.system.subids(A);
            (sb, r)
        };
        let compat = "passwd: compat systemd\ngroup: compat systemd\n";
        for (passwd, group, db) in [
            ("+::::::\n", "", "passwd"),
            ("+@staff::::::\n", "", "passwd"),
            ("", "staff:x:50:\n+:::\n", "group"),
            ("", "+@netgroup:::\n", "group"),
        ] {
            let (sb, r) = give(compat, passwd, group);
            let e = r.unwrap_err().to_string();
            assert!(
                e.contains("--subid-base") && e.contains(&format!("in {db}")),
                "{passwd}{group}: {e}"
            );
            assert_eq!(range_of(&sb), None, "{passwd}{group}");
            // The admin's base, recorded at the install, is what lets it through.
            let mut net = netns::NetState::load(&sb.system.net_state).unwrap();
            net.subid_base = Some(0x6000_0000);
            net.save(&sb.system.net_state).unwrap();
            sb.system.subids(A).unwrap();
            assert_eq!(
                range_of(&sb).map(|r| r.0 >= 0x6000_0000),
                Some(true),
                "{passwd}{group}"
            );
        }
        // Not NIS: `files` does not read the line, compat with no `+` line has none, and a `+` that does not start a line is
        // part of a field.
        for (nsswitch, passwd) in [
            ("passwd: files\ngroup: files\n", "+::::::\n"),
            (compat, "bob:x:2000:100:+:/h:/bin/sh\n"),
            (compat, " +::::::\n"),
            (compat, ""),
        ] {
            let (sb, r) = give(nsswitch, passwd, "");
            r.unwrap_or_else(|e| panic!("{nsswitch}{passwd}: {e}"));
            assert!(range_of(&sb).is_some(), "{nsswitch}{passwd}");
        }
    }

    // #1127: a systemd userdb record can carry any uid or gid, and is not parsed: any `*.user` or `*.group` file in one of the
    // userdb directories makes the install name a base; other files, and a directory that is not there, do not.
    #[test]
    fn a_systemd_userdb_record_needs_a_base() {
        let sb = with_account(1);
        std::fs::write(
            &sb.system.nsswitch,
            "passwd: files systemd\ngroup: files systemd\n",
        )
        .unwrap();
        for (i, noise) in [
            "README",
            "alice.user.bak",
            "user",
            ".group.swp",
            "alice.users",
        ]
        .iter()
        .enumerate()
        {
            let dir = &sb.system.userdb[i % 2];
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(noise), "{}").unwrap();
        }
        sb.system.subids(A).unwrap();
        assert!(range_of(&sb).is_some(), "no record: the default base");
        for (dir, record) in [
            (0, "alice.user"),
            (1, "1610612736.user"),
            (1, "staff.group"),
        ] {
            let sb = with_account(1);
            std::fs::write(&sb.system.nsswitch, "passwd: files systemd\n").unwrap();
            let d = &sb.system.userdb[dir];
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(
                d.join(record),
                r#"{"userName":"alice","uid":1610612736,"gid":1610612736}"#,
            )
            .unwrap();
            let e = sb.system.subids(A).unwrap_err().to_string();
            assert!(
                e.contains("--subid-base") && e.contains(record),
                "{record}: {e}"
            );
            assert_eq!(range_of(&sb), None, "{record}");
            let mut net = netns::NetState::load(&sb.system.net_state).unwrap();
            net.subid_base = Some(0x6000_0000);
            net.save(&sb.system.net_state).unwrap();
            sb.system.subids(A).unwrap();
            assert!(range_of(&sb).is_some(), "{record}: with a base");
        }
    }

    // F1: the crewmates' tables are checked where `nft list` can run (this service has `CAP_NET_ADMIN`): a namespace is not handed
    // out while a table is missing, for the spawn helper and the containers helper alike, and is again once it is back.
    #[test]
    fn a_namespace_is_not_handed_out_while_the_firewall_tables_are_missing() {
        let sb = sandbox(&[A]);
        turn_on(&sb);
        let missing = sb.system.passwd.with_file_name("table-missing");
        let svc = Service::new(cfg(), 990, Box::new(sb.system));
        std::fs::write(&missing, "").unwrap();
        let (r, fd) = svc.handle_from(0, ProvRequest::NetnsFd { user: A.into() });
        assert!(fd.is_none());
        assert!(
            matches!(&r, ProvResponse::Error { reason } if reason.contains("is not loaded")),
            "{r:?}"
        );
        std::fs::remove_file(&missing).unwrap();
        // Back: the table is no longer what stops it (a sandbox cannot make a real namespace, so it may stop on that).
        let (r, _) = svc.handle_from(0, ProvRequest::NetnsFd { user: A.into() });
        assert!(
            !matches!(&r, ProvResponse::Error { reason } if reason.contains("is not loaded")),
            "{r:?}"
        );
    }

    // A failing usermod is the caller's error: the container daemon must not start with a range the system does not know.
    #[test]
    fn a_failed_usermod_is_an_error_and_the_range_stays_taken() {
        let mut sb = sandbox(&[A]);
        sb.system.subids_enabled = true;
        let bin = sb.system.sbin[0].clone();
        let um = std::path::Path::new(&bin).join("usermod");
        std::fs::write(&um, "#!/bin/sh\necho nope >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&um, std::fs::Permissions::from_mode(0o755)).unwrap();
        turn_on(&sb);
        sb.system.net(A).unwrap();
        assert!(sb.system.subids(A).is_err());
        let net = netns::NetState::load(&sb.system.net_state).unwrap();
        assert_eq!(net.subid_next, 1, "the block is spent: {net:?}");
    }

    // Only root (the containers helper) may ask for a range: the crew user's hostd, and anyone else, is refused and nothing runs.
    #[test]
    fn only_root_may_ask_for_a_subuid_range() {
        let mut sb = sandbox(&[A]);
        sb.system.subids_enabled = false;
        turn_on(&sb);
        let svc = Service::new(cfg(), 990, Box::new(sb.system));
        for who in [990, 1000] {
            let (r, _) = svc.handle_from(who, ProvRequest::Subids { user: A.into() });
            assert!(
                matches!(&r, ProvResponse::Error { reason } if reason.contains("containers helper")),
                "{who}: {r:?}"
            );
        }
        let (r, _) = svc.handle_from(0, ProvRequest::Subids { user: A.into() });
        assert_eq!(r, ProvResponse::Done);
    }
}
