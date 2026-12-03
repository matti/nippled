# nippled

- Rust CLI and evdev/hidraw daemon (edition 2024) for Sensel haptic touchpads on Linux.
- Only dependency is `libc` for fast builds and zero ABI coupling.
- All mode-switching logic lives in the pure state machine `src/state.rs` (`Controller::handle`) so transitions, grace windows, held buttons, `--on-lift`, and suspend/resume are unit-tested without hardware.
- User-facing CLI output is in English. No em/en dashes in code or docs.
- Gate: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`.
