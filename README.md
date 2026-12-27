# zonus-device-sdk

What Zonus's devices and the app share.

| crate | what |
|---|---|
| `zonus-clap-sys` | raw bindings to the CLAP 1.2.10 headers, generated with bindgen |
| `zonus-clap-ext` | the Zonus custom CLAP extensions (`docs/clap-extensions.md`) |
| `zonus-device-sdk` | the CLAP plugin layer the devices are written on |
| `zonus-dsp` | DSP the app and the devices share: the BS.1770 / EBU R128 loudness meter (ported from the C++ `sdk/dsp/LoudnessMeter`, `scripts/loudness-reference.sh` checks it against that), cookbook biquads and Butterworth cascades, a TPT state-variable filter, a Linkwitz-Riley crossover, envelope followers, a fractional delay line, half-band oversampling, windows and partitioned FFT convolution, each written from its published algorithm and tested against it |
| `zonus-theme` | the Zonus themes (Dark, Light, High Contrast) as data: resolved theme files the Zonus app generates and holds to its own themes by a test; what a device editor wears outside Zonus |

**Licence:** MIT OR Apache-2.0 (LICENSE-MIT, LICENSE-APACHE), so that proprietary devices can link all of it.

**Part of:** [Zonus](https://github.com/zonus-audio/zonus), a digital audio workstation.

## Working here

```bash
cargo test
cargo deny check licenses bans sources
scripts/check-c-header.sh            # the C header compiles as C11 and C++17
scripts/regenerate-bindings.sh       # only after changing the vendored CLAP headers or clap-ext.h
```

- `zonus-clap-sys` vendors the CLAP 1.2.10 headers in `crates/zonus-clap-sys/include/clap`
  (`VERSION` names the upstream commit). Its bindings are generated once and committed, so building
  needs no libclang; bindgen's layout assertions check every struct at compile time.
- `zonus-clap-ext`'s C header, `crates/zonus-clap-ext/include/zonus/clap-ext.h`, is what the C++
  devices include (with any CLAP 1.2.x headers). Its Rust types are generated from it, and a test
  checks that every C block of `docs/clap-extensions.md` appears in it verbatim.

- Everything in the repository is English: code, comments, commit messages, documentation.
- Commit subjects follow `type(scope): sentence` with types `feat|fix|refactor|docs|chore`.
- Source files stay under 1000 lines (600 is the target); split a type across modules along a
  named seam rather than letting a file grow.
- Code contributions are not accepted yet; see [CONTRIBUTING.md](CONTRIBUTING.md).
