"""Test the built Glance binary on two isolated headless River outputs.

Usage: python3 tests/headless.py target/debug/glance
Requires River 0.5, Stile with workspace/output subscriptions, grim, foot and wtype.
Set GLANCE_TEST_GPU=1 to check focus-pulse pixels with a Vulkan adapter (Mesa lavapipe works).
"""
import json
from io import BytesIO
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


def eventually(description, probe, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = probe()
        if result:
            return result
        time.sleep(0.05)
    raise AssertionError(f"timed out waiting for {description}")


def test_panel(glance, runtime):
    env = os.environ.copy()
    for name in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "STILE_SOCKET"):
        env.pop(name, None)
    env.update(XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(runtime),
               WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_HEADLESS_OUTPUTS="2")
    children = []

    def start(*args, **kw):
        proc = subprocess.Popen(args, env=env, start_new_session=True, **kw)
        children.append(proc)
        return proc

    def command(*args):
        return subprocess.check_output(args, env=env, timeout=5)

    def stile(*args):
        return json.loads(command("stile", *args))["result"]

    def frame(output):
        return command("grim", "-t", "ppm", "-o", output, "-")

    def focus_pulses(outputs):
        # Put one stationary, cursorless monochrome window on each output. Blue pixels
        # must come from Glance, and the unchanged desktop is an exact cleanup oracle.
        clients = []
        for output in stile("get", "outputs"):
            workspace = output["visible_workspace"]
            stile("workspace", str(workspace))
            start("foot", "--config=/dev/null", "sh", "-c",
                  "printf '\\033[?25l'; exec sleep 3600")

            def new_window():
                return next((w["id"] for w in stile("get", "windows")
                             if w["workspace"] == workspace and w["id"] not in clients), None)

            wid = eventually("new terminal", new_window)
            clients.append(wid)
            stile("floating", "on", "--window", wid)
            area = output["usable_rect"]
            stile("window", "geometry", "--window", wid, "--json",
                  json.dumps({"x": area["x"] + 100, "y": area["y"] + 100,
                              "width": 360, "height": 240}))

        def has_wave(image):
            rgb = image.split(b"\n", 3)[3]
            return any(b > 50 and b > r + 25 for r, b in zip(rgb[::123], rgb[2::123]))

        def quiet(output):
            image = frame(output)
            return None if has_wave(image) else image

        assert len(clients) == len(outputs) == 2
        assert not stile("get", "state")["active_modifiers"]
        # Allow the focus/resize events caused by fixture creation to settle first.
        time.sleep(0.5)
        before = {output: eventually("idle desktop", lambda: quiet(output)) for output in outputs}

        def observe(output):
            deadline = time.monotonic() + 0.65
            while time.monotonic() < deadline:
                image = frame(output)
                if has_wave(image):
                    return image
            return None

        # A slow runner may miss a brief animation while taking a screenshot. Retry
        # the pair, always retargeting as soon as the first visible wave is captured.
        for _ in range(3):
            observed = {}
            for wid in clients:
                stile("focus", "--window", wid)
                focus = stile("get", "focused")
                assert focus["window"]["id"] == wid
                output = focus["output"]
                observed[output] = observe(output)
            if set(observed) == set(outputs) and all(observed.values()):
                break
        else:
            raise AssertionError("did not capture the focus pulse on both outputs")
        for output in outputs:
            eventually(f"focus effect removed on {output}", lambda: frame(output) == before[output])
        if directory := env.get("GLANCE_SCREENSHOT_DIR"):
            from PIL import Image
            path = Path(directory)
            path.mkdir(parents=True, exist_ok=True)
            for output, ppm in observed.items():
                with Image.open(BytesIO(ppm)) as image:
                    image.save(path / f"focus-pulse-river-{output}.png")
        assert not stile("get", "state")["exclusive_layer_focus"]
        print("Confirmed cross-output focus pulses and clean desktops with Mod released", flush=True)

    try:
        start("river", "-no-xwayland", "-c",
              'echo "$WAYLAND_DISPLAY" > "$XDG_RUNTIME_DIR/display"')
        display = runtime / "display"
        env["WAYLAND_DISPLAY"] = eventually(
            "River display", lambda: display.exists() and display.read_text().strip())
        config = runtime / "config.toml"
        config.write_text("version = 1\n")
        manager = ("stile", "run", "--session", "nested", "--config", config)
        wm = start(*manager)
        def outputs_ready():
            try:
                rows = stile("get", "outputs")
            except subprocess.CalledProcessError:
                return None  # The replacement WM may still be binding its socket.
            names = [row["name"] for row in rows if row.get("visible_workspace")]
            return names if len(names) == 2 else None

        outputs = eventually("two adopted outputs", outputs_ready)
        terminal = start("foot", "--config=/dev/null", "sh", "-c",
              "printf '\\033[?25l\\033[48;2;18;52;86m\\033[2J'; exec sleep 3600")
        eventually("focused terminal", lambda: len(stile("get", "windows")) == 1
                   and stile("get", "windows")[0]["focused"])
        eventually("painted terminal", lambda: any(
            b"\x12\x34\x56" * 8 in frame(output) for output in outputs))
        windows = stile("get", "windows")
        baseline = {output: frame(output) for output in outputs}

        # Keep Mod held until stdin closes. Starting Glance after the press tests its snapshot.
        def hold_mod(*prefix):
            keyboard = start("wtype", *prefix, "-M", "logo", "-", "-m", "logo",
                             stdin=subprocess.PIPE)
            eventually("held Super", lambda: stile("get", "state")["active_modifiers"] & 64)
            return keyboard

        keyboard = hold_mod()
        panel = start(glance)

        def shown(output):
            before = baseline[output]
            current = frame(output)
            if current == before:
                return False
            magic, dimensions, maximum, pixels = current.split(b"\n", 3)
            assert magic == b"P6" and maximum == b"255"
            width, height = map(int, dimensions.split())
            old = before.split(b"\n", 3)[3]
            assert len(old) == len(pixels) == width * height * 3
            # Sample a grid to locate the changed rectangle in compositor coordinates.
            changed = []
            for y in range(0, height, 8):
                for x in range(0, width, 8):
                    i = (y * width + x) * 3
                    if pixels[i:i+3] != old[i:i+3]:
                        changed.append((x, y))
            if not changed:
                return False
            xs, ys = zip(*changed)
            return (min(xs) < 50 and height - max(ys) < 50
                    and max(xs) - min(xs) > 100 and max(ys) - min(ys) > 80
                    and max(xs) < width * 0.8 and min(ys) > height * 0.2)

        for output in outputs:
            eventually(f"bottom-left panel on {output}", lambda: shown(output))
        assert stile("get", "windows") == windows, "showing Glance changed focus or geometry"
        assert not stile("get", "state")["exclusive_layer_focus"]

        keyboard.stdin.close()
        assert keyboard.wait(timeout=5) == 0
        for output in outputs:
            eventually(f"panel hidden on {output}", lambda: frame(output) == baseline[output])
        assert panel.poll() is None
        assert stile("get", "windows") == windows, "hiding Glance changed focus or geometry"
        print("Confirmed both bottom-left panels, focus, geometry and Mod release", flush=True)

        # Reverse both transitions before their 200ms duration, then leave Mod held.
        keyboard = hold_mod("-M", "logo", "-s", "80", "-m", "logo", "-s", "60")
        for output in outputs:
            # Solid pixels of the selected workspace tile appear once the fade settles.
            eventually(f"fully visible after rapid taps on {output}",
                       lambda: b"\xf0\xf0\xf2" * 10 in frame(output))
        keyboard.stdin.close()
        assert keyboard.wait(timeout=5) == 0
        for output in outputs:
            eventually(f"clean desktop after final release on {output}",
                       lambda: frame(output) == baseline[output])
        assert stile("get", "windows") == windows

        # Recreate the non-focused head while Mod remains held. The new wl_output has a new ID.
        peer = next(output for output in outputs if output != stile("get", "focused")["output"])
        keyboard = hold_mod()
        eventually("panel before hotplug", lambda: shown(peer))
        for enabled in [False, True]:
            patch = json.dumps({"name": peer, "enabled": enabled})
            stile("output", "configure", "--json", patch)
            eventually("output configuration", lambda: any(
                row["name"] == peer and row["enabled"] == enabled
                and (row["visible_workspace"] is not None) == enabled
                for row in stile("get", "outputs")))
        eventually("panel on returning output", lambda: shown(peer))

        # Stop the WM separately from River. The subscription loss must clear stale panels.
        wm.terminate()
        wm.wait(timeout=5)
        eventually("panel hidden after Stile disconnect", lambda: frame(peer) == baseline[peer])
        start(*manager)
        eventually("replacement Stile outputs", outputs_ready)
        state = stile("get", "state")
        if not state["active_modifiers"] & state["mod_mask"]:
            # River may first notify a newly started WM about an already-held key on release.
            assert frame(peer) == baseline[peer]
            keyboard.stdin.close()
            assert keyboard.wait(timeout=5) == 0
            keyboard = hold_mod()
        eventually("panel after Stile reconnect", lambda: shown(peer))
        keyboard.stdin.close()
        assert keyboard.wait(timeout=5) == 0
        eventually("panel hidden after reconnect and release", lambda: frame(peer) == baseline[peer])
        assert panel.poll() is None
        print("Confirmed disable/enable and Stile disconnect/reconnect under held Mod", flush=True)

        # Track the actual workspace glyphs on both outputs, excluding the clock.
        # Binarize the captured text so changes to the desktop behind the translucent panel
        # don't register as workspace changes.
        def tiles(output):
            _, dimensions, _, rgb = frame(output).split(b"\n", 3)
            width, height = map(int, dimensions.split())
            # The selected first tile is bright against the dark test desktop. Locate
            # its top in the frame so an optional status row can change the panel height.
            top = next((y for y in range(height - 33) if rgb[(y * width + 51) * 3] == 240), None)
            if top is None:
                return b"", b""
            return tuple(bytes(rgb[(y * width + x) * 3] > 128
                               for y in range(top, top + 34)
                               for x in range(left, left + 32))
                         for left in (35, 73))

        window = stile("get", "windows")[0]
        stile("workspace", str(window["workspace"]))
        source = stile("get", "focused")["output"]
        other = next(output for output in outputs if output != source)
        keyboard = hold_mod()

        def single_tile(output):
            first, second = tiles(output)
            return (first, second) if sum(first) > 500 and not any(second) else None

        initial = {o: eventually(f"one selected tile on {o}", lambda: single_tile(o))
                   for o in outputs}
        assert initial[source] != initial[other], "both outputs rendered the same workspace"
        stile("move-to-workspace", "7")

        def hidden_tile_added():
            first, second = tiles(source)
            return first == initial[source][0] and 0 < sum(second) < 500

        eventually("hidden workspace beside the visible one", hidden_tile_added)
        assert tiles(other) == initial[other], "hidden workspace appeared on the wrong output"

        terminal.terminate()
        terminal.wait(timeout=5)
        eventually("closed workspace removed", lambda: tiles(source) == initial[source])
        assert tiles(other) == initial[other]
        stile("outputs", "swap-workspaces", source, other)
        eventually("visible workspaces exchanged", lambda: tiles(source) == initial[other]
                   and tiles(other) == initial[source])
        keyboard.stdin.close()
        assert keyboard.wait(timeout=5) == 0
        print("Confirmed workspace allocation, pruning and swap in both rendered headers", flush=True)
        if env.get("GLANCE_TEST_GPU") == "1":
            focus_pulses(outputs)
    finally:
        for child in reversed(children):
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGTERM)
            try:
                child.wait(timeout=3)
            except subprocess.TimeoutExpired:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="glance-river-") as temp:
        test_panel(str(Path(sys.argv[1]).resolve()), Path(temp))
