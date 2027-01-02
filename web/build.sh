#!/bin/sh
# Builds the web UI into assets/web, from where it becomes part of the
# program at the next `cargo build`. Commit the result with your change.
set -e
cd "$(dirname "$0")"
trunk build --release --cargo-profile web --dist ../assets/web
