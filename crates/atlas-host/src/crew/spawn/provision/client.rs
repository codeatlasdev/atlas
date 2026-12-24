//! hostd's end of the provisioning socket.

use super::*;

/// hostd's side: ask the provisioning service. One connection per call.
#[derive(Debug, Clone)]
pub struct ProvClient {
    pub(super) path: PathBuf,
}

impl ProvClient {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn request(&self, req: &ProvRequest) -> io::Result<ProvResponse> {
        let conn = UnixStream::connect(&self.path)?;
        // `useradd` and `nft` are quick; a minute is a hung service.
        let t = Some(std::time::Duration::from_secs(60));
        conn.set_read_timeout(t)?;
        wire::send(&conn, req, &[])?;
        match wire::recv::<ProvResponse>(&conn)? {
            Some(f) => match f.msg {
                ProvResponse::Error { reason } => Err(io::Error::other(reason)),
                ok => Ok(ok),
            },
            None => Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the provisioning service closed the connection (is this user allowed to use it?)",
            )),
        }
    }

    fn call(&self, req: &ProvRequest) -> io::Result<()> {
        self.request(req).map(|_| ())
    }

    pub fn provision(&self, user: &str) -> io::Result<()> {
        self.call(&ProvRequest::Provision {
            user: user.to_string(),
        })
    }

    pub fn deprovision(&self, user: &str, purge: bool) -> io::Result<()> {
        self.call(&ProvRequest::Deprovision {
            user: user.to_string(),
            purge,
        })
    }

    /// Set what `user` may reach and learn what came of it. Blocking: the service resolves names.
    pub fn set_egress(&self, user: &str, spec: &Spec) -> io::Result<Applied> {
        match self.request(&ProvRequest::SetEgress {
            user: user.to_string(),
            spec: spec.clone(),
        })? {
            ProvResponse::Applied(a) => Ok(a),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to an egress request"
            ))),
        }
    }

    /// The version of the running service (an older one answers with an error: it does not know the question).
    pub fn version(&self) -> io::Result<String> {
        match self.request(&ProvRequest::Version)? {
            ProvResponse::Version { version } => Ok(version),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to a version request"
            ))),
        }
    }

    /// Where `user` sits in namespace mode; `enabled: false` when the server is not in it. An older service does not know
    /// the question and answers with an error (or hangs up): that is "not in namespace mode" for hostd.
    pub fn net_info(&self, user: &str) -> io::Result<NetInfo> {
        match self.request(&ProvRequest::NetInfo {
            user: user.to_string(),
        })? {
            ProvResponse::Net(info) => Ok(info),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to a network request"
            ))),
        }
    }

    /// The containers helper's call: give `user` its subuid/subgid range.
    pub fn subids(&self, user: &str) -> io::Result<()> {
        match self.request(&ProvRequest::Subids {
            user: user.to_string(),
        })? {
            ProvResponse::Done => Ok(()),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to a subuid request"
            ))),
        }
    }

    /// The spawn helper's call: the namespace of `user`, `None` when the server is not in namespace mode.
    pub fn netns_fd(&self, user: &str) -> io::Result<Option<OwnedFd>> {
        let conn = UnixStream::connect(&self.path)?;
        conn.set_read_timeout(Some(std::time::Duration::from_secs(60)))?;
        wire::send(
            &conn,
            &ProvRequest::NetnsFd {
                user: user.to_string(),
            },
            &[],
        )?;
        let Some(frame) = wire::recv::<ProvResponse>(&conn)? else {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the provisioning service closed the connection (is it older than the spawn helper?)",
            ));
        };
        match frame.msg {
            ProvResponse::Net(info) if !info.enabled => Ok(None),
            ProvResponse::Net(_) => frame.fds.into_iter().next().map(Some).ok_or_else(|| {
                io::Error::other("the provisioning service sent no namespace descriptor")
            }),
            ProvResponse::Error { reason } => Err(io::Error::other(reason)),
            other => Err(io::Error::other(format!(
                "the provisioning service answered {other:?} to a namespace request"
            ))),
        }
    }
}
