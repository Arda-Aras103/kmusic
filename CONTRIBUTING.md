# Contributing to KMusic

Thanks for your interest in contributing to **KMusic**! Bug reports, distro packaging help, UI/UX refinements, and code PRs are all welcome.

## Development Setup

1. Install the Rust toolchain and system build dependencies listed in [README.md](README.md#build-from-source--full-kde-integration).
2. Clone your fork and build:
   ```bash
   cargo build
   cargo run
   ```

## Before Opening a Pull Request

Run the same checks enforced by CI:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Guidelines

- Keep PRs focused on a single bugfix or feature.
- Add unit tests for parsing, queue, vault, or audio logic changes whenever possible.
- For larger UI or architecture changes, open an issue first to align on the design.
- Keep memory footprint and Wayland/PipeWire responsiveness in mind (avoid unnecessary background polling or heavy dependencies).
