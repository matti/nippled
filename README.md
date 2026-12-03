# nippled

Dynamic TrackPoint button zone daemon for ThinkPads with Sensel haptic touchpads on Linux.

Keeps the entire glass touchpad surface active edge-to-edge for scrolling and gestures, and automatically enables the top TrackPoint button strip whenever you use the TrackPoint nub.

---

## The Problem

On ThinkPads with a Sensel haptic touchpad (such as the ThinkPad X1 Carbon Gen 12/13/14, Z13/Z16, and P1 Gen 7), the top ~12-15 mm of the glass surface is reserved in firmware as virtual Left / Middle / Right TrackPoint buttons. While this zone is enabled, Sensel's firmware suppresses multitouch contacts inside that top strip before events ever reach Linux.

When you scroll **up** (two-finger swipe downward), your longer middle finger naturally lands inside the top button strip while your index finger lands below it:

```text
  Default firmware state (HID Feature Report ID 3 = 1)
  +---------------------------------------------------+  0 mm
  |    [ L ]   |   [ M ]   |   [ R ]   <- TrackPoint  |
  |                (X)                 <- middle      |  dead zone for
  + - - - - - - - - - - - - - - - - - -   finger      +  ~15 mm  touchpad!
  |         (1)      |                    ignored     |
  |          |       v                                |
  |          v      (2)  <- 2nd finger only appears   |
  |                          after ~5-12 mm of motion |
  |                                                   |
  +---------------------------------------------------+  76 mm

  What Linux sees:
    1. First 5-12 mm: 1-finger POINTER_MOTION (cursor jumps down, no scroll!)
    2. Last 1-4 frames: POINTER_SCROLL_FINGER finally starts
    3. Finger lifts early: FINGER_SWITCH_TIMEOUT (+107 ms stall, kills inertia)
```

Scrolling **down** (two-finger swipe upward) starts in the middle of the pad, so both fingers register immediately and it works fine. Scrolling **up** randomly fails to start or cuts off abruptly.

---

## The Fix

Sensel's I2C-HID firmware (`Vendor 0x2C2F`) exposes a 1-byte vendor feature register (**Feature Report ID `3`**, Usage Page `0xFF00`) on `/dev/hidrawX` that toggles the top TrackPoint button strip at runtime:

| Mode | Feature Report `ID 3` | Top ~15 mm strip | Touchpad `min_Y` |
| :--- | :---: | :--- | :--- |
| **Touchpad** | `0` | Full multitouch touchpad | `0` (`0.0 mm` from top edge) |
| **TrackPoint** | `1` | Left / Middle / Right TrackPoint buttons | Suppressed (`0` touchpad events) |

```text
  With nippled in Touchpad mode (ID 3 = 0)        With nippled in TrackPoint mode (ID 3 = 1)
  +---------------------------------------+       +---------------------------------------+
  |            (2)                        |       |   [  L  ]  |  [  M  ]  |  [  R  ]     |
  |       (1)   |   both fingers register |       +---------------------------------------+
  |        |    v   from 0.0 mm, smooth   |       |                                       |
  |        v        scroll immediately    |       |   Touching here switches back to      |
  |                                       |       |   Touchpad mode (ID 3 = 0)            |
  +---------------------------------------+       +---------------------------------------+
```

Instead of an arbitrary timeout, `nippled` switches purely on intent:

```mermaid
stateDiagram-v2
    [*] --> Touchpad : startup (ID 3 = 0)

    Touchpad --> TrackPoint : TrackPoint motion or button\n(sets ID 3 = 1)
    TrackPoint --> TrackPoint : TrackPoint motion or L/M/R buttons\n(stays on indefinitely)
    TrackPoint --> Touchpad : Touchpad contact\n(no button held, >250 ms after nub)\n(sets ID 3 = 0)
```

1. **Startup:** sets `ID 3 = 0` so the whole glass surface works as a touchpad.
2. **Touch the TrackPoint nub:** sets `ID 3 = 1` immediately (< 1 ms over I2C-HID). The top TrackPoint buttons stay active **indefinitely** as long as you are using the nub or its buttons.
3. **Touch the touchpad:** sets `ID 3 = 0` as soon as you touch the touchpad surface below the button strip (ignoring accidental palm/thumb brushes while a TrackPoint button is held or within 250 ms of TrackPoint motion).
4. **Suspend / Resume:** detects wall-clock jumps and re-applies the current mode to firmware (Sensel resets volatile HID features on sleep).
5. **Clean exit (`SIGINT` / `SIGTERM`):** restores `ID 3 = 1` so TrackPoint buttons work normally if the daemon is stopped.

---

## Install

Requires a Rust toolchain (edition 2024). Only dependency is `libc` (~530 KB static-ish release binary).

```sh
cargo build --release
./install.sh
```

`install.sh` performs three steps:
1. Installs the binary to `~/.local/bin/nippled`.
2. Installs `/etc/udev/rules.d/99-nippled-sensel.rules` granting the `input` group `0660` access to Sensel (`2c2f`) `hidraw` devices (no root daemon needed).
3. Installs and enables the `nippled.service` user unit (`systemctl --user enable --now nippled.service`).

Verify everything is wired up:

```sh
nippled status
```

Example output:

```text
HID device:   /dev/hidraw1 (SNSL0035:00 2C2F:0035 / 0018:00002C2F:00000035)
TrackPoint:   /dev/input/event4 (TPPS/2 Synaptics TrackPoint)
Touchpad:     /dev/input/event7 (SNSL0035:00 2C2F:0035 Touchpad)
Zone state:   touchpad (top zone off) (ID 3 = 0)
Permissions:  ok
```

---

## Commands & Options

```sh
nippled run             # Run daemon (default: switches back to touchpad on first touch)
nippled run -v          # Run in foreground and log every mode transition
nippled run --on-lift   # Switch back to touchpad mode on finger lift instead of touch
nippled status          # Check detected devices, permissions, and current zone state
nippled dump            # Read and display Sensel HID feature registers
nippled set off         # Manually disable top TrackPoint button strip (ID 3 = 0)
nippled set on          # Manually enable top TrackPoint button strip (ID 3 = 1)
```

| Option | Default | Description |
| :--- | :--- | :--- |
| `--on-lift` | off | Wait until finger lifts off the touchpad before setting `ID 3 = 0` |
| `--grace-ms <MS>` | `250` | Ignore touchpad touches within `<MS>` of TrackPoint movement |
| `--report-id <ID>` | `3` | Override the Sensel vendor HID Feature Report ID |
| `--hidraw <PATH>` | auto | Override auto-detected `/dev/hidrawX` node |
| `--no-restore` | off | Do not re-enable `ID 3 = 1` when exiting |
| `-v`, `--verbose` | off | Print mode transitions to stdout |

---

## Hardware Compatibility

- **Confirmed working:** ThinkPad X1 Carbon Gen 14 (`SNSL0035:00 2C2F:0035`) on Fedora 45 / GNOME Wayland (Linux 7.3).
- **Likely compatible:** Other ThinkPads with Sensel haptic touchpads (`Vendor 0x2C2F`, e.g. X1 Carbon Gen 12/13, Z13/Z16, P1 Gen 7). Run `sudo nippled dump` to check whether Feature Report ID `3` reads back `1` on your hardware.

---

## Architecture & Development

- `src/state.rs`: Pure, hardware-free state machine (`Controller::handle`) with unit tests covering mode transitions, held TrackPoint buttons, grace windows, `--on-lift`, and suspend/resume.
- `src/hid.rs`: Sensel `hidraw` auto-discovery and `HIDIOCGFEATURE` / `HIDIOCSFEATURE` wrappers.
- `src/evdev.rs`: TrackPoint + Touchpad `evdev` discovery and non-blocking `poll()` reader.
- `src/main.rs`: CLI, signal handling, suspend/resume detection, and hidraw reopen-on-error.

Run the full check suite:

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

## License

MIT
