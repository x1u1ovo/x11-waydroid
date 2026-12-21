## `waydroid-display-rs` in Rust

![waydroid-display-rs report card](card.svg)

| | |
| --- | --- |
| Unit | `tools/helpers/display.py` (Python) |
| Comparison | exact |
| Recorded cases matched | 40 / 40 |
| Speedup, call included | 1.3x slower (geometric mean) |
| Fallback to the original | 0.0% (0 of 40 recorded cases) |
| Switched on | off |
| End state | not chosen |

| Function | Cases | Original per call | Rust per call | Speedup |
| --- | ---: | ---: | ---: | ---: |
| `session_wayland_display` | 6 | 375 ns | 1.4 µs | 3.6x slower |
| `wayland_socket_path` | 8 | 1.4 µs | 878 ns | 1.6x |
| `weston_command` | 4 | 891 ns | 2.0 µs | 2.3x slower |
| `plan_session_display` | 16 | 2.2 µs | 2.2 µs | 1.0x slower |
| `display_size` | 6 | 1.4 µs | 1.1 µs | 1.3x |

Measured with `rust-anything report` on Intel(R) Core(TM) i7-7700 CPU @ 3.60GHz, 8 cores, Linux: `diff` replays every recorded case, `bench` times them on both sides as callers call them. Reproduce: `rust-anything diff` and `rust-anything bench` in the crate folder.
