//! The iroh endpoint phones dial: bound on the ports of the last run, closed when this hostd goes.

use std::sync::Arc;

use iroh::Endpoint;

use super::{ALPN, Mobile, mobile_dir, session};
use crate::paths;
use crate::server::Hub;

/// Open the gateway for a daemon that already has phones (or an invite waiting); one with none stays off the
/// network until a pairing or an invite starts ([`Mobile::ensure_endpoint`]). Spawned so that a slow or
/// offline network never delays the unix socket.
pub(crate) fn start(hub: &Arc<Hub>) {
    let _ = hub.mobile.hub.set(Arc::downgrade(hub));
    // An invite nobody has redeemed yet needs the gateway as much as a paired phone does (#1313).
    if hub.mobile.devices.lock().iter().any(|d| !d.revoked)
        || hub.crew.members.invites.any_pending()
    {
        let mobile = hub.mobile.clone();
        tokio::spawn(async move {
            if let Err(e) = mobile.ensure_endpoint().await {
                // i18n-ignore: log
                eprintln!("hostd: mobile gateway: {e}");
            }
        });
    }
}

/// Serve every phone `ep` accepts. A plain function, not part of an async fn's body: a
/// session can start the endpoint (pairing), so a future that spawned sessions inline
/// would have to name its own type.
fn accept_phones(ep: Endpoint, hub: std::sync::Weak<Hub>) {
    tokio::spawn(async move {
        while let Some(inc) = ep.accept().await {
            let Some(hub) = hub.upgrade() else { break };
            tokio::spawn(async move {
                let Ok(conn) = inc.await else { return };
                session::run(hub, conn).await;
            });
        }
    });
}

/// `builder` listening on loopback (IPv4 and IPv6) only. iroh's default binds `0.0.0.0` and `[::]`,
/// which the macOS application firewall asks about; a phone on the same machine needs nothing more.
/// The port mapper (UPnP, PCP, NAT-PMP) is off: it would ask the router to open a public port for a
/// socket nothing outside can reach.
pub(crate) fn loopback_only(
    builder: iroh::endpoint::Builder,
) -> Result<iroh::endpoint::Builder, String> {
    loopback_on(builder, (0, 0))
}

fn loopback_on(
    builder: iroh::endpoint::Builder,
    (v4, v6): (u16, u16),
) -> Result<iroh::endpoint::Builder, String> {
    builder
        .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, v4))
        .and_then(|b| b.bind_addr((std::net::Ipv6Addr::LOCALHOST, v6)))
        .map_err(|e| format!("mobile gateway: {e}"))
}

/// How long the ports of the last run are waited for; then the gateway takes any others.
const LET_GO: std::time::Duration = std::time::Duration::from_secs(2);

impl Mobile {
    /// A bound gateway endpoint on these IPv4 and IPv6 ports (0: any).
    async fn bind(&self, (v4, v6): (u16, u16)) -> Result<Endpoint, String> {
        let mut builder = if self.relay {
            Endpoint::builder(iroh::endpoint::presets::N0)
        } else {
            Endpoint::builder(iroh::endpoint::presets::Minimal)
        }
        .secret_key(self.key.clone())
        .alpns(vec![ALPN.to_vec()]);
        if self.loopback {
            builder = loopback_on(builder, (v4, v6))?;
        } else if v4 != 0 {
            // Unspecified addresses replace iroh's own two; a machine without IPv6 still binds.
            let optional = iroh::endpoint::BindOpts::default().set_is_required(false);
            builder = builder
                .bind_addr((std::net::Ipv4Addr::UNSPECIFIED, v4))
                .and_then(|b| {
                    b.bind_addr_with_opts((std::net::Ipv6Addr::UNSPECIFIED, v6), optional)
                })
                .map_err(|e| format!("mobile gateway: {e}"))?;
        }
        builder
            .bind()
            .await
            .map_err(|e| format!("mobile gateway: {e}"))
    }

    /// On the ports of the last run. Whoever had them may still be letting go (its connections drain), and on another
    /// port a computer that knows only this address is lost: they are asked for again for [`LET_GO`].
    async fn bind_again(&self, ports: (u16, u16)) -> Option<Endpoint> {
        let until = tokio::time::Instant::now() + LET_GO;
        loop {
            if let Ok(ep) = self.bind(ports).await {
                return Some(ep);
            }
            if tokio::time::Instant::now() >= until {
                return None;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    /// Bind the iroh endpoint (once) and accept phones until the process exits.
    pub(crate) async fn ensure_endpoint(self: &Arc<Self>) -> Result<(), String> {
        let _one = self.binding.lock().await;
        if self.endpoint.lock().is_some() {
            return Ok(());
        }
        // The ports of the last run first (IPv4, IPv6): a phone still holding the dead connection sends a new dial
        // there (iroh keeps the path it had), and its pairing hints name them. Taken: any others.
        let saved = mobile_dir(&self.dir).join("ports");
        // tree-access: hostd's own file (`<dir>/mobile/ports`)
        let had = std::fs::read_to_string(&saved).ok().and_then(|t| {
            let (v4, v6) = t.trim().split_once(' ')?;
            Some((v4.parse().ok()?, v6.parse().ok()?))
        });
        let ep = match had {
            Some(ports) => match self.bind_again(ports).await {
                Some(ep) => ep,
                None => self.bind((0, 0)).await?,
            },
            None => self.bind((0, 0)).await?,
        };
        let sockets = ep.bound_sockets();
        let port = |v4: bool| sockets.iter().find(|a| a.is_ipv4() == v4).map(|a| a.port());
        let ports = format!("{} {}", port(true).unwrap_or(0), port(false).unwrap_or(0));
        if let Err(e) = paths::write_private(&saved, ports.as_bytes()) {
            // i18n-ignore: log
            eprintln!("hostd: mobile: saving the ports: {e}");
        }
        *self.endpoint.lock() = Some(ep.clone());
        accept_phones(ep, self.hub.get().cloned().unwrap_or_default());
        Ok(())
    }

    /// Tells every phone that this hostd is going (it stops, or a successor took over), so they dial again now
    /// instead of after QUIC's idle timeout. A process that just ends says nothing. True when the gateway was bound.
    pub(crate) async fn close(&self) -> bool {
        let ep = self.endpoint.lock().take();
        let Some(ep) = ep else {
            return false;
        };
        // Bounded: a phone out of reach must not hold the daemon (or its successor) up.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), ep.close()).await;
        true
    }
}
