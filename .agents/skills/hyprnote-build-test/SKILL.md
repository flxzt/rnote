---
name: hyprnote-build-test
description: >-
  Run Cargo builds, unit tests, and Meson checks for HyprNote inside the
  rootless Podman `hyprnote-dev:f45` container. Use whenever compiling,
  running tests, or verifying changes in the HyprNote repository.
---

# HyprNote Build & Test Workflow

HyprNote targets Fedora 45 GTK4/libadwaita dependencies packaged in the
`hyprnote-dev:f45` container image. Always run `cargo` inside this container
rather than directly on the host.

## Standard Test Command

Run `rnote-compose`, `rnote-engine`, and `rnote` together, and run `rnote-cli`
in a separate `cargo test` invocation:

```bash
podman run --rm --security-opt label=disable \
  -v /home/henry/Documents/Rnote/HyprNote:/work \
  -v /home/henry/.cache/hyprnote-cargo:/root/.cargo \
  -w /work hyprnote-dev:f45 bash -lc \
  'GTK_A11Y=none cargo test -p rnote-compose -p rnote-engine -p rnote --no-fail-fast && GTK_A11Y=none cargo test -p rnote-cli --no-fail-fast'
```

## Why These Flags Matter

1. **`--security-opt label=disable`**: Required on SELinux/rootless Podman so
   `/work` and `/root/.cargo` bind mounts are readable/writable.
2. **`-v /home/henry/.cache/hyprnote-cargo:/root/.cargo`**: Reuses the warm
   crate registry and compiled artifacts cache.
3. **`GTK_A11Y=none`**: Prevents GTK4 accessibility bus initialization errors
   in headless test runs.
4. **Do NOT run `cargo test --workspace`**: Unifying `rnote-engine`/`rnote-ui`
   with `rnote-cli` in one workspace test run triggers an `atexit` SIGSEGV
   after `rnote-cli` finishes. Running `-p rnote-cli` separately exits cleanly.

## Release Build & Host Install (Fedora 45)

The host lacks `cargo` on `PATH` and uses `/usr/local/bin` + `/usr/local/share`
in `PATH` and `XDG_DATA_DIRS`. Mount the repo at its **exact host path** inside
`hyprnote-dev:f45` so `_build` install metadata matches the host for `meson install`:

```bash
podman run --rm --security-opt label=disable \
  -v /home/henry/Documents/Rnote/HyprNote:/home/henry/Documents/Rnote/HyprNote \
  -v /home/henry/.cache/hyprnote-cargo:/root/.cargo \
  -w /home/henry/Documents/Rnote/HyprNote \
  hyprnote-dev:f45 bash -lc \
  'meson setup _build --prefix=/usr/local && meson compile -C _build'

sudo dnf remove -y rnote   # remove old system RPM if installed
sudo meson install -C _build --no-rebuild
```
