# Glance

Hold Stile’s Mod key to see the workspaces assigned to each monitor and a compact status panel in its bottom-left corner. Release Mod to hide every panel. Windows keep their focus and size, and clicks pass through the panel.

Glance shows the local time and date, disk space on `/`, memory, one-minute load, network link speed and output volume. Disk and memory read as free/total GiB. For example, `400/512 GiB` means 400 GiB available and 112 GiB used. The colored segment on the left shows used capacity and the gray remainder shows available capacity.

The Tailscale mark sits beside the machine’s hostname. Its four foreground dots are white when connected and red when disconnected. All nine dots are gray when status is unavailable. On Wi-Fi, the network name appears below the link speed. Glance samples status each time the panel appears.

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

## Verify

Run `scripts/all-checks.sh` for formatting, production size, Clippy and tests. To inspect the actual panel at 1× and 2× without a compositor:

```sh
GLANCE_SCREENSHOT_DIR=target/screenshots scripts/all-checks.sh
```

CI also runs Glance in a two-output headless River session. To run that check locally, install River, Stile, grim, foot and wtype and set `GLANCE_TEST_RIVER=1` when running `scripts/all-checks.sh`.

See the [proposal and reference designs](docs/proposal.md), [manifesto](manifesto.md) and [contributor guidelines](AGENTS.md).
