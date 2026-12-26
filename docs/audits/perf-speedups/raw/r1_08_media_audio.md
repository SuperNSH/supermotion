# Audio Pipeline & DSP Performance Audit (`crates/nsh-media`)

All findings below are code-verified against `/Users/hmziq/nsh/motion/.claude/worktrees/speed/crates/nsh-media` (and callers in `crates/supermotion`). Note two verified non-bugs up front so effort isn't wasted:
- **`mix.rs` Kaiser-windowed sinc resampler IS already precomputed into a 257-phase polyphase table** (`Kernel::new`), NOT calling `sin`/`bessel_i0` per sample — the real hotspots are per-tap bounds-checking preventing SIMD, 2-row linear interpolation even for exact rational rates (44.1k/96k/24k), `u128` division per sample, and throwing away + rebuilding the table on every open.
- **48 kHz clips DO already bypass the resampler** (`source.kernel = (rate != MIX_RATE).then(...)`), though they still pay full per-sample call/ensure/bounds-check overhead instead of block slicing.

---

## Summary Table

| ID | Tier | Area | Headline Bottleneck | Est. Local Speedup |
|---|---|---|---|---|
| **AUD-01** | **S** | `mix.rs` | Loudness 2-pass decodes/resamples/stretches/limits entire mix TWICE | **~2x** total audio time |
| **AUD-02** | **S** | `mix.rs` | Polyphase FIR resampler: per-tap `frame_at` branches block SIMD, 2x `u128` div/sample, no exact rational phases | **8–20x** resampling |
| **AUD-03** | **S** | `loudness.rs` | `TruePeak`: 4x32-tap scalar FIR on every sample, phase-0 identity recomputed, zero peak-bound pruning | **20–100x** true peak (8–12x worst case) |
| **AUD-04** | **S** | `stretch.rs` | WSOLA `best_offset`: 9.24M/s scalar `VecDeque`-indexed iterations, recomputes template 385x | **30–50x** WSOLA stretch |
| **AUD-05** | **S** | `effects.rs` | Freeverb: 24 runtime `%` integer divs/sample, 24 heap `Vec`s, scalar per-sample vs 128-240 block SIMD + mono wastes R channel | **6–15x** reverb (2x extra mono) |
| **AUD-06** | **S** | `mix.rs`, `biquad.rs`, `duck.rs` | Per-sample dispatch & branching in `Clip::mix_into` (2 binary searches + `cos` per sample for ducking, per-sample filter/declick/envelope, no `volume == 0` skip) | **4–10x** mixing loop |
| **AUD-07** | **A** | `mix.rs`, `sound.rs`, `mp4.rs` | `Mixer::new` opens/decodes/builds `Kernel`/reads full `moov` (up to 64 MB) twice per open and drops everything; `Kernel` uncached | **5–50x** open/startup latency |
| **AUD-08** | **A** | `sound.rs`, `apple/pcm.rs` | macOS `apple_instead` boots & starts full `AVAssetReader` + parses `moov` on EVERY normal AAC-LC file just to discard it | Eliminates 100% wasted CoreMedia startup |
| **AUD-09** | **A** | `master.rs` | `Limiter`: 4 `VecDeque`s mutated per sample + extra copy via `self.out`, zero quiet-block fast path | **10–30x** limiter (typical mixes) |
| **AUD-10** | **A** | `effects.rs` | `Compress::apply`: unconditional `libm::log10` + `libm::pow` on every sample even below threshold / at 0 dB GR | **5–20x** compressor |
| **AUD-11** | **A** | `effects.rs`, `mix.rs` | `effected_wav`: whole-file `Vec<[f64; 2]>` multi-pass DRAM thrash + 44-byte `Vec<u8>` realloc cascade + mono stereo work | **2–4x** throughput, **3x** less peak RAM |
| **AUD-12** | **A** | `biquad.rs` | Scalar per-sample `StereoBiquad` without 2-lane `f64` SIMD, block API, or x86_64 denormal guard | **2–4x** biquad (10–50x vs x86 denormals) |
| **AUD-13** | **A** | `mix.rs`, `sound.rs`, `apple/pcm.rs` | No seeking or fast-skip for `trim_start_s`: decodes, interleaves & downmixes entire skipped prefix | **10–100x** trimmed clips from long files |
| **AUD-14** | **B** | `mix.rs`, `sound.rs` | Symphonia planar -> `SampleBuffer` interleave -> generic `self.mix` loop even for stereo/mono | **2–3x** decode-to-window copy |
| **AUD-15** | **B** | `stretch.rs` | Per-hop 4 KB `to_vec()` heap allocs, per-sample `dyn FnMut` indirect calls, `Varispeed` `VecDeque`, `sped_up_mono` runs stereo | **2–3x** non-correlation stretch overhead |
| **AUD-16** | **B** | `apple/audio.rs`, `apple.rs`, `gstreamer.rs` | Synchronous audio mixing on video writer / main thread + tiny 1024-frame CoreMedia/MF buffer churn | Overlaps audio with video; 8–16x fewer FFI allocs |
| **AUD-17** | **B** | `gstreamer.rs`, `windows.rs` | `flat_map().collect()` reallocates `Vec<u8>` ~12x per 1024-frame block (~33k allocs/min) + unbuffered 4 KB `File::write_all` syscalls on Linux | Eliminates 33k allocs + 2.8k syscalls/min |
| **AUD-18** | **B** | `pcm.rs` | `decode_mono`: 2x peak RAM (`Vec<u8>` + `Vec<f32>`), ~15 reallocs, FIFO cache instead of LRU, always spawns `ffmpeg` | **2x** lower peak RAM; eliminates spawns on WAV |
| **AUD-19** | **B** | `apple/pcm.rs`, `sound.rs` | `PcmReader`: zero-fills `scratch` every read, double copy into `VecDeque`, multiplies stereo by `1.0`, per-sample `drain` | **2–3x** Apple PCM decode |
| **AUD-20** | **C** | `synth.rs` | Constant-cutoff `Filter::run` recomputes `libm::tan` + 2 divs/sample; full-length fade math; 44-byte `wav()` realloc cascade | **2–4x** `impact`/`tick`/`click`; zero reallocs |
| **AUD-21** | **C** | `mix.rs` | Looped clip `recording` grows from cap 0 (~18 reallocs) and records 23 MB before throwing it away when `pass_len > REPLAY_FRAMES` | Eliminates 23–64 MB wasted alloc/copy |
| **AUD-22** | **C** | `duck.rs`, `ffmpeg.rs` | Duplicate `ffprobe` spawns in `source_seconds` (no dedup) & `stream_shapes` (2–3x with loudness); `active_clips` rebuilds `Ducker` per query | Eliminates redundant `ffprobe` subprocesses |

---

## Detailed Findings

### Tier S — Dominant Bottlenecks

#### AUD-01: Loudness Normalization Runs the Entire Audio Mix Pipeline Twice
- **Impact Tier:** **S**
- **Files & Exact Lines:** `crates/nsh-media/src/mix.rs:51-70` (`Mixer::open`, `Mixer::measure`), `crates/nsh-media/src/mix.rs:150-162` (`Mixer::next_block`).
- **Exact Mechanism:** When `loudness: Some(target)` is set, `Mixer::open` constructs a first `Mixer::new`, then constructs a *second* `Mixer::new` and runs `.measure()`, which opens every clip, decodes every compressed packet, resamples, time-stretches, filters, ducks, and limits the entire timeline — feeding `Meter` and discarding all output samples. During encoding, the first `Mixer` then repeats 100% of that work from scratch just to multiply the post-limiter `f32` samples by the scalar `self.gain` (lines 158–160).
- **Concrete Fix:** Run a single `Mixer` pass during `Mixer::open`: feed `Meter` while storing the post-limiter `f32` frames into a `CachedMix` (in-memory `Vec<f32>` up to e.g. 64 MiB ≈ 174 s of stereo 48 kHz `f32`, or a `BufWriter`/`BufReader` temporary raw `f32` file for longer mixes). Once `gain` is computed, switch `Mixer` into replay mode where `next_block` simply reads/slices `BLOCK_FRAMES` from the cache and multiplies by `self.gain`. Drop all `Clip` decoders immediately after measurement.
- **Affected Workloads:** Every native render (`--encoder native` on macOS/Linux/Windows) with `audio.loudness` set.
- **Determinism & Safety Notes:** **100% bit-identical.** In `measure()`, `self.gain == 1.0`, so the post-limiter `f32` stream is bit-for-bit identical to the pre-gain stream of pass 2; multiplying cached values by `self.gain` yields identical IEEE-754 bits.

---

#### AUD-02: Polyphase Sinc Resampler Blocks SIMD, Uses `u128` Division Per Sample, and Interpolates Exact Rational Rates
- **Impact Tier:** **S**
- **Files & Exact Lines:** `crates/nsh-media/src/mix.rs:446-499` (`FileSource::frame`, `frame_at`), `crates/nsh-media/src/mix.rs:556-585` (`Kernel`).
- **Exact Mechanism:**
  1. **Unvectorizable inner FIR loop (`mix.rs:473-480`)**: On every tap (64 taps for 44.1 kHz, 128 for 96 kHz, 256 for 192 kHz), `self.frame_at(source)` runs `u64::try_from(index)` + range check + `Vec` bounds check, preventing LLVM auto-vectorization. Interleaved AoS `window: Vec<[f32; 2]>` also prevents clean contiguous vector loads.
  2. **2-row linear interpolation for rational rates (`mix.rs:472-475`)**: Standard rates have small exact rational denominators `den = MIX_RATE / gcd(rate, MIX_RATE)`: 96 kHz → `den = 1`, 24 kHz → `2`, 32/16 kHz → `3`, 8 kHz → `6`, 44.1 kHz → `160`, 22.05 kHz → `320`. Yet `FileSource::frame` ALWAYS reads TWO kernel rows (`low` and `high`) and computes `weight_low + (weight_high - weight_low) * blend` on every tap — e.g. for 96 kHz, `blend` is ALWAYS `0.0` while touching a 131 KB table instead of 512 bytes!
  3. **2x `u128` division + modulo per output frame (`mix.rs:459-463`)**: Compiles to software `__udivti3`/`__umodti3` calls (~96,000 calls/sec/clip).
  4. **Per-sample `ensure()` / `forget_before()` / `Option` checks (`mix.rs:447-482`)**: Executed 48,000 times/sec instead of once per 1024-frame block.
- **Concrete Fix:**
  1. **Planar source window (`window_l: Vec<f32>, window_r: Vec<f32>`)** pre-padded with `half - 1` leading zeros at open and `half` trailing zeros at EOF so every tap slice `&window_l[pos..pos + taps]` is guaranteed in-bounds with **zero branches** inside the tap loop.
  2. **Exact rational polyphase bank** when `den = MIX_RATE / gcd(rate, MIX_RATE) <= 512` (covers 8k, 16k, 22.05k, 24k, 32k, 44.1k, 88.2k, 96k, 176.4k, 192k): build `den` exact phase rows (40 KB for 44.1 kHz vs 65.8 KB today; 512 B for 96 kHz vs 131 KB today). Halves memory bandwidth and cuts per-tap math from 5 ops to 2. Keep the 256-phase interpolated table as fallback for exotic rates (`den > 512`).
  3. **Block resampling (`FileSource::read_block`)** with an incremental rational phase accumulator (`rem += step_rem; if rem >= den { rem -= den; whole += 1; } whole += step_whole;`) — zero `u128` divisions, single `ensure()` + single `forget_before()` per 1024-frame block.
  4. **SIMD dot product** on contiguous `&[f32]` taps × planar `&[f32]` samples (NEON `vmulq_f32`+`vaddq_f32` 4-wide / AVX2 8-wide; use fixed 4-lane accumulator reduction without FMA for cross-arch bit-identity).
- **Affected Workloads:** Any native mix or `effected_wav` with non-48 kHz audio (44.1 kHz music/MP3/AAC is the single most common external audio asset rate).
- **Determinism & Safety Notes:** Exact rational phases are *more* accurate than 256-phase linear interpolation (easily passes all 1% sine and `< 1e-3` anti-aliasing tests in `mix.rs:949-984`). Fixed 4-lane non-FMA reduction preserves cross-platform determinism (`two_renders_of_one_mix_are_equal`).

---

#### AUD-03: EBU R128 `TruePeak` Runs 4×32-Tap Scalar FIR on Every Sample with No Pruning or Phase-0 Shortcut
- **Impact Tier:** **S**
- **Files & Exact Lines:** `crates/nsh-media/src/loudness.rs:122-172` (`TruePeak::new`, `push`, `measure`, `finish`).
- **Exact Mechanism:**
  1. `TruePeak::measure` runs `4 phases × 32 taps × 2 channels = 256` scalar FMA/mul-add ops on **every single sample** (6.14M stereo tap iterations/sec of audio) over interleaved `Vec<[f32; 2]>`.
  2. **Phase 0 (`offset = 0.0`) is a mathematical delta function (`taps[15] = 1.0`, all other 31 taps ≈ `0.0`)**, yet it evaluates all 32 taps (25% completely wasted work).
  3. **No Hölder peak-bound pruning**: `TruePeak` only needs the global max `self.peak`. For any 32-tap Hann-windowed sinc phase `p`, its L1 norm `L1_p = sum(|taps[p][k]|) ≈ 2.05`. By Hölder's inequality, `|y| <= M * max(|x_window|)` where `M = max_{p=1..4} L1_p`. Therefore, any window (or 64-frame sub-block + 31-frame overlap) whose raw peak satisfies `sub_max * M_safe <= self.peak` *cannot possibly* produce a new peak — yet the current code computes all 4 phases on every quiet and medium-level sample of the entire file!
  4. `history` is initialized with capacity 31 (`vec![[0.0; 2]; PEAK_TAPS - 1]`) and grows to 4,832 via ~8 reallocations.
- **Concrete Fix:**
  1. Store `history_l: Vec<f32>` and `history_r: Vec<f32>` preallocated to `PEAK_TAPS + HOP_FRAMES`.
  2. In `measure()`, first run a single SIMD max-abs pass over the new 4,800 frames to update `self.peak` directly (this IS exact phase 0, since `taps[15] = 1.0` and `taps[k != 15] = 0.0`).
  3. Partition the 4,800-frame hop into 64-frame sub-blocks (95 samples including 31-tap overlap). Compute `sub_max` for each channel in SIMD. **If `sub_max * M_safe <= self.peak` (where `M_safe = max_p(sum_k |taps[p][k]|) * (1.0 + 1e-5)`), skip that channel's sub-block entirely.**
  4. For non-pruned sub-blocks, run SIMD 32-tap dot products for phases 1, 2, 3 only (loading each 4- or 8-wide sample vector once and multiplying against all 3 phases simultaneously; phase 2 is also symmetric `taps[k] == taps[31-k]`, halving its muls).
  5. Add `Meter::push_block(&mut self, frames: &[[f32; 2]])` and replace `hops: VecDeque<f64>` (cap 4) with `[f64; 4]`.
- **Affected Workloads:** All loudness-normalized native renders (`audio.loudness`).
- **Determinism & Safety Notes:** **Mathematically exact / bit-identical** (modulo setting exact `0.0` on non-center taps of phase 0 instead of `sin(k*PI) ≈ 1e-16`). Preserves the 0.05 dBTP and 0.2 dB ffmpeg accuracy contracts (`mix.rs:1470-1502`, `loudness.rs:190-228`).

---

#### AUD-04: WSOLA Time-Stretch `best_offset` Executes 9.24M/s Scalar `VecDeque` Lookups
- **Impact Tier:** **S**
- **Files & Exact Lines:** `crates/nsh-media/src/stretch.rs:155-164` (`Tempo::sample`), `crates/nsh-media/src/stretch.rs:219-236` (`Tempo::best_offset`).
- **Exact Mechanism:** Every hop (`HOP = 512`, 93.75 hops/sec of output), `best_offset` searches `shift in -192..=192` (385 shifts) × `(0..512).step_by(2)` (256 taps) = **98,560 iterations/hop (9.24M/sec)**. Each tap calls `self.sample()` TWICE (197,120 calls/hop), each performing 2 bounds branches + `VecDeque` wraparound index + `left + right`. The natural template `mono(natural + index)` is recomputed 385 times redundantly, and LLVM cannot vectorize any of it.
- **Concrete Fix:**
  1. Replace `Tempo::input: VecDeque<[f32; 2]>` with a flat `Vec<[f32; 2]>` + `head` index (compacted once `head >= 4096`).
  2. At the top of `best_offset`, materialize once into L1-resident stack arrays:
     - `template: [f32; 256]` (`mono(natural + 2*k)` for `k in 0..256`, 1 KB).
     - `search_even: [f32; 449]` and `search_odd: [f32; 449]` (split even/odd indices across `[nominal - SEEK .. nominal + SEEK + HOP]`, ~1.8 KB each).
  3. Every candidate shift `s` now evaluates a **contiguous 256-float dot product** `&search_{even|odd}[base..base+256] · &template[0..256]` with zero branches and zero `VecDeque` indexing.
  4. Vectorize the 256-float dot product using 4-lane NEON (`vmulq_f32` + `vaddq_f32`) / SSE / AVX2 (with deterministic 4-lane reduction `(a0+a1)+(a2+a3)` without FMA), reducing `best_offset` to ~24.6k SIMD ops/hop (~15 µs/hop ≈ 1.4 ms/sec of audio).
- **Affected Workloads:** Any clip with `playback_rate != 1.0` or `pitch_semitones != 0.0` (with `preserve_pitch: true`), plus `voice.rs` TTS scene fitting (`sped_up_mono`).
- **Determinism & Safety Notes:** Exact same 385-shift search space; fixed 4-lane non-FMA reduction guarantees bit-identical candidate selection across ARM64, x86_64, and scalar.

---

#### AUD-05: Freeverb Reverb Performs 24 Runtime Integer Modulo Divisions Per Sample Across 24 Separate Heap `Vec`s
- **Impact Tier:** **S**
- **Files & Exact Lines:** `crates/nsh-media/src/effects.rs:124-186` (`Delay::new`, `Delay::step`, `Reverb::apply`).
- **Exact Mechanism:**
  1. **24 runtime `%` divisions/sample (`effects.rs:138`)**: `self.at = (self.at + 1) % self.line.len()` runs for 8 combs + 4 allpasses × 2 channels = **1.152M integer divisions/sec** (each 10–40 cycles on ARM64/x86_64).
  2. **24 separate heap allocations + pointer chasing**: Sample-by-sample traversal bounces across 24 separate `Vec<f64>` delay lines every sample (24 bounds checks + cache/prefetch churn).
  3. **Unexploited block parallelism**: The shortest Freeverb delay line at 48 kHz is `allpass[3] = 245` samples (`comb[0] = 1215` samples). Therefore, within any block of `B <= 240` samples (e.g. `B = 128` or `240`), delay-line reads never overlap writes of the same block!
  4. **Wasted right channel on mono files (`effects.rs:188-198`)**: `effected_wav` runs all 12 right-channel delay lines (`spread = 23`), then discards channel 1 via `.take(usize::from(channels))`.
  5. **`rposition` scans dry audio (`effects.rs:179`)**: Scans backward through the entire `frames` buffer instead of only `frames[dry_frames..]`.
- **Concrete Fix:**
  1. Replace `(self.at + 1) % len` with `self.at += 1; if self.at == len { self.at = 0; }`.
  2. Pack all delay lines into a single contiguous `Vec<f64>` allocation (1 alloc instead of 24).
  3. Process Freeverb in **blocks of `B = 128` (or `240`) frames**:
     - Compute `input_buf[0..B]` once (`(frame[0] + frame[1]) * INPUT_GAIN`).
     - Split each comb/allpass traversal into at most 2 contiguous slice segments around `self.at` wraparound (zero per-sample bounds checks, zero wrap checks).
     - Process combs 2-wide in NEON `float64x2_t` / SSE2 `__m128d` (e.g. pairing comb `i` and `i+1`, or L+R combs, since all 16 combs share the same `input_buf`!).
     - All 4 allpasses have **zero intra-block feedback dependency** for `B <= 240`, so `delayed = line[i]; line[i] = wet[i] + delayed * 0.5; wet[i] = delayed - wet[i]` auto-vectorizes (or uses explicit 2-lane `f64` SIMD) over contiguous slices!
  4. Restrict `rposition` to `&frames[dry_frames..]`.
  5. Add a mono path for `effected_wav` when `mono == true` (skipping the right channel's 8 combs + 4 allpasses).
- **Affected Workloads:** All clips with `effects.reverb` (both `render` and `preview` via `materialized::effected_file`).
- **Determinism & Safety Notes:** Block processing with `B <= 240` is **100% mathematically and bit-for-bit identical** to sample-by-sample Freeverb (same recurrence order, same `f64` ops). Note on mono right-channel skip: if right channel's 23-sample (`0.48 ms`) spread would have kept tail above `1e-4` slightly longer than left channel, tail length could differ by ≤ 23 samples; bump `EFFECTS_VERSION` if changing mono tail behavior, or keep tail scan mono-only (which is arguably more correct since channel 1 isn't emitted). Also flush subnormal `self.low` (`if low.abs() < 1e-200 { 0.0 }`) once per block on silent tails to prevent x86_64 denormal traps.

---

#### AUD-06: `Clip::mix_into` Per-Sample Branching, Per-Sample Ducking Binary Searches + `cos()`, and Unskipped `volume == 0` Clips
- **Impact Tier:** **S**
- **Files & Exact Lines:** `crates/nsh-media/src/mix.rs:93-138` (`Mixer::new`), `crates/nsh-media/src/mix.rs:202-218` (`Envelope::gain_at`), `crates/nsh-media/src/mix.rs:242-283` (`Clip::mix_into`), `crates/nsh-media/src/duck.rs:51-75` (`Ducker::gain_at`, `span_gain`).
- **Exact Mechanism:**
  1. **Per-sample `Ducker::gain_at` (`mix.rs:270`, `duck.rs:51-56`)**: Calls `timeline as f64 / 48000.0`, performs **TWO `partition_point` binary searches** on `self.spans`, and evaluates `cos()` on every sample during ramps — 96,000 binary searches/sec per ducked clip even though `timeline` increases monotonically by +1!
  2. **Per-sample branches & divisions (`mix.rs:253-275`)**: Every sample checks `self.filters.is_empty()`, computes `declick` (2 branches + 2 divisions even though 99.9% of blocks are outside the 240-sample fade edges), checks `!self.envelope.points.is_empty()` + divides `frames / 48000.0` + `(seconds - time) / (next_time - time)`, and calls `next_frame()` with 4+ state branches.
  3. **Zero-volume clips never skipped (`mix.rs:93-138`)**: A clip with `volume == 0.0` still opens, decodes, resamples, time-stretches, filters, ducks, and adds `0.0` to `out`.
- **Concrete Fix:**
  1. **Skip `clip.volume == 0.0` clips in `Mixer::new`** *after* validating the file and computing `voice_spans` (line 90) so silent `voice: true` clips still trigger ducking and invalid files still error.
  2. **Block-oriented `Clip::mix_into`**:
     - Pull up to `count <= BLOCK_FRAMES` frames in one `read_block` call into a scratch buffer (bypassing per-sample `next_frame` / `Source::frame` / `ensure` / `forget_before`).
     - Apply `self.filters` block-wise (`filter.process_block`).
     - **Block-classify modifiers**:
       - `declick`: only active if `from - start < 240` or `fade_end - to < 240`; otherwise constant `1.0`.
       - `ducker`: check block interval `[t_from, t_to]` once with a monotonic cursor: if strictly outside all spans → constant `1.0`; if strictly inside a hold → constant `self.depth`; only compute per-sample on the few blocks overlapping an attack/release ramp.
       - `envelope`: if entire block lies inside one segment `[p[i], p[i+1]]` (or past last point), compute constant gain or linear ramp `(g0, dg)` once per block!
     - **Fast steady-state accumulate**: when gain is constant across the block, compute `gl = gain * pan[0]`, `gr = gain * pan[1]` once and run a branchless auto-vectorizable loop `out[2*i] += l * gl; out[2*i+1] += r * gr`!
- **Affected Workloads:** All multi-clip native mixes, especially music beds with ducking/envelopes and 48 kHz clips.
- **Determinism & Safety Notes:** Constant-block ducking/declick/zero-volume skipping is **100% bit-identical**. For linear envelope ramp `g0 + k * dg` vs per-sample division, error is < 1e-7 (`f32` precision, well below `-120 dB`).

---

### Tier A — High-Impact Bottlenecks

#### AUD-07: Redundant `Source::open`, Full `moov` Box Reads (Up to 64 MB), and Uncached `Kernel::new` Rebuilds
- **Impact Tier:** **A**
- **Files & Exact Lines:** `crates/nsh-media/src/mix.rs:83-88`, `mix.rs:433-444`, `mix.rs:556-581`, `crates/nsh-media/src/sound.rs:78, 133, 198-207`, `crates/nsh-media/src/mp4.rs:26-57, 94-126, 176-198`.
- **Exact Mechanism:**
  1. `Mixer::new` calls `Source::open` on every clip ONLY to read `(is_mono, seconds)` and immediately drops it. `FileSource::open` decodes packet 0 AND computes the entire 257-phase Kaiser `Kernel::new(rate)` (`16,448` to `65,792` `bessel_i0` + `sin` + `sqrt` evaluations). Then `Clip::reopen` repeats the entire open + packet 0 decode + `Kernel::new` build!
  2. Every `PacketDecoder::open` + first packet on an MP4/M4A opens the file **5 separate times** (`File::open`, `Starts::read` -> `is_mp4` + `File::open`, `lead_in_frames` -> `is_mp4` + `audio_edit` -> `is_mp4` + `File::open`) and reads the **entire `moov` box (up to 64 MB!) into a `Vec<u8>` TWICE**, even though `Starts` and `audio_edit` only read ~200 bytes (`mvhd`, `mdhd`, `hdlr`, `elst`) and never touch `minf`/`stbl` (>99% of `moov` size!). `boxes()` also allocates a `Vec` per container box.
  3. Repeated clips referencing the same file or sample rate re-run all of the above N times.
- **Concrete Fix:**
  1. **Global `Kernel` cache** (`OnceLock<Mutex<HashMap<u32, Arc<Kernel>>>>`) keyed by source `rate` (plus lazy `Kernel` init on first resample, and exploit phase symmetry `phase` ↔ `PHASES - phase` when building).
  2. **Single-open streaming MP4 box scanner** in `mp4.rs`: combine `Starts` + `AudioEdit` into one `mp4::AudioMeta::read(path, stream)` that opens the file ONCE, verifies `ftyp` on the same fd, and walks box headers with `seek`, skipping `minf`/`stbl`/`udta`/`meta` instead of reading `moov` into RAM (reads < 1 KB instead of multi-MB, zero `Vec` allocations).
  3. **Deduplicate `(path, stream)` probes in `Mixer::new`** and keep already-opened `Source`s (up to a bounded FD limit, e.g. 16 clips) in `State::Ready(Source)` instead of dropping and reopening them.
- **Affected Workloads:** All renders with multiple clips, MP4/M4A inputs (especially long video files with large `moov` boxes), or non-48 kHz audio.
- **Determinism & Safety Notes:** **100% bit-identical.** Preserves fail-fast IO/audio validation on every clip in `Mixer::new`.

---

#### AUD-08: macOS `apple_instead` Spins Up & Starts `AVAssetReader` on Every Normal AAC-LC File Only to Discard It
- **Impact Tier:** **A**
- **Files & Exact Lines:** `crates/nsh-media/src/sound.rs:230-237`, `crates/nsh-media/src/apple/pcm.rs:39-86`.
- **Exact Mechanism:** On macOS, for every AAC file (99% are AAC-LC at 44.1/48 kHz, NOT HE-AAC), after Symphonia already opened and decoded packet 0, `apple_instead` unconditionally calls `PcmReader::open`, which creates `AVURLAsset`, queries tracks, parses the entire MP4 `moov` box via `Starts::read`, creates `AVAssetReader` + `AVAssetReaderTrackOutput`, and calls `reader.startReading()` (initializing Apple's CoreAudio decoder pipeline) — ONLY for `.filter(|apple| apple.rate > f64::from(rate))` to evaluate `false` and tear everything down!
- **Concrete Fix:** Pass `min_rate: Option<f64>` into `PcmReader::open` and check `rate > min_rate` immediately after `shape(&track)` (line 53) — *before* `Starts::read`, *before* `AVAssetReader::assetReaderWithAsset_error`, and *before* `startReading()`. Optionally also inspect the MP4 `esds` box (or skip when `rate >= 44100` if no SBR flag in `esds`) to avoid even creating `AVURLAsset` for standard AAC-LC.
- **Affected Workloads:** Every macOS render or `SoundReader` / waveform peak scan opening `.m4a` or `.mp4` files with AAC audio.
- **Determinism & Safety Notes:** **100% bit-identical.** Still switches to `PcmReader` on every HE-AAC file where AVFoundation reports a higher rate than Symphonia (`he_aac_keeps_its_high_band_and_its_timing`).

---

#### AUD-09: `Limiter` Mutates 4 `VecDeque`s Per Sample with No Quiet-Block Fast Path
- **Impact Tier:** **A**
- **Files & Exact Lines:** `crates/nsh-media/src/master.rs:13-98` (`Limiter::new`, `pop`, `push`), `crates/nsh-media/src/mix.rs:150-178`.
- **Exact Mechanism:** Every single frame (48,000/sec), even on silent or quiet (`<= -1 dBFS`) audio, `Limiter::push` mutates 4 `VecDeque`s (`delay`, `window`, `minima`, `out`), updates `minima_sum`, and then `Limiter::pop` drains `self.out` frame-by-frame into `out: &mut Vec<f32>`.
- **Concrete Fix:**
  1. **Quiet-block fast path** in `Limiter::process_block(raw: &[[f32; 2]], out: &mut Vec<f32>)`: if `self.reduced == 0 && self.envelope >= 1.0 && self.pushed >= LIMIT_LOOKAHEAD_FRAMES as u64`, scan `raw` for max abs (SIMD or skip scan entirely if `mix_raw` reports no active clips!). If `max_abs <= ceiling`, simply emit the 240 frames in `delay` + `raw[..N-240]` via `extend_from_slice`, copy `raw[N-240..]` into `delay`, advance `pushed += N`, and set `window = [(pushed - 1, 1.0)]`! Zero per-sample work!
  2. **Fixed power-of-2 ring arrays (`256` entries, `& 255` mask)** for `delay: [[f32; 2]; 256]`, `minima: [f64; 256]`, and `window: [(u64, f64); 256]` (since max live entries is `241 <= 256`).
  3. **Eliminate `self.out` staging `VecDeque`**: prime the 240-frame lookahead once at start, then write `Limiter::process_block` directly into `out`.
- **Affected Workloads:** Every native render (`Mixer`).
- **Determinism & Safety Notes:** **100% bit-identical.** When `envelope >= 1.0`, `Limiter::push` already passes `[left, right]` unmodified (`master.rs:88-90`).

---

#### AUD-10: `Compress::apply` Calls `libm::log10` and `libm::pow` on Every Sample Unconditionally
- **Impact Tier:** **A**
- **Files & Exact Lines:** `crates/nsh-media/src/effects.rs:95-110`.
- **Exact Mechanism:** On every sample (48,000/sec), even when `level` is below threshold (`over <= 0.0`) and `reduction == 0.0`, it calls `libm::log10(level.max(f64::MIN_POSITIVE))` (~30–50 cycles) AND `libm::pow(10.0, (makeup_db - reduction) / 20.0)` (~60–100 cycles). Also `reduction` decays asymptotically toward 0 forever without flushing, risking x86_64 subnormals.
- **Concrete Fix:**
  1. Hoist `threshold_lin = libm::pow(10.0, self.threshold_db / 20.0)`, `makeup_lin = libm::pow(10.0, self.makeup_db / 20.0)`, and `slope = 1.0 - 1.0 / self.ratio`.
  2. **Skip `log10` below threshold**: `let target = if level <= threshold_lin { 0.0 } else { (20.0 * libm::log10(level) - self.threshold_db) * slope };`.
  3. **Skip `pow` when `reduction == 0.0`**: if `reduction == 0.0` (flush to `0.0` when `target == 0.0 && reduction < 1e-12`), use `gain = makeup_lin` directly!
  4. When `reduction > 0.0`, replace general `libm::pow(10.0, x)` with `makeup_lin * libm::exp(-reduction * (LN_10 / 20.0))` (~3x faster than `libm::pow`!).
- **Affected Workloads:** All clips with `effects.compress`.
- **Determinism & Safety Notes:** Still pure `libm`, so **100% cross-platform deterministic**. Below-threshold `log10` skip is bit-identical; `exp` vs `pow` differs by ≤ 1 ULP (< -300 dB, invisible to `f32` WAV output!).

---

#### AUD-11: `effected_wav` Multi-Pass Whole-File DRAM Thrashing + 44-Byte `Vec<u8>` Reallocation Cascade
- **Impact Tier:** **A**
- **Files & Exact Lines:** `crates/nsh-media/src/effects.rs:49-60` (`Effects::apply`), `crates/nsh-media/src/effects.rs:188-199` (`effected_wav`), `crates/nsh-media/src/mix.rs:407-418` (`decode_source`).
- **Exact Mechanism:**
  1. `decode_source` pushes into `Vec::new()` with zero capacity reservation (even though `source.seconds()` is known), reallocating ~22 times up to 46 MB/minute of `[f64; 2]`.
  2. `Effects::apply` streams that entire multi-tens-of-MB buffer through RAM once per EQ band + once for Compressor + once for Reverb + once for `f64 -> f32` WAV serialization (6+ full DRAM passes!).
  3. `effected_wav` calls `float_wav_header(...)?.to_vec()` (capacity 44 bytes!), then `bytes.extend(frames.iter().flat_map(...).flat_map(...))` whose `size_hint` is `(0, None)`, causing ~20 reallocations + memcpys up to tens of MB.
  4. For mono inputs, `decode_source` duplicates mono to stereo (undoing `SQRT_HALF` with `SQRT_2`), runs stereo EQ/Compress/Reverb, and discards channel 1.
- **Concrete Fix:**
  1. **Stream `effected_wav` in L1-resident blocks (e.g. 1024 frames = 16 KB)**: decode block → apply all EQ bands → Compress → Reverb → convert directly to `f32` LE bytes into pre-sized `bytes` (writing placeholder 44-byte header and patching it at the end once length is known; for `reverb + tail`, run the ≤ 2s tail in a small 768 KB buffer, trim, fade, and append). Eliminates the entire `Vec<[f64; 2]>` allocation (**3x lower peak RAM**, **1 DRAM pass instead of 6+**).
  2. At minimum (quick win), reserve exact capacity `44 + frames.len() * usize::from(channels) * 4` in `effected_wav` and reserve `source.seconds() * 48000` in `decode_source`.
  3. For `decode_through_ffmpeg` (`mix.rs:396-405`), pipe `-f wav pipe:1` directly instead of writing a temp WAV to disk and re-reading it through Symphonia.
- **Affected Workloads:** All clips using `effects` (`eq`, `compress`, `reverb`) in `render` and `preview`.
- **Determinism & Safety Notes:** Streaming stereo blocks is **100% bit-identical** to whole-file `Effects::apply` because every stage (EQ, Compress, Reverb) is strictly causal.

---

#### AUD-12: `StereoBiquad` Lacks 2-Lane `f64` SIMD, Block Processing, and x86_64 Denormal Guard
- **Impact Tier:** **A**
- **Files & Exact Lines:** `crates/nsh-media/src/biquad.rs:33-53`, callers at `mix.rs:263`, `loudness.rs:77`, `effects.rs:51-53`.
- **Exact Mechanism:** `StereoBiquad::process` processes L and R via a scalar 2-iteration loop per sample, loading/storing `self.state` and `self.coefficients` on every call. Both channels apply the exact same coefficients with zero cross-channel dependency — an exact fit for 128-bit 2-lane `f64` SIMD (`float64x2_t` NEON / `__m128d` SSE2). Additionally, silent tails in IIR biquads decay into `f64` subnormals (~1e-308), triggering 100–200 cycle microcode traps on x86_64.
- **Concrete Fix:**
  1. Transpose state to `s0: [f64; 2], s1: [f64; 2]` (channel-parallel) and add `process_block(&mut self, frames: &mut [[f64; 2]])` + `process_block_f32(&mut self, frames: &mut [[f32; 2]])`.
  2. Keep `s0, s1, b0, b1, b2, a0, a1` in `float64x2_t` (NEON) / `__m128d` (SSE2) registers across the entire block using non-FMA mul/add/sub (`vmulq_f64`/`vaddq_f64`/`vsubq_f64`, `_mm_mul_pd`/`_mm_add_pd`/`_mm_sub_pd`).
  3. In `loudness.rs::Meter::push_block`, fuse `K_SHELF` + `K_HIGHPASS` (noting `K_HIGHPASS.b == [1.0, -2.0, 1.0]`) + `hop_energy` accumulation in one register-resident loop.
  4. Flush `s0`/`s1` components with `|s| < 1e-200` to `0.0` at the end of each block (cost: 2 comparisons per 1024 frames; prevents x86_64 subnormal traps).
- **Affected Workloads:** All filtered clips (`lowpass_hz`/`highpass_hz`), all `effects.eq`, and all loudness measurements.
- **Determinism & Safety Notes:** Non-FMA 2-lane `f64` SIMD executes the exact same IEEE-754 operations as scalar — **100% bit-identical** across all architectures, preserving the `-60 dB` ffmpeg biquad test (`mix.rs:1430-1445`).

---

#### AUD-13: No Seeking or Fast-Skip for `trim_start_s` — Full Decode/Interleave/Downmix of Discarded Prefix
- **Impact Tier:** **A**
- **Files & Exact Lines:** `crates/nsh-media/src/mix.rs:446-535` (`FileSource::frame`, `ensure`, `decode_packet`), `crates/nsh-media/src/sound.rs:110-167`, `crates/nsh-media/src/apple/pcm.rs:39-147`.
- **Exact Mechanism:** A clip trimmed to e.g. `trim_start_s = 180.0, trim_end_s = Some(185.0)` of a 5-minute file calls `source.frame(180 * 48_000)`, which decodes, interleaves (`SampleBuffer::copy_interleaved_ref`), downmixes, pushes into `window`, and immediately drains ALL 180 seconds of audio from `t = 0`! On macOS `PcmReader`, `AVAssetReader` has no `timeRange` set and likewise copies and discards the entire prefix.
- **Concrete Fix:**
  1. **Fast-skip in `FileSource::decode_packet` + `PacketDecoder`** (safe for ALL codecs): pass `skip_until: u64` (`self.keep_from`); for decoded packets completely before `keep_from`, advance `self.decoded` and `self.window_start` **without** calling `interleave`, downmixing, or touching `self.window`!
  2. **True seeking for exact-seek formats (WAV/PCM/FLAC)**: when `self.first > 0` (e.g. > 0.5 s), seek Symphonia directly (`reader.seek(SeekMode::Accurate, SeekTo::TimeStamp { ts, track_id })`) — O(1) instant jump for WAV/PCM! (For compressed MP3/AAC/Vorbis, seek with 1–2s preroll only if exact timestamp sync is verified against priming/gapless tests, otherwise fast-skip still removes interleave/downmix/window churn).
  3. **In `PcmReader`**: skip `copy_data_bytes` and `window.extend` for any `CMSampleBuffer` whose `pts + count <= target_index` (or set `AVAssetReader::setTimeRange` with preroll).
- **Affected Workloads:** Any trimmed clip starting well into a long music/podcast/video file, and range-cut renders.
- **Determinism & Safety Notes:** Fast-skip skipping `interleave`+`downmix` while still decoding packets is **100% bit-identical** for every codec (decoder bit-reservoir/MDCT state stays identical). Direct seek on uncompressed PCM/WAV is also **100% bit-identical**.

---

### Tier B — Medium-Impact & Architectural Optimizations

#### AUD-14: Eliminate `SampleBuffer<f32>` Interleave Roundtrip & Generic Downmix Loop for Mono/Stereo
- **Impact Tier:** **B**
- **Files & Exact Lines:** `crates/nsh-media/src/sound.rs:146, 184-192` (`interleave`), `crates/nsh-media/src/mix.rs:513-535` (`FileSource::decode_packet`, `downmix_weights`).
- **Exact Mechanism:** Symphonia decodes audio into planar `AudioBufferRef` (`F32`, `S16`, `S24`, `S32`). `sound.rs::interleave` converts & copies all samples into interleaved `SampleBuffer<f32>`, then `FileSource::decode_packet` runs a generic loop over `self.mix: Vec<(f32, f32)>` — executing 4 muls + 4 adds per frame even for standard stereo `[(1.0, 0.0), (0.0, 1.0)]` and 2 muls for mono `[(SQRT_HALF, SQRT_HALF)]`!
- **Concrete Fix:** Replace `self.mix: Vec<(f32, f32)>` with `enum Downmix { Mono, Stereo, Matrix(Vec<(f32, f32)>) }`, and convert directly from Symphonia's planar `AudioBufferRef` (`AudioBufferRef::F32`/`S16`/`S32`) straight into `FileSource`'s planar `window_l`/`window_r` buffers (eliminating `SampleBuffer<f32>` allocation + interleave + deinterleave completely for the 99% `F32`/`S16`/`S32` stereo/mono case; keep `SampleBuffer` fallback for exotic formats/surround).
- **Affected Workloads:** All Symphonia-decoded audio clips (WAV, MP3, FLAC, Vorbis, AAC-LC).
- **Determinism & Safety Notes:** **100% bit-identical** when matching Symphonia's sample conversion (`i16` → `f32 / 32768.0`, `i32` → `f32 / 2147483648.0`, matching `symphonia::core::conv::FromSample`).

---

#### AUD-15: `stretch.rs` Per-Hop Heap Allocations, `dyn FnMut` Per-Sample Dispatch, `Varispeed` `VecDeque`, and Stereo Overhead in `sped_up_mono`
- **Impact Tier:** **B**
- **Files & Exact Lines:** `crates/nsh-media/src/stretch.rs:16-28` (`sped_up_mono`), `stretch.rs:46-52` (`Stretch::next`), `stretch.rs:56-107` (`Varispeed`), `stretch.rs:176-246` (`Tempo::step`, `emit`).
- **Exact Mechanism:**
  1. `Tempo::step` allocates `self.sum[..HOP].to_vec()` (4 KB heap `Vec`) **every single hop** (94 allocs/sec) at lines 179 and 196 solely to satisfy the borrow checker around `self.emit`.
  2. `Stretch::next` uses `Pull<'a> = dyn FnMut()` per sample (and *nested* closures `tempo.next(&mut || varispeed.next(pull))` when both are active = 96k–144k dynamic calls/sec).
  3. `Varispeed` uses a heap `VecDeque` + 4 bounds-checked `at()` lookups per sample when Catmull-Rom cubic interpolation only ever needs a **4-frame stack array `[[f32; 2]; 4]`**!
  4. `sped_up_mono` duplicates mono input to stereo, runs stereo WSOLA, and drops channel 1 (2x memory, 2x windowing MACs).
  5. `Tempo::ready` is a `VecDeque` popped 1 sample at a time instead of a fixed `[[f32; 2]; HOP]` + cursor supporting block reads.
- **Concrete Fix:** Inline `emit` directly on `&self.sum[..HOP]` (0 heap allocs/hop); replace `Varispeed::history` with a 4-frame stack sliding window; monomorphize `pull: &mut impl FnMut(...)` (or block-pull); replace `ready` with `[ [f32; 2]; HOP ]` + cursor; give `sped_up_mono` a mono `Tempo` specialization.
- **Affected Workloads:** Time-stretched/pitch-shifted clips and `voice.rs` TTS speedup.
- **Determinism & Safety Notes:** **100% bit-identical.**

---

#### AUD-16: Synchronous Audio Mixing on Video Thread & Tiny 1024-Frame CoreMedia/MF Buffers
- **Impact Tier:** **B**
- **Files & Exact Lines:** `crates/nsh-media/src/apple/audio.rs:62-158` (`AudioFeed::feed`, `pcm_sample`), `crates/nsh-media/src/apple.rs:258`, `crates/nsh-media/src/gstreamer.rs:321-326`, `crates/nsh-media/src/windows.rs:335-353`.
- **Exact Mechanism:**
  1. `apple/audio.rs` allocates a new `CMBlockBuffer`, copies 8 KB, and allocates a new `CMSampleBuffer` every 1,024 frames (21.3 ms = ~2,812 CoreMedia buffer allocations/min), and executes `Mixer::next_block` synchronously on the video writer thread inside `AppleEncoder::write_frame_body`.
  2. `windows.rs` allocates a new COM `IMFMediaBuffer` + `IMFSample` every 1,024 frames (~2,812 COM object cycles/min).
  3. `gstreamer.rs` runs `write_mix_wav` synchronously in `GStreamerEncoder::new` before starting `gst-launch-1.0` or rendering any video frame.
- **Concrete Fix:**
  1. Batch 8–16 mixer blocks (8,192–16,384 frames = 170–341 ms) per `CMSampleBuffer` (macOS) / `IMFSample` (Windows), cutting CoreMedia/COM allocation overhead 8–16x.
  2. On macOS, run `Mixer` on a dedicated background producer thread pushing batches over a bounded `sync_channel` (cap 4–8) to `AudioFeed`, mirroring `windows.rs` so audio decoding/resampling/WSOLA overlaps 100% with video rendering & VideoToolbox encoding.
- **Affected Workloads:** All native macOS/Windows/Linux renders with audio.
- **Determinism & Safety Notes:** **100% bit-identical PCM** (single sequential mixer thread, identical frame timestamps).

---

#### AUD-17: Per-Block `flat_map().collect()` Reallocation Cascade & Unbuffered WAV I/O in Linux/Windows Encoders
- **Impact Tier:** **B**
- **Files & Exact Lines:** `crates/nsh-media/src/gstreamer.rs:247-266` (`write_mix_wav`), `crates/nsh-media/src/windows.rs:335-353` (`write_audio`), `crates/nsh-media/src/mix.rs:180-182` (`to_i16`).
- **Exact Mechanism:**
  - Both `gstreamer.rs:263` and `windows.rs:344` run `let bytes: Vec<u8> = block.iter().flat_map(|sample| to_i16(*sample).to_le_bytes()).collect();` inside the block loop. Because `FlatMap` reports `size_hint = (0, None)`, each 4 KB block reallocates ~12 times = **~33,000 heap allocations per minute of audio**.
  - `gstreamer.rs:254-265` writes every 4 KB block directly to an unbuffered `File` (~2,812 `write()` syscalls/min).
  - `windows.rs:344-346` allocates `bytes: Vec<u8>` and then `sample_from` copies `bytes` into `IMFMediaBuffer`, instead of converting directly into the locked `IMFMediaBuffer` pointer.
- **Concrete Fix:** Wrap `File` in `BufWriter::with_capacity(64 * 1024, file)` in `gstreamer.rs` and reuse a single `Vec<u8>` preallocated to `BLOCK_FRAMES * 4` (`bytes.clear(); for &s in &block { bytes.extend_from_slice(&to_i16(s).to_le_bytes()); }`). In `windows.rs`, write `to_i16` directly into the locked `IMFMediaBuffer` destination pointer (eliminating both the `Vec<u8>` and the `memcpy`). On `aarch64`, `to_i16` can also use `vcvtaq_s32_f32` (exact round-ties-away-from-zero matching `f32::round()`).
- **Affected Workloads:** Linux (`GStreamerEncoder`) and Windows (`WindowsEncoder`) native encodes with audio.
- **Determinism & Safety Notes:** **100% bit-identical.**

---

#### AUD-18: `pcm::decode_mono` Double Peak RAM, Reallocations, FIFO Eviction, and Unconditional `ffmpeg` Subprocess
- **Impact Tier:** **B**
- **Files & Exact Lines:** `crates/nsh-media/src/pcm.rs:41-52` (`slot_for`), `pcm.rs:69-127` (`run_ffmpeg`, `read_capped`).
- **Exact Mechanism:**
  1. `read_capped` reads the entire pipe into `bytes: Vec<u8>` (reallocating ~15 times up to 230 MB for 1200 s @ 48 kHz), then `run_ffmpeg` allocates a second `Vec<f32>` of equal size while `bytes` is still live (**2x peak RAM** + extra full-memory conversion pass) and heap-allocates `vec![0u8; 65536]` for the read chunk.
  2. `slot_for` uses FIFO eviction (`entries.remove(0)`) and never promotes cache hits to MRU, so frequently accessed files get evicted.
  3. Always spawns an external `ffmpeg` process + stderr thread (~20–60 ms overhead) even for local PCM WAV files (e.g. `voice.rs` TTS outputs at matching 48 kHz!).
- **Concrete Fix:**
  1. Convert each 64 KB chunk directly into `samples: Vec<f32>` inside `read_capped` (handling 1–3 byte partial-float tails across reads; on little-endian use `bytemuck::cast_slice` after alignment) — cuts peak RAM in half and removes the second pass.
  2. Promote hits to the back of `entries` in `slot_for` for proper LRU.
  3. Optional fast path: for uncompressed WAV matching `sample_rate` (or Symphonia-decodable files at matching rate), decode in-process without spawning `ffmpeg` (keep `ffmpeg` fallback for resampling / unsupported codecs).
- **Affected Workloads:** `voice.rs` (TTS), `kit/audio.rs` (audio analysis), `review.rs` (silence detection).
- **Determinism & Safety Notes:** Streaming chunk-to-`Vec<f32>` and LRU are **100% bit-identical**. An in-process WAV fast path for matching-rate mono PCM WAV is also bit-identical to `ffmpeg pcm_f32le`.

---

#### AUD-19: `apple::pcm::PcmReader` Zero-Fills Scratch, Double-Copies Into `VecDeque`, and Drains Per Sample
- **Impact Tier:** **B**
- **Files & Exact Lines:** `crates/nsh-media/src/apple/pcm.rs:88-147`, `crates/nsh-media/src/sound.rs:307-317`.
- **Exact Mechanism:**
  1. `PcmReader::read` calls `self.scratch.clear(); self.scratch.resize(count * 2, 0.0);` — zero-filling the entire buffer every read even though `copy_data_bytes` overwrites 100% of it.
  2. Copies from `CMBlockBuffer` into `self.scratch`, then copies again into `self.window: VecDeque<[f32; 2]>`, multiplying stereo samples by `1.0` unnecessarily.
  3. `PcmReader::frame` calls `self.window.drain(..passed)` per sample; `SoundReader::read` (macOS Apple branch) calls `apple.frame()` in a 1024-iteration per-sample loop.
- **Concrete Fix:** Replace `VecDeque` with a flat `Vec<[f32; 2]>` + `head` cursor; use `CMBlockBuffer::data_pointer` for zero-copy reading when contiguous (avoiding `self.scratch` entirely, falling back to `copy_data_bytes` only if non-contiguous); branch once on `self.mono` outside the copy loop (plain `extend_from_slice` for stereo); add `read_block` for both `FileSource`/`Source` and `SoundReader::read`.
- **Affected Workloads:** macOS HE-AAC / Opus / AVFoundation-decoded clips.
- **Determinism & Safety Notes:** **100% bit-identical.**

---

### Tier C — Quick Wins & Hygiene

#### AUD-20: `synth.rs` Redundant `libm::tan` in Constant Filters, Full-Length Fade Math, and 44-Byte `wav()` Realloc Cascade
- **Impact Tier:** **C**
- **Files & Exact Lines:** `crates/nsh-media/src/synth.rs:31-51` (`Sfx::samples`, `Sfx::wav`), `synth.rs:84-94` (`Filter::run`), `synth.rs:125-148` (`impact`, `tick`, `click`).
- **Exact Mechanism:**
  1. `impact` (line 130, `hz=1500, q=0.7`), `tick` (line 139, `hz=5000, q=0.7`), and `click` (line 146, constant `hz`, `q=1.2`) call `Filter::run` per sample, recomputing `libm::tan(...)` and 2 `f64` divisions 48,000 times/sec for constant coefficients!
  2. `impact` (line 131) calls `decay(x, 5.0)` (`libm::exp`) twice per sample.
  3. `Sfx::samples` (lines 36–38) evaluates `(i/head).min(1.0) * ((n-1-i)/tail).min(1.0)` over all `n` samples even though 98% are multiplied by `1.0 * 1.0`, then makes a second pass to find `loudest`.
  4. `Sfx::wav` (lines 47–48) calls `wav_header(...)?.to_vec()` (capacity 44) then `bytes.extend(flat_map(...))` (~12–16 reallocations) plus allocates an intermediate `Vec<i16>`.
- **Concrete Fix:** Add `Filter::prepare(hz, q) -> FilterCoeffs` + `Filter::step(input, coeffs)` for constant-cutoff filters (`impact`, `tick`, `click`); bind `let env = decay(x, 5.0)` once in `impact`; apply head/tail fade only on `0..head` and `(n-tail)..n`; fuse `loudest` tracking; preallocate `Vec::with_capacity(44 + n * 2)` in `Sfx::wav`.
- **Affected Workloads:** Procedural `sfx:*` generation (`supermotion audio sfx` and TSX `sfx:` assets).
- **Determinism & Safety Notes:** **CRITICAL:** `synth.rs:214-221` pins `whoosh(0, 0.5)` with a hardcoded **BLAKE3 hash** (`45eeccca...`). Do NOT change transcendental calls (`libm::pow`/`sin`/`cos`/`tan`) in `whoosh`/`riser`/`pop`/`braam`. All fixes listed above (hoisting constant `g, k, a`, caching `decay(x, 5.0)`, edge-only fade, `Vec::with_capacity`) are **100% bit-identical** and keep the BLAKE3 hash untouched.

---

#### AUD-21: Looped Clip Replay Recording Grows From Capacity 0 and Records 23 MB Only to Discard It
- **Impact Tier:** **C**
- **Files & Exact Lines:** `crates/nsh-media/src/mix.rs:38, 130, 135, 344-350`.
- **Exact Mechanism:** `recording: clip.looped.then(Vec::new)` neither checks whether a known `pass_len` exceeds `REPLAY_FRAMES` (2,880,000 frames = 23 MB) nor preallocates capacity. A 61-second looped clip with `trim_end_s` allocates and copies ~46 MB across ~18 reallocations while recording 60 seconds of frames, then immediately sets `self.recording = None` and frees it all.
- **Concrete Fix:** Only enable recording when `clip.looped && pass_len.is_none_or(|len| len <= REPLAY_FRAMES as u64)`, and when `pass_len` is `Some(len)` initialize with `Vec::with_capacity(len as usize)`.
- **Affected Workloads:** Looped audio clips (especially > 60 s background tracks).
- **Determinism & Safety Notes:** **100% bit-identical.**

---

#### AUD-22: Duplicate `ffprobe` Subprocess Spawns in `duck::source_seconds` and `ffmpeg::stream_shapes`
- **Impact Tier:** **C**
- **Files & Exact Lines:** `crates/nsh-media/src/duck.rs:149-178` (`source_seconds`, `active_clips`), `crates/nsh-media/src/ffmpeg.rs:868, 1464-1474, 1887-1898, 2046`.
- **Exact Mechanism:**
  1. `duck::source_seconds` calls `probe::audio_stream` (spawning `ffprobe`) for every `AudioInput` without deduplicating `(path, stream_index)`.
  2. In `ffmpeg.rs`, when `loudness` is set, `run_loudness_measure` calls `stream_shapes(audio)` (spawning `ffprobe` for every panned/voice clip), and then `config.filtergraph(measured)` / `encode_audio` / `encode_segment_audio` calls `stream_shapes(audio)` *again* (2–3x redundant `ffprobe` spawns).
  3. `duck::active_clips` (called per timestamp in `audio_qa.rs:517`) recomputes `voice_spans` and constructs/sorts/merges `Ducker::new` on every timestamp query.
- **Concrete Fix:** Deduplicate `(path, stream_index)` in `duck::source_seconds` (and optionally try fast in-process `SoundReader::stated_seconds()` before `ffprobe`); compute `stream_shapes` once per encode/join and pass `&[StreamShape]` into both `measure_loudness` and `audio_graph`; add a precomputed `TimelineQuery` / `ActiveClipsState` helper (or hoist `voices`/`Ducker`s) for repeated `active_clips` queries.
- **Affected Workloads:** `--encoder ffmpeg` renders with loudness + ducking/panning, and `audio_qa` inspection with many clips.
- **Determinism & Safety Notes:** **100% bit-identical.**

---

## Recommended Implementation Order

1. **Wave 1 (Biggest wins, minimal risk, 100% bit-identical):**
   - **AUD-01** (single-pass loudness cache in `Mixer::open`)
   - **AUD-03** (`TruePeak` phase-0 shortcut + Hölder peak-bound pruning + planar SIMD)
   - **AUD-07** (`Kernel` rate cache + single-open seeking MP4 metadata parser + `Mixer::new` dedup)
   - **AUD-08** (macOS `apple_instead` check rate before starting `AVAssetReader`)
   - **AUD-09** (`Limiter` quiet-block fast path + fixed ring buffers)
   - **AUD-17 / AUD-20 / AUD-21 / AUD-22** (buffer reuse / `BufWriter` / `with_capacity` / dedup `ffprobe` quick fixes)
2. **Wave 2 (Core DSP kernel rewrites):**
   - **AUD-02** (planar padded `FileSource` window + exact rational polyphase bank + incremental phase + SIMD dot product)
   - **AUD-06 + AUD-12 + AUD-14** (block-oriented `Clip::mix_into` + block ducking/envelope/declick + 2-lane `f64` SIMD `StereoBiquad` + direct planar Symphonia decode)
   - **AUD-04 + AUD-15** (WSOLA contiguous split even/odd + 4-lane SIMD dot product + zero-alloc `Tempo::step` + stack `Varispeed`)
3. **Wave 3 (Effects & I/O polish):**
   - **AUD-05 + AUD-10 + AUD-11** (streaming block `effected_wav` + block-SIMD Freeverb without `%` + fast-path `Compress` + mono fast path)
   - **AUD-13 + AUD-16 + AUD-18 + AUD-19** (`trim_start_s` fast-skip/seek, macOS background audio mixer thread + batched `CMSampleBuffer`s, streaming `pcm::decode_mono`, zero-copy `PcmReader`)
