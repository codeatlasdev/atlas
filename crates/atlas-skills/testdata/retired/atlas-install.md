---
name: atlas-install
description: Install and update the atlas CLI on any CodeAtlas developer machine
version: 1.0.0
requires: atlas >= 0.2.0
---

# atlas install

The `atlas` binary is self-hosting — it installs and updates itself.

## First install

Requires `gh` CLI authenticated with `codeatlasdev` org access.

```bash
# macOS Apple Silicon
gh release download --repo codeatlasdev/atlas \
  --pattern "atlas-*-aarch64-apple-darwin.tar.gz" --dir /tmp/atlas-dl --clobber
tar xzf /tmp/atlas-dl/atlas-*.tar.gz -C /tmp/atlas-dl
/tmp/atlas-dl/atlas install
```

```bash
# macOS Intel
gh release download --repo codeatlasdev/atlas \
  --pattern "atlas-*-x86_64-apple-darwin.tar.gz" --dir /tmp/atlas-dl --clobber
tar xzf /tmp/atlas-dl/atlas-*.tar.gz -C /tmp/atlas-dl
/tmp/atlas-dl/atlas install
```

`atlas install` copies the binary to `~/.atlas/bin` and configures PATH in every detected shell (fish → `~/.config/fish/conf.d/atlas.fish`, zsh → `~/.zshenv`, bash → `~/.bashrc`).

## Update

```bash
atlas update          # download and install latest
atlas update --check  # check without installing
```

Atlas checks for updates automatically once per day and shows a notice after any command when a newer version is available.

## Custom install directory

```bash
atlas install --dir /usr/local/bin   # install to a custom path
```
