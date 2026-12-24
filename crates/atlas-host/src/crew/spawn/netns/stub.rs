use std::io;
use std::os::fd::OwnedFd;

use super::{NetAddr, Resolvers};

/// Network namespaces are Linux's: elsewhere a crew server has no isolation to put them in.
#[derive(Default)]
pub struct Namespaces;

impl Namespaces {
    pub fn adopt(&self, _user: &str, _fd: OwnedFd) {}

    pub fn adopt_recovered(&self) {}
    pub fn ensure(&self, _user: &str, _addr: &NetAddr, _res: &Resolvers) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn fd(&self, _user: &str) -> io::Result<OwnedFd> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn remove(&self, _user: &str, _addr: Option<&NetAddr>) -> io::Result<()> {
        Ok(())
    }
    pub fn set_upstream(&self, _upstream: Vec<std::net::Ipv4Addr>) {}
}
