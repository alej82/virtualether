# VirtualEther backlog

Future extensions identified during design that are deliberately outside the
MVP. They are not part of the archived `add-virtual-audio-ether` change.

- **Per-transmitter frequency offset** — shift each station by a few Hz to test
  adjacent-channel behaviour and tone separation (FT8 uses 6.25 Hz per tone).
- **FM capture model** — model capture effect when two FM signals overlap.
- **Explicit PTT** — command or hotkey as an alternative to energy detection.
- **Per-listener gain matrix** — levels per listener/transmitter pair (N²)
  instead of a single per-transmitter gain.
