# Glance

Hold Stile’s Mod key to see the workspaces assigned to each monitor and a compact status panel in its bottom-left corner. The panel fades in over 200 ms with a quick start and fades out over 200 ms on release. Pressing Mod again during dismissal smoothly reverses the fade. Windows keep their focus and size, and clicks pass through the panel.

Glance shows the local time and date, disk space on `/`, memory, one-minute load, network link speed and output volume. Disk and memory show used/total GiB. For example, `400/512 GiB` means 400 GiB used and 112 GiB free. The colored segment fills 78% of the bar from the left, leaving the free share in gray on the right.

On devices with a system battery, the Battery row below Load shows the current charge. A lightning bolt marks charging. The time beside the percentage estimates time to full while charging or time to empty while discharging. When no estimate is available, the row shows just the percentage.

The white-and-gray Tailscale mark sits beside the machine’s hostname. A red diagonal slash across the mark indicates a disconnected client. If status is unavailable, a dash appears beside the hostname. On Wi-Fi, the network name appears below the link speed. Glance samples status each time the panel appears.

## Window focus

When focus moves to a different window, a wide blue halo brightens just outside its border and fades in place over 300 ms. The window contents stay clear. This also works when focus follows the pointer, with Mod released. If focus changes again, the previous halo fades over 40 ms as the new one appears. The overlay passes pointer input through to the desktop.

The effect uses a transparent Vulkan surface. Install the Vulkan driver for your GPU to see it. The status panel runs independently of GPU effect support.

## Run

Use River with [Stile](https://github.com/dstoc/stile) v0.1.1 or later. Glance runs as an ordinary Wayland client and finds Stile through the `stile` executable on your `PATH`.

Build with the pinned Rust toolchain, pkg-config and the Cairo development files. Install DejaVu Sans for the panel font. From the repository root, run:

```sh
cargo install --locked --path .
glance
```

To start Glance automatically, add the command to the existing startup list in Stile’s configuration:

```toml
[session]
exec = [["glance"]]
```

Glance reconnects automatically if Stile restarts. If you hold Mod through a Stile v0.1.1 restart, release and press it again so the new window manager sees the key.

Wi-Fi details use `iw`, Tailscale status uses `tailscale`, and the default sink’s volume uses WirePlumber’s `wpctl`. These optional probes use GNU `timeout`. Ethernet link speed, disk, memory and load use Linux system interfaces directly.

## Shader settings

Glance reads `$XDG_CONFIG_HOME/glance/config.toml` or `~/.config/glance/config.toml`. Use
`glance --config PATH` to select a different file. Resolve relative shader paths from the
config directory.

```toml
[background]
shader = "shaders/ink.wgsl"
max_fps = 20
speed = 0.1

[focus_effect]
duration_ms = 300
# shader = "shaders/focus-halo.wgsl"
```

Copy [Ink](examples/shaders/ink.wgsl), [Rain](examples/shaders/rain.wgsl),
[Mist](examples/shaders/mist.wgsl), or [Tide](examples/shaders/tide.wgsl) into your
config’s `shaders` directory. Omit `[background]` to disable the wallpaper. Set
`speed = 0` for a still. The per-output animation follows Wayland frame callbacks,
and `max_fps` caps the rate of GPU submissions. The background covers the whole
output without taking input or reserving screen space.

A wallpaper file provides
`fn shade(uv: vec2f, resolution: vec2f, time: f32) -> vec3f`. Glance supplies
normalized UV coordinates with Y up, the physical buffer size in pixels, and
animation time in seconds multiplied by `speed`.

The focus effect defaults to the built-in halo. Set `[focus_effect].shader` to replace
its fragment shader. Use [the built-in WGSL](src/focus-pulse.wgsl) as a template for
`fs_main` and its `Frame` uniform. The window geometry uses logical output pixels.
The active wave’s age runs from 0 to 1 over `duration_ms`, a positive integer
that applies to both shaders. A pulse keeps the duration it started with, and the
previous wave fades for 40 ms on interruption. Glance supplies the vertex stage.

Saving a shader reloads it after validation. A failed reload keeps the last valid
shader, while an invalid startup override uses the built-in halo for focus or
leaves the wallpaper unmapped. Saving the TOML applies new settings, and
removing the focus shader setting selects the built-in halo again.

To try the effects in a browser, run `python3 -m http.server 8000` from the
repository root and open [the shader preview](http://localhost:8000/examples/preview.html)
in a browser with WebGPU.

## Verify

Run `scripts/all-checks.sh` for formatting, production size, Clippy and tests. To inspect the actual panel at 1× and 2× without a compositor:

```sh
GLANCE_SCREENSHOT_DIR=target/screenshots scripts/all-checks.sh
```

CI also runs Glance in a two-output headless River session. To run that check locally, install River, Stile, grim, foot and wtype and set `GLANCE_TEST_RIVER=1` when running `scripts/all-checks.sh`.

Set `GLANCE_TEST_GPU=1` to require the focus pulse and wallpaper checks. A Vulkan driver such as Mesa Lavapipe supports headless rendering. With `GLANCE_SCREENSHOT_DIR` set, the shader test saves frames every 20 ms. The River test also saves a screenshot of each output during a focus change and uses Python Pillow to encode those captures.

See the [proposal and reference designs](docs/proposal.md), [manifesto](manifesto.md) and [contributor guidelines](AGENTS.md).
