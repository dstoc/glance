# Proposal: Glance status overlay for Stile

## Motivation

Before switching workspaces, a Stile user wants to see which workspaces belong to each monitor. Holding Mod is a natural moment to show that information alongside machine status. Releasing it should return the full desktop to view.

## Problem statement

Each output has its own visible workspace. A client that tracks only global focus misses changes such as a window moving to a hidden workspace or a monitor disconnecting. The overlay needs a complete view on startup and ordered updates after that. Looking up system status must also leave Mod press and release responsive.

## Proposal

Run Glance as a separate Rust process for the session. It shares one Stile CLI subscription across all monitors and shows a panel on each active output while the configured Mod key is held.

### Fixed panel layout

Glance uses one built-in layout on every active monitor. Place a compact, dark, rounded panel in the bottom-left corner. The header shows that monitor’s allocated workspaces in numeric order on the left and the local time on the right. Mark the visible workspace with a light rounded tile, including when it is empty. The five numbers in the mock illustrate one monitor’s allocation.

Below the divider, align the Disk, Mem and Load rows in that order. Display disk and memory as used/total GiB. Fill the left side of each meter with the used share in green for disk and blue for memory. The gray remainder on the right shows available capacity. The purple load meter shows one-minute load relative to CPU capacity.

If the device has a system battery, add one row below Load. Label it Battery in both states and fill the pastel yellow-green meter to the current charge level. Draw a lightning bolt inside the battery icon while charging and a level indicator while discharging. Show the percentage followed by the estimated time to full or empty, for example `78% · 3h 20m`. Omit the time when no estimate is available. Devices without a system battery keep the three-row layout.

The footer shows negotiated link speed, the Tailscale mark beside the local hostname, and output volume or mute, separated by vertical rules. Draw the middle row and bottom-center dot of the Tailscale mark in white and the other five dots in gray. When disconnected, draw a red diagonal slash across the mark. If status is unavailable, show a dash beside the hostname. Set the local date beneath the footer at the lower right.

### Original layout references

![Approved Glance panel design](glance-panel.png)

On Wi-Fi, show the wireless icon beside the negotiated link speed and the network name on a second line. These early mockups show the panel layout. The capacity labels, meters and Tailscale treatment follow the updated design above.

![Glance with Wi-Fi connected and Tailscale disconnected](glance-panel-wifi.png)

### Stile subscription

Start one long-lived `stile subscribe workspace output modifiers lock passthrough focus` child process and read newline-delimited JSON from stdout. The CLI handles socket discovery. The initial `snapshot` supplies everything Glance needs from Stile, including whether Mod is already held. The subscription contract is described in [Stile PR 6](https://github.com/dstoc/stile/pull/6).

Keep the latest workspace and output lists. Match workspace rows to outputs by connector name, highlight `visible`, and omit parked rows whose `output` is null. Replace each list when its event arrives. Process every event in stream order, including events that share a revision. Reconcile panels as outputs appear and disappear.

Show the panels when `(active_modifiers & mod_mask) != 0` and the session is unlocked with shortcut passthrough off. Recompute visibility on modifier, lock and passthrough events so a Stile config reload or a lock while Mod is held takes effect. If the stream closes, hide every panel, restart the child with a short backoff, and rebuild from its next snapshot.

### Focus pulse

A focus change starts a 300 ms shader animation on a separate, click-through surface covering the focused output. A stationary blue halo brightens and fades along the outside of the focused window’s rounded border. The halo uses the preview’s 12× width and 0% travel. The focused window’s interior stays clear even when the previous window’s halo overlaps it. The initial snapshot and repeated notifications for the same window are silent. Glance looks up the focused window’s rectangle asynchronously and matches the reply to the latest focus change and Stile instance.

On interruption, freeze the old wave and fade it out over 40 ms. Start the next wave as soon as its geometry arrives. Keep one active wave and one fading tail across all outputs. Lock, shortcut passthrough and loss of the Stile connection cancel pending effects. Mod controls the status panel independently.

### Rendering and status collection

Use a Wayland layer-shell surface for each displayed panel. Anchor it to the bottom and left edges with a small margin, reserve zero screen space, request no keyboard focus, and use an empty input region so clicks reach the window underneath. Stile continues to own focus, workspace policy and modifier tracking.

Begin fading the entire panel in on Mod press and out on release. Use a 200 ms cubic ease-out for the reveal and its reverse for dismissal. A key change during a fade retraces it from the current opacity. Stop collecting status on release and retain the current frame until dismissal ends. Lock, shortcut passthrough and subscription loss clear the panel immediately. Refresh system values asynchronously on reveal and update the clock while visible. Read link speed for the interface carrying the default route, total and free filesystem blocks for `/`, one-minute load average, and Linux `MemTotal` and `MemAvailable`. For disk, subtract free blocks from total blocks. For memory, subtract available memory from total memory. Query Tailscale and the default audio sink independently. Show an unavailable value as a dash. A slow or missing status provider must never delay showing or hiding the panel. Stop status timers while hidden.

## Non-goals

A Glance configuration file, selectable items or layouts, live upload and download rates, continuous polling of system metrics while hidden, and an interactive workspace switcher are outside the first version. Workspace assignment and keyboard bindings remain Stile’s responsibility.

## Suggested implementation shape

Build the subscription reader and workspace grouping first, then connect them to layer-shell on two outputs. Add the status readers once workspace changes, Mod release and reconnect work end to end.

## Verification

- Hold Mod before starting Glance, then release it. Both panels should follow the key state without a second press, focus change or window resize.

- Send a window to a hidden workspace, close its last window, and swap the monitors’ visible workspaces. Each panel should show the correct list after every operation.

- Disable and re-enable a monitor, then restart Stile. Panels should disappear and return on the correct connectors without stale workspaces or duplicate subscriptions.

- Delay the Tailscale query and mute the audio sink. The workspace line should appear immediately, mute should be visible, and releasing Mod should start both panels’ fade-out immediately.

- Render both network layouts with fixed inputs. In the Wi-Fi fixture, check the speed above the SSID and the red slash across the disconnected Tailscale mark. In the Ethernet fixture, check the single-line speed and the plain white-and-gray connected mark. Verify each capacity meter’s colored fraction matches the fraction in its used/total label.

## Success criteria

- Each active output shows exactly its allocated workspaces and highlights its visible workspace, including when empty.

- Mod release starts the fade-out immediately, including while a status request is pending. Panels disappear within 200 ms. Focus and window geometry are preserved.

- After a Stile restart or output change, the panels match the latest snapshot and events using one live subscription.

- System status is collected on reveal. While hidden, Glance runs no status polling timers.
