#!/bin/sh
set -eu
if ! command -v cargo >/dev/null 2>&1; then
  echo 'Error: cargo/rustc not found. On Gentoo, install dev-lang/rust or dev-lang/rust-bin.' >&2
  exit 1
fi
cd "$(dirname "$0")"
cargo test
cargo build --release
mkdir -p "${HOME}/.local/bin"
install -m 755 target/release/epoxite "${HOME}/.local/bin/epoxite"
echo "Installed ${HOME}/.local/bin/epoxite"
case ":${PATH}:" in
  *":${HOME}/.local/bin:"*) ;;
  *) echo 'Add to your shell profile: export PATH="$HOME/.local/bin:$PATH"';;
esac
