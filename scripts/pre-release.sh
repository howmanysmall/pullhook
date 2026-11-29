#!/usr/bin/env bash
# Pre-release verification script for cargo-release.
#
# This script is run by cargo-release BEFORE the version bump, commit, and tag.
# It MUST NOT modify files; it only verifies that the project is ready to release.

set -euo pipefail

echo "Running every hk check (formatting, clippy, cargo-deny, cargo-audit, cargo-shear, lints)..."
mise x -- hk check --all

echo "Running the tests..."
mise run rust:test

echo "Checking the generated release workflow..."
mise run dist:check

echo "All pre-release checks passed."
