# The "server" of scripts/crew-e2e.sh: a plain Ubuntu 24.04 with systemd as PID 1 and sshd, the way a fresh
# VPS looks before `atlas crew install` (sudo, curl, tar, git, nftables, an admin user with passwordless sudo).
# Nothing of Atlas is in it; the install puts everything there over ssh. Node: a JIT engine the agents' tools
# (npm, vite, tsc) run on, to prove the helper's unit does not break it (MemoryDenyWriteExecute= would), and what the
# capture runner (the stand-in, and the real one with Playwright's Chromium) runs on. It is the official tarball, not
# Ubuntu's `nodejs`: that one is Node 18 and the pinned Playwright needs 20 or newer (`atlas crew browsers install` refuses
# the older one, like on a real server). `iproute2`: the egress checks give the server two more addresses (`ip addr add`).
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive container=docker
ARG NODE_VERSION=22.24.0
ARG NODE_SHA256_X64=041b90ba23e6cdf953295aa9eb437e4eba1e161eb492d52b63c1860ae428a463
ARG NODE_SHA256_ARM64=c43161714546e5d65752727747aa2cec49248b03429bc26d406a8c1b097cee85

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      systemd systemd-sysv dbus openssh-server sudo curl ca-certificates tar git gawk passwd procps nftables iproute2 \
 # The apt lists stay, like on a VPS: `playwright install-deps --dry-run` (atlas crew browsers install) runs
 # `apt-get install -s` and fails with 'Unable to locate package' without them.
 # Node from nodejs.org, checked against a hash written here, for the architecture the image is built on.
 && case "$(dpkg --print-architecture)" in \
      amd64) node_arch=x64; node_sha=$NODE_SHA256_X64 ;; \
      arm64) node_arch=arm64; node_sha=$NODE_SHA256_ARM64 ;; \
      *) echo "no Node for $(dpkg --print-architecture)" >&2; exit 1 ;; \
    esac \
 && curl -fsSL -o /tmp/node.tgz "https://nodejs.org/dist/v$NODE_VERSION/node-v$NODE_VERSION-linux-$node_arch.tar.gz" \
 && echo "$node_sha  /tmp/node.tgz" | sha256sum -c - \
 && tar -xzf /tmp/node.tgz -C /usr/local --strip-components=1 --no-same-owner \
 && rm /tmp/node.tgz \
 # Units a container has no use for, or that stall its boot.
 && systemctl mask getty.target console-getty.service systemd-logind.service systemd-udevd.service \
      systemd-udev-trigger.service systemd-timesyncd.service apt-daily.timer apt-daily-upgrade.timer \
 && systemctl enable ssh \
 && useradd --create-home --shell /bin/bash deploy \
 && echo 'deploy ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/deploy \
 && chmod 0440 /etc/sudoers.d/deploy \
 && install -d -m 0700 -o deploy -g deploy /home/deploy/.ssh \
 && mkdir -p /run/sshd

STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
