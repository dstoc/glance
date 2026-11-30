# The Glance manifesto

- **Appear on demand.** Hold Mod to see the desktop at a glance. Release it and the panel disappears, even if a status query is still running.
- **Leave the desktop alone.** Preserve keyboard focus, pointer input and window geometry. Stile owns workspace policy.
- **Show what belongs here.** Each monitor shows its allocated workspaces and highlights the visible one. Use the same compact layout and fixed status items everywhere.
- **Do the work when visible.** One Stile subscription serves the whole session. Stop rendering and polling status while hidden.
- **Let each metric fail independently.** An unavailable value gets a dash. The other values and the workspace list remain useful.
- **Keep it small.** Aim for roughly 2,000 handwritten production Rust lines. Add a dependency when it buys enough simplicity to justify it.
