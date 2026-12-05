# Checkpoint 03 — Stationary A/B Benchmarks (RDNA2, 64 GB)

- **Date:** 2026-12-05
- **Branch:** `feat/hud-quick` (fork)
- **Bench:** Windows 11 (26300), AMD Ryzen 7 5800X (8C/16T), AMD Radeon RX 6750 XT 12 GB (RDNA2), 64 GB DDR4-2800, 1080p screen
- **Testing mode:** pure native (`VICTORY_FIDELITYFX_FRAMEGEN=0`), Series S profile, 1920x1080 output, same save, character standing still at home, measured 15–195 s after the world appears, warm caches. Frame generation was not measured.
- **Method:** one change per A/B behind a switch, runs alternated (on, off, on, off). Run-to-run noise is about ±5 %, so a single run never decides.

## 1. Verdicts

| Change | Native FPS (on) | Native FPS (off) | Frames > 100 ms per minute (on / off) | Errors | Verdict |
|---|---:|---:|---:|---:|---|
| `VICTORY_PHYSICAL_CHUNK_MB=256` (`ee15db3`): big physical allocations split into 256 MB sections | `20.24 / 20.52` | `18.79 / 19.54` | `1.4, 0 / 8.5, 21.2` | 0 | **KEEP**: removes the Windows large-page rebuild stalls (rebuild workers ~5 s CPU instead of ~110 s per 75 s trace) |
| `VICTORY_TEXTURE_CENSUS_SKIP=1` (`68b01b2`): texture queue counted every 16th frame | +3.5 % | — | — | 0 | **KEEP** |
| `VICTORY_CARD_BUFFERS_MIN_KB=32` | `16.0` | `20.4` | — | 0 | **REJECT** |
| `VICTORY_WIDE_THREADS=10` (default 6 on 16 threads) | `19.86 / 20.20` | `20.69 / 20.30` | `0, 0 / 1.0, 0.7` | 0 | **REJECT**: the CPU is already ~85 % busy |
| `VICTORY_SKIP_PIPELINES` empty on RDNA2 (hair-shadow shader drawn) | `20.81` | — | `0` | 0 | **KEEP on RDNA2/3**: the skip stays for RDNA4 only (launcher) |

## 2. Where the frame goes (WPR, 75 s)

- The title spins on our fence; the wall is our submit thread, ~50–58 ms of work per ~48 ms frame. The GPU is idle most of the frame in the Series S profile.
- Submit thread: `submit_with` 56 %, `Batch::refresh_front` 17 %, prelude 6 %, `Batch::update` 4 %, `card_before` 4 %.
- About 285–350 draws per frame are dropped on purpose: steps of the ray-tracing structure builder, which is off.

## 3. Output resolution (for image quality, not kept)

| Profile | Native FPS | Note |
|---|---:|---|
| Series S, 720p render to 1080p | `20.97` | baseline, soft image |
| Series S, 1440p output downscaled to 1080p | `16.57` | much sharper |
| Series X, 4K output | `2.2` | VRAM overflow on 12 GB |
| Series X, 1080p output | `17.22` | 9.4 frames > 100 ms per minute |
