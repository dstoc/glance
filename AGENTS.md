# Glance agent guidelines

Read manifesto.md and docs/proposal.md before substantial changes. Keep Glance small and responsive. Aim for roughly 2,000 production Rust lines. Pin the Rust toolchain and commit Cargo.lock.

## Workflow

- Use Conventional Commits for commit subjects and PR titles. Example: `fix: keep the visible workspace highlighted after a monitor swap`.
- Update affected examples and documentation in the same change.

## Checks

- Run `scripts/all-checks.sh` before opening or updating a PR. CI runs the same script.
- The script checks rustfmt, reports production Rust line count, runs Clippy on all targets with warnings denied, and runs the locked test suite, including headless render tests as they are added. Any failed check exits nonzero.

## Render tests and visual review

- When adding the renderer, include render tests in the default Cargo test suite. Exercise the production panel renderer with fixed inputs for workspaces, metrics, time, font and output scale. Tests must run without a desktop session or live status providers.
- Cover distinct workspace allocations on two monitors, a visible empty workspace, long labels, unavailable metrics and scaled output. Assert layout bounds and the visible workspace highlight.
- Support `GLANCE_SCREENSHOT_DIR=target/screenshots scripts/all-checks.sh` to write a PNG for each render case. Give each file a stable name identifying the case, output and scale.
- For any change to panel appearance or layout, generate fresh screenshots and open the affected PNGs. Compare the captures with the approved panel mock. Check row order, meter colors, alignment, legibility, clipping and the workspace highlight. Fix defects, regenerate and inspect again. In the PR, name the cases reviewed and record what you observed.
- Keep generated captures under target/. Use a headless compositor integration test for behavior that depends on Wayland, such as panel anchoring and focus.
