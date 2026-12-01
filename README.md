# VirtualEther

A virtual audio ether: a UDP server that mixes audio from several stations, plus
a command that creates a virtual audio device on Linux to join a shared channel.
Built for testing digital radio modes (FT8, JS8, fldigi, Olivia) across machines
without moving the radio or the sound card.

```
┌─ station A ──────────────────────┐        ┌─ station B ──────────────────────┐
│ WSJT-X                           │        │ fldigi                           │
│   out ─▶ [VirtualEther]          │        │   out ─▶ [VirtualEther]          │
│   in  ◀─ [VirtualEther Mic]      │        │   in  ◀─ [VirtualEther Mic]      │
└──────────────┬───────────────────┘        └──────────────┬───────────────────┘
               │ UDP 4599                                  │
               └──────────────▶ ┌──────────────────┐ ◀────┘
                                │ server           │
                                │ channel "20m"    │
                                │ Σ + mix-minus    │
                                └──────────────────┘
```

## Requirements

- Linux desktop with PipeWire (preferred, native API) or PulseAudio
  (`pactl`, `parec`, `pacat`).
- Stable Rust to build; the native backend needs the PipeWire development
  headers (`libpipewire-0.3`) and `libclang` for bindgen.
- Optional: Tailscale or ZeroTier to connect stations outside the LAN.
- No root and no kernel modules required.

## Build

```bash
cargo build --release
# binary: target/release/virtualether
```

Development checks:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

## Quick start

1. Copy the example configuration and set a token:

```bash
cp ether.toml.example ether.toml
$EDITOR ether.toml
```

2. Start the server:

```bash
virtualether server --config ether.toml
```

3. On each station, create the device and connect:

```bash
ETHER_TOKEN=changeme virtualether join \
  --server 100.64.0.5:4599 \
  --name station1 \
  --channel 20m
```

The command prints the sink and source it created, for example:

```
backend: pulse
sink:    VirtualEther
source:  VirtualEther_Mic
channel: 20m  station: station1
```

4. In the radio application, select `VirtualEther` as the audio output and
   `VirtualEther Mic` as the input.

5. Check the server state from another terminal:

```bash
ETHER_TOKEN=changeme virtualether status --server 100.64.0.5:4599
```

## Commands

| Command | Description |
|---------|-------------|
| `virtualether server --config ether.toml` | Start the mixing server |
| `virtualether join --server H:P --name NAME` | Create the device and connect |
| `virtualether status --server H:P` | Show channels, stations, TX, levels, buffer and ppm |
| `virtualether record --server H:P --channel 20m --out qso.wav` | Record the channel bus |

Useful `join` options:

- `--channel`: channel to join (default `default`).
- `--device`: base device name (default `VirtualEther`).
- `--monitor`: receive the full bus, including your own signal.
- `--backend auto|pipewire|pulse|null`: `auto` prefers the native PipeWire
  backend, falls back to PulseAudio and finally to `null`. `null` creates no
  device and is useful for tests.

The token can also be passed with `--token` or the `ETHER_TOKEN` environment
variable.

## Configuration

See `ether.toml.example`. Main parameters:

- `token`: required.
- `channels`: independent channels.
- `noise_dbfs`: channel noise floor (for example `-85.0`).
- `decorrelation`: per-station fractional delay and dither so simultaneous
  signals really interfere.
- `stations.<name>.gain_db`: relative level of each station.
- `record`: continuous bus recording on the server.
- `tx_threshold_dbfs` / `tx_release_ms`: transmission detection.

## Channel model

Per transmitter: gain in dB, a unique fractional delay and faint dither. Per
channel: float32 sum, optional noise floor and soft-limit before converting to
s16. Every listener receives the bus minus its own contribution (mix-minus)
unless `--monitor` is requested.

Important consequence: **a transmitter does not hear the collision it causes**.
To hear it you need a third listening station or a station in monitor mode.
This matches half-duplex radio behaviour.

## Testing with WSJT-X

On station A:

1. `virtualether join --server ... --name station-a --channel 20m`.
2. In WSJT-X, `Settings → Audio`:
   - **Output**: `VirtualEther` (or the name chosen with `--device`).
   - **Input**: `VirtualEther Mic`.
3. Pick a band and a transmission period.

On station B:

1. `virtualether join --server ... --name station-b --channel 20m`.
2. Set the WSJT-X input to `VirtualEther Mic`.
3. A should appear on the waterfall and decode when it transmits.

If A and B transmit in the same period on the same tone, a third station (or
`--monitor`) should see the collision and fail to decode. That is expected: the
ether is working.

## Testing with fldigi

Same scheme: fldigi output to the virtual sink, input from the virtual source.
For modes that need PTT, use audio VOX or configure the software to transmit
only when appropriate; the ether does not block simultaneous transmissions.

## Topology over Tailscale / ZeroTier

- Install Tailscale on the server and on every station.
- Use the tailnet IP or MagicDNS: `--server 100.64.0.5:4599`.
- Open UDP 4599 on the server firewall.
- Tailscale's MTU is 1280; 10 ms frames (980 bytes) fit without fragmentation.
- If traffic goes through a DERP relay, latency rises to 100–400 ms. That is
  irrelevant for FT8; for live voice, prefer a direct connection.
- The VPN already encrypts transport; the token is a second barrier against
  accidental joins.

## Troubleshooting

**Nothing is heard on the other station**

- Check that both are on the same channel (`status`).
- Check that the application writes to the `VirtualEther` sink and not to the
  default sink.
- Try `--backend null` with `record` to separate audio problems from network
  problems.

**Feedback loop / howling**

- Do not route the `VirtualEther Mic` source back into the `VirtualEther` sink.
- If using `module-loopback`, point it at the real microphone, never at the
  ether device.

**Drift or clicks over time**

- Check `status`: `buf` should stay around 3 frames and `ppm` within ±2000.
- If `buf` grows without bound, the client clock is faster than the server; the
  resampler corrects it, but a large network jump can cause an audible resync.

**`pactl` is not available**

- Use `--backend null` to test the network without audio, or install
  `pipewire-pulse`/`pulseaudio-utils`.

**The server rejects the join**

- Code 1: wrong token.
- Code 2: unknown channel; `status` lists the available channels.
- Code 3: unsupported format; PCM s16 mono 48 kHz is expected.

**An old device is stuck**

- The command cleans residual nodes by name on startup. If needed, do it by
  hand: `pactl list modules` then `pactl unload-module <id>`.

## Limitations

- Models a baseband channel: it does not simulate RF propagation, multipathing,
  Doppler, AGC or transmitter IMD.
- Raw PCM: about 96 kB/s per station in each direction. There is no compression
  in the MVP so modems are not altered.
- Linux with PipeWire/PulseAudio only. The binary links `libpipewire` for the
  native backend; a PulseAudio-only system needs that client library installed.
- No NAT traversal; it relies on a VPN.
- Collisions are realistic in level and timing, not in radio frequency.

## Project layout

```
crates/ether-proto   binary protocol and sequence utilities
crates/ether-server  channel buses, mixing, model and UDP server
crates/ether-client  session, PulseAudio backend and recording
crates/ether-cli     the `virtualether` binary
docs/protocol.md     protocol wire format
docs/backlog.md      future extensions (frequency offset, FM capture, PTT, N² gains)
openspec/specs/      capability specs
openspec/changes/    active changes and archive
```
