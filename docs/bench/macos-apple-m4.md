# QStar benchmark

Date: 2026-12-20 15:56 UTC
Machine: Apple M4, 16 GB memory (Mac16,12), macOS 27.2.1
QStar: 0.9.6, commit eca381c
VS Code: 1.148.0

## Measured inside QStar (qstar --bench)

```
QStar 0.9.6 benchmark (macos, aarch64)
Machine: Apple M4, 16 GB memory (Mac16,12), macOS 27.2.1
Test file: 12000 lines of generated Rust. Language server attached: yes (rust-analyzer). Semantic highlighting: on (67986 names colored).

Startup, main() to first frame: 288 ms

Whole-frame time (GPUI Window::draw: build, layout, prepaint, paint), in ms:
                                                      frames   median      p95      p99      max
Scrolling (Page Down/Up through all 12,000 lines)        527     5.29     6.68     7.19     8.95
Typing (570 keystrokes mid-file, 30/30 lines landed)     975     1.13     1.91     2.23     9.90
  of which keystroke frames only (190 keys)              190     1.65     2.12     3.15     9.90

Idle, 10 s with the cursor blinking in the editor: 50 frames drawn, 274 ms of CPU time.
Idle, 10 s with nothing focused: 1 frame drawn, 43 ms of CPU time.
Memory (this process's footprint; language servers run as their own processes): 251 MiB with the test file open, 399 MiB with 21 tabs open.
```

## Measured from outside, the same way for both

Same folder, same 12,000-line Go file, 20 s after launch, fresh profiles, no extensions.

| | Memory (app and every process it started) | Size on disk |
|---|---|---|
| QStar | 218 MB in 2 processes | 181 MB (x86_64 arm64) |
| VS Code | 1096 MB in 11 processes | 1609 MB (x86_64 arm64) |

QStar's count includes the shell of the terminal it keeps docked. Memory is macOS's footprint (`footprint`), shared memory counted once.
QStar's size on disk is of the app bundle at QStar.app (version 0.9.6); its memory, of the qstar measured above.
