# QStar and Zed on macOS

## Three paired rounds with colours drawn while typing, 24 December 2026

**Every older typing figure for QStar below was measured with work put off.** In files over 256 KB, like the one used here, those builds coloured new text only after 150 ms without a key, and the test types faster than that. From `75def63` on, new text gets its colours as it is typed. These rounds include that work, so they replace the older ones.

QStar has the better middle value in every row but one: the frames drawn while idle are the same. Two are close: the slowest 1% of typing frames (2.24 and 2.29 ms; Zed was ahead in round 3) and the slowest key while typing (35.6 and 39.6 ms, one key out of 264).

What the colours cost QStar: 6.9 ms of processor time per key instead of 5.3. Zed used 16.2.

Build `006d8e6`, marked with the published app's SDK (15.5), against Zed 1.33.0, measured as described under "How to test both, with no partiality". Middle value of three rounds; lower is better. No run was thrown out.

| Measure | QStar | Zed | per-run QStar | per-run Zed |
|---|---|---|---|---|
| Startup: first frame (ms) | 225.2 | 243.4 | 213.1, 238.8, 225.2 | 270.3, 243.4, 232.2 |
| Startup: window on screen (ms) | 238.4 | 288.2 | 228.6, 253.5, 238.4 | 319.8, 288.2, 273.9 |
| Typing: frame median (ms) | 1.11 | 1.60 | 1.11, 1.10, 1.11 | 1.60, 1.63, 1.60 |
| Typing: frame p95 (ms) | 1.91 | 2.10 | 1.91, 1.96, 1.83 | 2.04, 2.10, 2.11 |
| Typing: frame p99 (ms) | 2.24 | 2.29 | 2.18, 2.24, 2.60 | 2.26, 2.44, 2.29 |
| Typing: frame max (ms) | 4.55 | 7.68 | 2.89, 4.55, 5.77 | 7.01, 9.88, 7.68 |
| Typing: key to frame, median (ms) | 4.00 | 13.5 | 4.10, 4.00, 4.00 | 13.5, 13.5, 14.2 |
| Typing: key to frame, p95 (ms) | 12.7 | 21.1 | 12.9, 12.0, 12.7 | 20.6, 21.1, 21.3 |
| Typing: key to frame, p99 (ms) | 21.7 | 30.5 | 25.1, 21.7, 21.5 | 30.6, 28.7, 30.5 |
| Typing: key to frame, slowest (ms) | 35.6 | 39.6 | 35.6, 38.6, 22.7 | 40.0, 39.6, 34.6 |
| Typing: editor CPU per key (ms) | 6.88 | 16.2 | 6.83, 6.88, 6.89 | 16.1, 16.2, 16.2 |
| Typing: rust-analyzer CPU (ms) | 7087.4 | 7864.4 | 7087.4, 7120.7, 7077.1 | 7935.3, 7864.4, 7864.4 |
| Scrolling: frame median (ms) | 2.35 | 3.05 | 2.35, 2.45, 2.21 | 3.05, 3.30, 2.99 |
| Scrolling: frame p95 (ms) | 5.33 | 8.06 | 5.22, 5.33, 5.35 | 8.23, 8.06, 7.70 |
| Scrolling: frame p99 (ms) | 6.27 | 9.41 | 6.27, 5.89, 6.35 | 9.43, 9.41, 8.85 |
| Scrolling: frame max (ms) | 6.78 | 9.74 | 6.30, 7.98, 6.78 | 9.85, 9.74, 9.12 |
| Scrolling: key to frame, median (ms) | 5.60 | 17.5 | 5.50, 5.60, 5.60 | 18.6, 17.5, 17.2 |
| Scrolling: key to frame, p95 (ms) | 20.5 | 29.6 | 20.5, 13.5, 24.5 | 30.4, 29.6, 28.7 |
| Scrolling: key to frame, slowest (ms) | 26.6 | 31.0 | 26.6, 26.2, 39.7 | 44.2, 31.0, 31.0 |
| Scrolling: editor CPU (ms) | 488.3 | 1167.1 | 488.3, 501.2, 487.6 | 1162.2, 1187.6, 1167.1 |
| Idle 20 s: frames | 39.0 | 39.0 | 39.0, 39.0, 39.0 | 39.0, 39.0, 39.0 |
| Idle 20 s: CPU (ms) | 192.0 | 341.3 | 192.0, 208.2, 190.4 | 305.3, 341.3, 341.5 |
| Memory: editor (MiB) | 157.7 | 172.7 | 157.7, 155.6, 158.5 | 198.5, 169.0, 172.7 |
| Memory: rust-analyzer (MiB) | 184.1 | 405.0 | 184.1, 184.2, 182.8 | 405.5, 405.0, 402.8 |

**A problem these rounds uncovered.** The first three rounds with the new colours (build `71220f4`) had a burst of up to eight frames in a row that took 6 to 9 ms, at the same moment in each round. The slowest 1% of typing frames was 4.82 ms, against 2.21 for Zed. The frames did no extra work. QStar was waiting for the display to give a picture back, because one more than needed was queued and nothing shortened the queue while someone typed. `006d8e6` leaves one frame out when that happens. The older builds could do this too: the three slow frames after keys 131 and 132 mentioned below look the same.

## The released 0.9.7 next to four others, with Sublime Text, 24 December 2026

The app people download, measured from outside like the round below it, on the same MacBook Air M4. The external display was set to look like 2560 × 1440 (60 Hz) this time, so these figures don't mix with older ones. Three rounds, a different order each round. Middle value, with the three runs in brackets; lower is better. No run was thrown out and no key was missed.

| Measure | QStar 0.9.7 | QStar 0.9.6 | Zed 1.33.0 | VS Code 1.148.0 | Sublime Text 4215 |
|---|---|---|---|---|---|
| Start to window (ms) | 259.1 (259.1, 262.6, 257.8) | 348.8 (365, 348.8, 292.9) | 256.1 (256.1, 437.1, 253.8) | 309.1 (555.2, 308.8, 309.1) | 366.3 (366.3, 360.8, 408.8) |
| Typed letter on screen, median (ms) | 33.45 (33.45, 31.25, 34.3) | 59.8 (59.2, 59.95, 59.8) | 40.55 (40.55, 40.55, 41.75) | 42.9 (42.9, 43.45, 39.55) | 39.6 (40.85, 39.6, 38.45) |
| Typed letter on screen, slowest 5% (ms) | 41.4 (41.4, 40.2, 41.7) | 72 (74.5, 72, 71.4) | 62.1 (57.4, 62.1, 64.7) | 58.7 (58.7, 66.5, 57.8) | 58.5 (63.8, 51.4, 58.5) |
| Page on screen, median (ms) | 35.55 (34.2, 37.15, 35.55) | 61.6 (60.65, 62.75, 61.6) | 42.65 (42.65, 42.8, 42.2) | 48.8 (48.8, 47.4, 50.25) | 34.5 (34, 34.5, 34.5) |
| Page on screen, slowest 5% (ms) | 56.9 (50.7, 58.9, 56.9) | 81 (79.6, 81, 82.6) | 59.8 (62.3, 59.8, 56.6) | 65.1 (65.1, 61.8, 68.8) | 52.3 (50.5, 58.2, 52.3) |
| CPU for the whole typing test (ms) | 2775 (2744, 2834, 2775) | 3626 (3626, 3551, 3691) | 3017 (2995, 3094, 3017) | 3798 (3804, 3798, 3781) | 539.4 (539.4, 521.4, 541.5) |
| CPU per page (ms) | 11.03 (10.88, 11.42, 11.03) | 17.42 (17.42, 17.16, 17.91) | 36.73 (36.73, 36.77, 36.45) | 61.12 (61.12, 61.67, 60.66) | 10.14 (9.928, 11.5, 10.14) |
| CPU while idle, per second (ms) | 9.99 (10.46, 9.99, 9.69) | 15.27 (16.23, 15.27, 13.94) | 20.68 (20.82, 18.23, 20.68) | 69.06 (67.69, 69.06, 73.64) | 0.48 (0.44, 0.5, 0.48) |
| Memory, whole app (MB) | 179 (178, 179, 181) | 222 (223, 221, 222) | 229 (229, 229, 231) | 1005 (1005, 1014, 994) | 246 (247, 246, 245) |
| Processes | 2 (2, 2, 2) | 2 (2, 2, 2) | 1 (1, 1, 1) | 8 (8, 8, 8) | 2 (2, 2, 2) |

- **QStar is ahead on typed letters and memory.** Launch is a tie with Zed (3 ms), turning a page a tie with Sublime Text (1 ms).
- **Sublime Text does far less work**: a fifth of QStar's processor time in the typing test with its suggestions off, and about a twentieth while idle. With suggestions on, as it ships, two single trials took about 890 ms, a third of QStar's. Its slowest pages are 5 ms quicker.
- **Sublime Text needed two settings.** `scroll_speed` is 0, because it glides between pages and then has no moment when a page arrives. `auto_complete` is off, because no other editor here opens suggestions for the letter typed.
- Sublime Text shows a typed letter in 44 ms and clears a deleted one in 32, one refresh apart. A picture-by-picture check showed each in one clean step. The others take about the same time for both. The table has the middle of all 40 keys.
- The raw results are in [bench/editors-2026-12-24](bench/editors-2026-12-24).

**Mistakes found on the way**, all before these rounds: Sublime Text first got `main.rs:6000:1` as the name of a new, empty file, and the tool first watched a strip to the right of where its text starts, so it timed the suggestion list instead of the letter.

## QStar, Zed and VS Code, watched on the screen, 24 December 2026

VS Code keeps no log of its frames, so this test measures everything from outside, the same way for each editor (`threeway.sh` runs one editor once, `threeway.py` makes the table). Everything ran on an external 1920 × 1080 display at 60 Hz, not the Mac's own screen. Each opens the 12,000-line project alone, with a fresh profile, no extensions, no AI and **no language server**. Three rounds, the order changed each round. Middle value, with the three runs in brackets; lower is better. No run was thrown out.

| Measure | QStar, `006d8e6` | QStar 0.9.6 | Zed 1.33.0 | VS Code 1.148.0 |
|---|---|---|---|---|
| Start to window (ms) | 217.9 (220, 212.2, 217.9) | 298.8 (298.1, 300.2, 298.8) | 287.1 (289.8, 269, 287.1) | 317.4 (308.2, 333.3, 317.4) |
| Typed letter on screen, median (ms) | 32.45 (30.85, 32.45, 33) | 60.15 (60.45, 58.75, 60.15) | 39.5 (39.9, 39.5, 38.95) | 38.6 (37.9, 41.4, 38.6) |
| Typed letter on screen, slowest 5% (ms) | 51.2 (53.8, 43.5, 51.2) | 72.9 (66.9, 77.2, 72.9) | 50.1 (58.7, 50, 50.1) | 62.3 (62.3, 62.5, 57.1) |
| Page on screen, median (ms) | 32.4 (32.9, 32.4, 31.9) | 60.55 (60.55, 60.55, 61.9) | 42.2 (42.35, 41.15, 42.2) | 47.95 (47.95, 48.85, 46.4) |
| Page on screen, slowest 5% (ms) | 43.2 (41.1, 43.2, 50.8) | 80.7 (80.7, 83.4, 67.9) | 65.6 (55.8, 65.6, 70.1) | 68.8 (68.8, 71.4, 61.4) |
| CPU for the whole typing test (ms) | 2928 (3017, 2913, 2928) | 3678 (3678, 3700, 3636) | 3075 (3169, 3075, 3063) | 3694 (3651, 3812, 3694) |
| CPU per page (ms) | 9.92 (10.12, 9.92, 9.75) | 16.47 (16.08, 16.47, 16.68) | 34.16 (34.16, 34.47, 33.87) | 55.91 (55.91, 53.52, 56) |
| CPU while idle, per second (ms) | 10.03 (11.41, 9.96, 10.03) | 12.86 (12.21, 12.96, 12.86) | 19.22 (19.22, 18.6, 20.03) | 56.85 (59.89, 56.85, 55.47) |
| Memory, whole app (MB) | 142 (141, 142, 142) | 154 (154, 154, 156) | 147 (147, 146, 180) | 906 (901, 906, 911) |
| Processes | 2 (2, 2, 2) | 2 (2, 2, 2) | 1 (1, 1, 1) | 8 (8, 8, 8) |

- **`006d8e6` has the best middle value in every row but the slowest 5% of letters**, where Zed is ahead by 1.1 ms. That is a tie in practice, and so is the memory (142 and 147 MB). A process count isn't a score.
- **The published 0.9.6 is behind both others on the screen**: 60 ms to show a letter and 61 ms to show a page.
- "Start to window" ends when the first window appears. An editor may still be loading behind it.
- In the typing test a letter is typed and deleted 20 times, with a pause of about 0.2 seconds after each key. The CPU row covers the whole test, including the few letters the tool types first to learn what one looks like.
- QStar's memory includes the shell of its terminal.
- The raw results of every run are in [bench/threeway-2026-12-24](bench/threeway-2026-12-24).

**Two mistakes found on the way.** A first set of rounds turned a page every 50 ms. A page that takes longer than that was counted for the next key, which made 0.9.6 look fastest at 14 ms. Pages are now 150 to 210 ms apart. The page figures further down come from QStar and Zed with keys 50 ms apart, so a page over 50 ms may be counted wrong there too, for either editor. And the tool first watched the wrong part of Zed's window, whose file list is on the right.

## Older: three paired rounds with the slow keys fixed, 23 December 2026

The typing rows here leave out the work of colouring new text, as said above.

QStar has the better middle value on every measure but two. Zed was narrowly ahead on the slowest 1% of frames while typing, in all three rounds (2.23 and 2.28 ms; with the same build and a shorter key hold QStar was ahead there in all three). The number of frames drawn while idle is the same.

Single runs are less even than that. Zed's window was on screen first in 3 of 12 further starts, and its slowest page was quicker in round 1 (32.3 and 36.3 ms). In round 3 three QStar frames in a row, after keys 131 and 132, took 6.5 to 7.3 ms. "Slowest" is one key out of 264 or 80, so it moves a lot from run to run.

Build `50bec31` against Zed 1.33.0, measured as described under "How to test both, with no partiality": same Mac, same window, same 12,000-line Rust project, same rust-analyzer, fresh profiles, the first editor swapped each round. Middle value of three rounds; lower is better. No run was thrown out.

| Measure | QStar | Zed | per-run QStar | per-run Zed |
|---|---|---|---|---|
| Startup: first frame (ms) | 227.2 | 237.7 | 231.3, 227.2, 209.4 | 238.7, 237.7, 220.3 |
| Startup: window on screen (ms) | 250.5 | 253.3 | 252.9, 250.5, 234.1 | 253.3, 277.4, 240.8 |
| Typing: frame median (ms) | 1.07 | 1.50 | 1.07, 1.07, 1.06 | 1.49, 1.52, 1.50 |
| Typing: frame p95 (ms) | 1.88 | 2.04 | 1.87, 1.88, 1.94 | 2.04, 2.04, 2.08 |
| Typing: frame p99 (ms) | 2.28 | 2.23 | 2.28, 2.27, 5.47 | 2.22, 2.23, 2.25 |
| Typing: frame max (ms) | 5.51 | 7.55 | 5.09, 5.51, 7.31 | 7.55, 7.56, 7.22 |
| Typing: key to frame, median (ms) | 7.50 | 13.2 | 7.50, 7.50, 7.30 | 13.1, 13.2, 13.3 |
| Typing: key to frame, p95 (ms) | 14.3 | 20.7 | 14.2, 14.4, 14.3 | 20.6, 20.7, 20.9 |
| Typing: key to frame, p99 (ms) | 17.4 | 22.8 | 17.4, 20.4, 16.5 | 22.5, 27.9, 22.8 |
| Typing: key to frame, slowest (ms) | 22.4 | 31.4 | 20.3, 32.9, 22.4 | 29.2, 40.2, 31.4 |
| Typing: editor CPU per key (ms) | 5.31 | 15.8 | 5.31, 5.31, 5.31 | 15.8, 15.8, 15.7 |
| Typing: rust-analyzer CPU (ms) | 7038.9 | 8210.5 | 7038.9, 7015.2, 7255.9 | 8218.1, 8210.5, 8170.8 |
| Scrolling: frame median (ms) | 2.78 | 3.88 | 2.65, 3.47, 2.78 | 3.91, 3.54, 3.88 |
| Scrolling: frame p95 (ms) | 5.94 | 8.28 | 5.68, 6.00, 5.94 | 9.01, 8.28, 8.21 |
| Scrolling: frame p99 (ms) | 6.79 | 9.83 | 6.79, 6.94, 6.62 | 9.90, 9.14, 9.83 |
| Scrolling: frame max (ms) | 6.97 | 10.2 | 7.41, 6.97, 6.76 | 10.2, 9.16, 11.1 |
| Scrolling: key to frame, median (ms) | 6.40 | 18.9 | 6.40, 6.70, 6.30 | 18.9, 18.4, 19.6 |
| Scrolling: key to frame, p95 (ms) | 14.3 | 30.8 | 20.3, 14.3, 11.0 | 30.8, 30.4, 31.4 |
| Scrolling: key to frame, slowest (ms) | 31.6 | 32.7 | 36.3, 31.6, 18.1 | 32.3, 46.9, 32.7 |
| Scrolling: editor CPU (ms) | 597.4 | 1418.0 | 582.5, 618.8, 597.4 | 1464.6, 1411.3, 1418.0 |
| Idle 20 s: frames | 39.0 | 39.0 | 39.0, 39.0, 39.0 | 39.0, 39.0, 39.0 |
| Idle 20 s: CPU (ms) | 211.6 | 418.0 | 245.5, 203.6, 211.6 | 430.4, 418.0, 401.0 |
| Memory: editor (MiB) | 194.8 | 258.8 | 194.8, 195.9, 194.3 | 258.8, 226.0, 259.5 |
| Memory: rust-analyzer (MiB) | 186.2 | 400.0 | 186.2, 172.4, 190.8 | 407.3, 397.5, 400.0 |

**Start-up.** In 12 more starts of each, taking turns (`startup.sh`), QStar drew its first frame after 219 ms and Zed after 228 ms, QStar first in 11 of 12 pairs. The window was on screen after 242 and 264 ms, QStar first in 9 of 12.

### The same build, marked with the published app's SDK

The rounds above used a build linked on this Mac, against the macOS 27.3 SDK. The published QStar is linked against 15.5, and macOS picks some of its behaviour by that number: the window buttons looked different, for one. So the same program was marked with 15.5 (`vtool`), which gives it the published look, and measured in three more paired rounds. No run was thrown out.

| Measure | QStar | Zed | per-run QStar | per-run Zed |
|---|---|---|---|---|
| Startup: first frame (ms) | 248.6 | 265.1 | 253.4, 248.6, 245.0 | 281.3, 258.0, 265.1 |
| Startup: window on screen (ms) | 269.1 | 308.7 | 279.6, 258.5, 269.1 | 328.2, 308.7, 305.4 |
| Typing: frame median (ms) | 1.08 | 1.55 | 1.08, 1.07, 1.08 | 1.55, 1.52, 1.58 |
| Typing: frame p95 (ms) | 1.90 | 2.09 | 1.95, 1.90, 1.89 | 2.09, 2.06, 2.10 |
| Typing: frame p99 (ms) | 2.26 | 2.28 | 2.73, 2.19, 2.26 | 2.28, 2.24, 2.35 |
| Typing: frame max (ms) | 5.66 | 7.03 | 5.52, 5.68, 5.66 | 6.41, 7.03, 7.52 |
| Typing: key to frame, median (ms) | 2.20 | 14.2 | 2.20, 2.20, 2.30 | 12.8, 14.5, 14.2 |
| Typing: key to frame, p95 (ms) | 10.2 | 21.3 | 10.2, 10.2, 9.80 | 20.4, 21.3, 21.4 |
| Typing: key to frame, p99 (ms) | 19.5 | 26.7 | 19.5, 19.9, 13.8 | 26.7, 30.7, 23.1 |
| Typing: key to frame, slowest (ms) | 26.9 | 37.3 | 30.1, 26.9, 19.3 | 30.3, 37.3, 38.8 |
| Typing: editor CPU per key (ms) | 5.28 | 16.0 | 5.31, 5.21, 5.28 | 16.0, 15.9, 16.0 |
| Typing: rust-analyzer CPU (ms) | 7248.4 | 8285.4 | 7248.4, 7271.5, 7148.2 | 8285.4, 8387.3, 8283.2 |
| Scrolling: frame median (ms) | 2.73 | 3.05 | 2.49, 2.77, 2.73 | 3.05, 3.54, 2.89 |
| Scrolling: frame p95 (ms) | 5.96 | 8.19 | 6.09, 5.96, 5.75 | 8.15, 8.19, 8.30 |
| Scrolling: frame p99 (ms) | 6.95 | 9.41 | 6.95, 7.38, 6.77 | 9.05, 9.50, 9.41 |
| Scrolling: frame max (ms) | 7.64 | 9.65 | 7.51, 9.93, 7.64 | 9.09, 10.9, 9.65 |
| Scrolling: key to frame, median (ms) | 6.30 | 18.3 | 6.40, 6.10, 6.30 | 16.6, 18.8, 18.3 |
| Scrolling: key to frame, p95 (ms) | 20.4 | 31.7 | 20.4, 20.9, 12.5 | 31.6, 31.9, 31.7 |
| Scrolling: key to frame, slowest (ms) | 27.0 | 34.8 | 27.0, 30.6, 25.6 | 33.2, 34.8, 35.6 |
| Scrolling: editor CPU (ms) | 584.4 | 1301.8 | 584.4, 574.2, 594.7 | 1311.2, 1301.8, 1274.6 |
| Idle 20 s: frames | 38.0 | 39.0 | 38.0, 38.0, 38.0 | 38.0, 39.0, 39.0 |
| Idle 20 s: CPU (ms) | 227.4 | 394.9 | 227.4, 230.0, 217.0 | 394.9, 408.0, 394.4 |
| Memory: editor (MiB) | 194.3 | 230.6 | 194.4, 194.3, 193.1 | 228.9, 247.6, 230.6 |
| Memory: rust-analyzer (MiB) | 181.7 | 403.2 | 185.6, 170.2, 181.7 | 403.2, 410.3, 399.0 |

QStar has the better middle value in every row. Two of them are ties in practice: the slowest 1% of typing frames (2.26 and 2.28 ms; Zed was ahead in round 1 here, and in all three rounds above) and the frames drawn while idle. A release is built on another machine, so its own figures still have to be confirmed.

### What looks different from 0.9.6

Pictures of both versions, same project, same window, differ in at most 0.22% of their pixels once the SDK is the same. Names get the language server's colours soon after a file opens; 0.9.6 showed them only after the first edit. The "Ln, Col" label has a fixed width, so it no longer shifts as the cursor moves. Nothing else changed in the three views compared: opened, paged and typed.

### The test tool was changed between two sets of rounds

The first three rounds with this build had one clear loss for QStar. The tool held each key for 20 ms then, and holds it for 35 ms now, **for both editors**. These are the rows that depend on it, from the rounds with 20 ms:

| Measure | QStar | Zed | per-run QStar | per-run Zed |
|---|---|---|---|---|
| Typing: key to frame, median (ms) | 3.10 | 12.2 | 3.10, 2.80, 3.50 | 12.2, 12.8, 11.8 |
| Typing: key to frame, p95 (ms) | 11.4 | 21.2 | 11.0, 11.5, 11.4 | 20.9, 21.2, 21.7 |
| Typing: key to frame, p99 (ms) | 18.0 | 23.4 | 16.2, 19.9, 18.0 | 24.5, 22.9, 23.4 |
| Typing: key to frame, slowest (ms) | 21.5 | 25.9 | 21.4, 21.5, 52.5 | 30.4, 24.4, 25.9 |
| Scrolling: key to frame, median (ms) | 6.60 | 19.8 | 6.30, 6.60, 6.70 | 19.8, 17.6, 20.0 |
| Scrolling: key to frame, p95 (ms) | 13.9 | 30.7 | 18.1, 12.9, 13.9 | 30.7, 30.0, 31.4 |
| Scrolling: key to frame, slowest (ms) | 62.4 | 32.5 | 60.6, 62.4, 67.2 | 32.5, 31.0, 35.9 |

- **Why it was changed.** When a key reaches an editor so late that its press and release arrive together, GPUI draws the change at the release without logging a frame, and the key is then paired with the next key's frame. A traced run of `f02ef0f`, the build just before, caught one: the page was drawn after 28 ms and logged after 62 ms. With 35 ms, drawn and logged agreed for all 160 page keys of two more traced runs.
- **Checked on the screen itself.** That traced key was the first of its series, while the slow ones in the rounds came in the middle. So `pages.sh` watched the screen while each editor turned 80 pages, four runs each in turn, with the old 20 ms. The log put two QStar keys in the middle of a run at 57.5 and 57.3 ms. Their pages were on the screen after 48.8 and 50.8 ms, and a page can't be seen before it is drawn: the log had paired those keys with a later frame.
- **What it may cost.** In these rounds QStar's typical key took 7.5 ms with the 35 ms hold and 3.1 ms with 20 ms. In traced runs macOS handed the next press over later with the longer hold, 5.4 ms after it was sent instead of 1 ms, while QStar itself needed 2.0 ms in both. That is not the whole story: marked with the 15.5 SDK, the same program took 2.2 ms with the same 35 ms hold. Why hasn't been traced.

What the screen showed in those four runs, from the key being sent to the page being visible (this includes the display's own delay, and a 60 Hz screen changes every 16.7 ms):

| Measure | QStar | Zed | per-run QStar | per-run Zed |
|---|---|---|---|---|
| Page on the screen, median (ms) | 33.3 | 43.4 | 33.3, 33.3, 33.4, 33.3 | 45.4, 43.9, 42.9, 42.4 |
| Page on the screen, p95 (ms) | 50.1 | 54.2 | 43.3, 52.0, 48.3, 52.1 | 58.4, 60.6, 50.0, 50.0 |
| Page on the screen, slowest (ms) | 63.0 | 68.2 | 63.2, 69.2, 62.8, 60.0 | 65.8, 77.3, 66.7, 69.7 |

QStar's slowest page came sooner than Zed's in all four pairs, by 2.6 to 9.7 ms. That is less than one refresh of the screen, so call it level or slightly ahead. The slowest 5% are less clear: QStar was ahead in runs 1 to 3 and behind in run 4. A few readings (6 of QStar's 320, 8 of Zed's) are under 8 ms, too early for that key: there the tool saw the page before it arrive. They are left in for both.

### What was fixed

- **Return in a large file** parsed the whole file, gave up after 5 ms and then treated comments and strings as code (`f874002`).
- **Frames after a letter** counted as an animation, after which macOS delivers keys only at each refresh (`1c17c11`).
- **A key waited for the refresh** when something else had been drawn just before it (`f02ef0f`).
- **A frame drawn early for a key** was mistaken for a display that takes no more frames, and left out (`50bec31`).

## Three paired rounds before those fixes, 23 December 2026

QStar was ahead on typical typing and scrolling, processor use and memory in every one of the three rounds. **It is not ahead on everything**: its slowest keys while typing took about twice as long as Zed's, and start-up is close. The first frame is level, and Zed's window was up first in one round of the three.

Build `ee9ec5d`, measured as described under "How to test both, with no partiality": same Mac, same window, same 12,000-line Rust project, same rust-analyzer, fresh profiles, the first editor swapped each round. Middle value of three rounds; lower is better.

| Measure | QStar | Zed | per-run QStar | per-run Zed |
|---|---|---|---|---|
| Startup: first frame (ms) | 278.9 | 278.4 | 304.5, 278.9, 248.4 | 278.4, 242.2, 405.6 |
| Startup: window on screen (ms) | 317.0 | 337.1 | 331.8, 317.0, 280.4 | 337.1, 258.3, 466.1 |
| Typing: frame median (ms) | 1.12 | 1.93 | 1.10, 1.15, 1.12 | 1.94, 1.83, 1.93 |
| Typing: frame p95 (ms) | 1.88 | 2.71 | 1.83, 1.94, 1.88 | 2.67, 2.71, 2.74 |
| Typing: frame p99 (ms) | 2.29 | 3.02 | 2.29, 2.48, 2.29 | 2.91, 3.08, 3.02 |
| Typing: frame max (ms) | 4.55 | 7.43 | 4.42, 4.55, 5.76 | 7.43, 6.82, 7.93 |
| Typing: key to frame, median (ms) | 9.10 | 14.3 | 9.10, 9.50, 8.80 | 14.5, 14.3, 14.1 |
| Typing: key to frame, p95 (ms) | 18.3 | 21.5 | 18.3, 18.4, 16.9 | 21.1, 21.5, 24.1 |
| Typing: key to frame, p99 (ms) | 25.6 | 25.1 | 30.8, 25.6, 18.7 | 25.1, 24.3, 25.9 |
| Typing: key to frame, slowest (ms) | 53.5 | 26.5 | 53.5, 54.8, 25.2 | 26.6, 24.9, 26.5 |
| Typing: editor CPU per key (ms) | 5.94 | 18.8 | 5.87, 6.02, 5.94 | 18.8, 18.6, 19.0 |
| Typing: rust-analyzer CPU (ms) | 7776.3 | 9998.6 | 7399.0, 7980.3, 7776.3 | 9827.5, 9998.6, 10388.5 |
| Scrolling: frame median (ms) | 2.82 | 5.03 | 2.40, 3.47, 2.82 | 5.16, 5.03, 5.02 |
| Scrolling: frame p95 (ms) | 5.75 | 8.85 | 5.73, 5.75, 6.03 | 8.65, 8.85, 9.49 |
| Scrolling: frame p99 (ms) | 6.75 | 9.82 | 6.75, 6.21, 7.03 | 9.82, 9.54, 10.1 |
| Scrolling: frame max (ms) | 7.45 | 10.6 | 7.45, 6.39, 7.58 | 10.6, 10.6, 10.3 |
| Scrolling: key to frame, median (ms) | 6.40 | 20.4 | 6.20, 6.80, 6.40 | 20.4, 19.8, 21.0 |
| Scrolling: key to frame, p95 (ms) | 14.6 | 30.9 | 13.2, 14.6, 17.7 | 30.9, 30.4, 31.3 |
| Scrolling: key to frame, slowest (ms) | 24.2 | 32.3 | 59.7, 17.2, 24.2 | 32.3, 31.7, 40.9 |
| Scrolling: editor CPU (ms) | 604.2 | 1464.1 | 537.9, 619.2, 604.2 | 1457.9, 1464.1, 1537.9 |
| Idle 20 s: frames | 38.0 | 39.0 | 39.0, 38.0, 38.0 | 39.0, 39.0, 39.0 |
| Idle 20 s: CPU (ms) | 246.5 | 420.9 | 246.5, 253.8, 223.7 | 420.9, 410.4, 430.0 |
| Memory: editor (MiB) | 198.7 | 259.6 | 198.7, 202.9, 198.7 | 251.4, 259.6, 261.5 |
| Memory: rust-analyzer (MiB) | 188.5 | 406.8 | 200.3, 188.5, 171.6 | 387.8, 451.5, 406.8 |

- **Behind: the slowest keys.** Return at the end of a line waited 25–34 ms for its frame in all three QStar runs, and in two runs one key waited about 54 ms. The frames themselves took 1–2 ms.
  Two causes were found and changed afterwards, in `f874002` and `1c17c11`, and are part of the results above. Return parsed the whole file, gave up after 5 ms and then treated comments and strings as code. And three small frames in a row after a letter counted as an animation, after which macOS delivers keys only at each refresh: 126 of the 792 keys came after such a run, with a 99th percentile of 25.6 ms against 19.1 ms for the rest. The two keys of about 54 ms fit the late delivery described above, but those runs have no trace that shows it.
- **Level: first frame.** The middle values differ by less than the runs do. In 12 more starts of each, one after the other, QStar drew its first frame after 270 ms and Zed after 277 ms, and QStar was first in 7 of 12 pairs. Its window was on screen first in all 12 (282 and 331 ms). Those starts followed each other too closely and affected one another; `startup.sh` now waits longer between them.
- **One run was thrown out.** Another app came to the front during the first QStar run, so it was repeated.

Everything below is from builds before 23 December.

**22 December 2026 · QStar won 69 of 96 editing pairs. Both editors finished 92 of 96 edits in under 100 ms.** QStar led on typical edits. First visits to large files and application launch still exceed the limit. Full feature parity and a general performance lead remain unproven.

## Release verification on macOS

Six new rounds alternated launch order. Both editors restored the same four tabs from separate fixture folders, visited each twice per round and used identical keyboard commands. Timings start at the first command request and end when an independent observer reads the correct saved bytes. All 192 file versions matched and all eight final files were checked again. These figures include keyboard delivery. They cannot establish key-to-pixel delay, frame pacing or durable disk flush time.

| Workflow | Pairs | QStar median / p95 ms | Zed median / p95 ms | QStar wins | QStar ≥100 ms | Zed ≥100 ms |
|---|---:|---:|---:|---:|---:|---:|
| All edits | 96 | 41.03 / 93.65 | 55.98 / 95.44 | 69 | 4 | 4 |
| Plain text only | 72 | 43.38 / 101.27 | 56.66 / 101.82 | 49 | 4 | 4 |
| Active tab edit and save | 48 | 24.81 / 40.09 | 40.27 / 49.8 | 40 | 0 | 0 |
| Switch, navigate, edit and save | 48 | 64.23 / 120.27 | 75.09 / 121.96 | 29 | 4 | 4 |
| Switch to Python | 12 | 58.75 / 62.37 | 72.01 / 86.08 | 9 | 0 | 0 |
| Switch to 3 lines | 12 | 59.54 / 70.45 | 69.52 / 91.11 | 8 | 0 | 0 |
| Switch to 1,500 lines | 12 | 74.53 / 93.65 | 73.53 / 90.45 | 6 | 0 | 0 |
| Switch to 12,000 lines | 12 | 85.39 / 136.15 | 79.18 / 140.99 | 6 | 4 | 4 |
| 12,000 lines, first visit | 6 | 110.77 / 136.15 | 101.05 / 140.99 | 3 | 4 | 3 |
| 12,000 lines, repeat visit | 6 | 80.22 / 85.96 | 73.6 / 101.82 | 3 | 0 | 1 |
| 12,000 lines, active tab | 12 | 27.21 / 43.75 | 44.47 / 95.44 | 11 | 0 | 0 |

### What the measurements show

- **First use.** QStar took 101.27, 121.70, 136.15 and 120.27 ms on the four slow first visits. Zed missed three first visits and one repeat visit. All misses involved the 12,000-line file. One QStar result had a file modification time of 99.79 ms. The primary measure remains the first verified read at 101.27 ms. Two observer gaps are flagged by the analysis script. No sample was dropped.
- **Launch order.** QStar won 47 of 48 pairs when launched second and 22 of 48 when launched first. The editor launched second won all 12 large switches. The median paired saving across all edits was 11.79 ms. There are only six process pairs. Individual edits in one process are correlated.
- **Profiles.** QStar used an isolated returning profile with timing enabled. Zed used its existing profile and displayed a settings migration warning about trailing characters on line 29 during setup. Its settings were left unchanged. The impact is unknown. The small Python fixture tests text editing, without verifying successful execution or language services. System load, background services and caches were uncontrolled.
- **Launch.** QStar took a median 197.34 ms from the launch request to observation of its workspace callback. Its first scored launch after local signing took 830.25 ms. Zed took a median 299.10 ms to its first-frame log. The two markers measure different events so there is no launch winner. All twelve launches exceeded 100 ms. QStar reached window creation a median 129.47 ms after entering main. A full clean-install comparison is still outstanding.
- **Large files.** QStar spent a median 1.69 ms preparing the tab on first visits. The accessible index took 3.86 ms and emitting its children took 4.60 ms across the observed frames. The write marker took 0.24 ms. These partial timings may overlap. The median time before dispatching Save was 81 ms for QStar and 74 ms for Zed. Profiling the main thread and system accessibility adapter during that interval would help explain the remaining cost.
- **Memory.** The previous four pairs measured 190.2 MB for QStar and 222.5 MB for Zed on the main process alone. The final change affects Live Preview, which was closed during the comparison. Memory was not remeasured after that change. Whole-process-tree and long-session memory remain unverified.

### Resolution of the 12 failures

Once local listeners worked again, 11 tests passed unchanged. The original Live Preview reload test then failed because the native file watcher could not start. The release now uses a background file metadata check only when Live Preview is running and its native watcher fails to start. It skips symlinks and heavy generated folders and slows polling on expensive trees. Changes with identical timestamps and sizes may escape this fallback. Large projects may take longer to refresh. The original test now passes, including CSS-only refresh. A new test covers removal and same-size edits within a second.

The release application suite passed in parallel and serially with **330 passed, zero failed and nine ignored** each time. All twelve previously failing cases passed three further runs, for 36 of 36 checks. Two ignored Python notebook tests passed separately. Seven ignored cases remain unverified. No test was disabled to obtain these results. The macOS release build, host checks and Windows GNU cross-check passed. The normal bundle settings were restored and its local signature verified. Windows and Linux installation, system upgrades and clean-machine operation still require native verification.

The archive's `confirmation` directory contains the six new rounds. The `latency` directory contains the previous experiment, the memory sample and the test histories. Each directory preserves its own measurement scripts. The patch includes the first-run setup review described below. The installed application and original repository remain unchanged.

## Previous comparison on 21 December

**21 December 2026 · The under-100 ms target remains open.** QStar completed 90 of 96 editing workflows in less than 100 ms. Zed completed 92. QStar was quicker in 68 matched pairs and Zed in 28. Both editors exceeded the limit on launch. This run does not establish overall superiority or feature parity.

### Paired comparison

Six rounds alternated launch order. Each editor restored four tabs, visited each twice and wrote 96 verified edits in total. Both editors used the same starting contents and key sequences. The two most recent experiments inserted x at the start of the file to avoid differences in wrapping. Compare the editors within this run. Differences in system load and timing prevent attributing differences across runs to code alone. Times include delivery of keyboard commands. The editing endpoint is the first read of the correct file bytes. It does not measure physical display latency or a durable disk flush.

| Workflow | Pairs | QStar median / p95 ms | Zed median / p95 ms | QStar ≥100 ms | Zed ≥100 ms |
|---|---:|---:|---:|---:|---:|
| All edits | 96 | 43.54 / 104.07 | 54.73 / 95.81 | 6 | 4 |
| Plain text only | 72 | 45.02 / 107.08 | 55.41 / 115.35 | 6 | 4 |
| Switch, navigate, edit and save | 48 | 65.74 / 107.17 | 75.25 / 124.35 | 6 | 4 |
| Edit and save on active tab | 48 | 26.09 / 41.81 | 42.59 / 55.1 | 0 | 0 |
| Switch to Python | 12 | 58.93 / 78.54 | 73.54 / 89.58 | 0 | 0 |
| Switch to 3 lines | 12 | 63.87 / 71.41 | 75.85 / 115.35 | 0 | 1 |
| Switch to 1,500 lines | 12 | 75.01 / 104.07 | 68.67 / 78.55 | 1 | 0 |
| Switch to 12,000 lines | 12 | 92.02 / 133.48 | 80.93 / 156.08 | 5 | 3 |
| 12,000 lines, first switch | 6 | 107.13 / 133.48 | 103.1 / 156.08 | 4 | 3 |
| 12,000 lines, repeat switch | 6 | 78.71 / 101.04 | 76.44 / 83.16 | 1 | 0 |
| 12,000 lines, active tab | 12 | 38.04 / 45.77 | 42.79 / 58.12 | 0 | 0 |

### What changed since the previous comparison

GPUI and the macOS accessibility adapter receive the full text and selection. AccessKit node clones now share their properties until a change requires a private copy. The multi-line editor reuses complete text runs when the line at the same position has identical bytes. It still computes the selection every frame. The bounded cache and the fallback for carriage returns and long lines remain. Retaining complete nodes costs memory when a tab is inactive. The patch does not change animation settings.

Added optional timings for tab loading, preparation, accessible text processing and saves. They are off in the normal app. An opt-in setup review now checks commands on first use and on request.

Across six launches the median interval from app running to toolkit ready went from 5.68 to **6.0 ms**. Entry to first workspace callback went from 167.58 to **216.3 ms**. The external request to QStar's callback took a median **264.01 ms**. Zed's request to its first-frame log took **324.76 ms**. Those endpoints differ. Both include the first launch of the scored series. Both apps had run before scoring.

The same Mac ran both builds, with an isolated profile for QStar and the installed Zed profile in restricted mode. Pyright was available to QStar. Background load and language services were uncontrolled. The memory check is separate from the timing run. The results for this run are in the archive's `latency` folder. The older folder named `final` is retained for reproducibility.

### Where time went

- **Large files.** QStar's median for the 12,000-line switch, navigation, edit and save fell from 135.75 to 92.02 ms across the two most recent experiments. The median before dispatching Save fell from 101 to 56 ms. The new build still lost on median to Zed at 80.93 ms. QStar missed the target four times on first visits and once on a repeat visit. It also missed one repeat visit to the 1,500-line file. Zed missed three large-file visits and one small-file visit.
- **Order effect.** QStar won 43 of 48 edits when Zed launched first and 25 of 48 when QStar launched first. On the large switch the second editor to launch won every pair. This makes a blanket speed claim unreliable. Across all edits the median paired advantage was 14.21 ms for QStar. On active tabs QStar won 40 of 48 and all edits in both editors finished in less than 100 ms.
- **Inside QStar.** Observed median tab preparation took 1.02 ms on large-file switches, including time to load the tab. Preparing the accessible index took 1.91 ms and emitting its children took 5.13 ms, summed over the frames observed per switch. Preparing the save took 0.18 ms. Ten of 12 write markers arrived within the measurement window, with a median of 0.26 ms. These figures exclude much of the operating system, keyboard delivery, rendering, event queue, adapter and observer work. The measured intervals can overlap. They do not account for the entire delay.
- **Startup.** The first scored QStar launch took 882.26 ms, included in the table. In the median run, the app was running 123.67 ms after entering main, already over budget before toolkit setup and window creation. Separately, an empty profile while compilation was in progress took 768.30 ms from main to the first callback. There is no paired clean-profile Zed sample. Neither editor has demonstrated a sub-100 ms launch.
- **Memory.** On four fresh pairs, after cycling through all tabs and returning to Python, QStar used a median 190.2 MB and Zed 222.5 MB in Activity Monitor. QStar was lower in three pairs, higher in the fourth. QStar ranged from 184.4 to 204.1 MB and Zed from 172.9 to 234.2 MB. This compares the second complete readings of main processes only. Timing varied and language servers and other helpers were excluded. The previous QStar median was 194.65 MB. This sample is too small to attribute that difference to the patch.

### Development tool setup

The working build opens **Development tools** on first launch. The Windows installer offers to open this review at the end of setup. Interactive Windows and Linux install scripts request it when opening QStar. On macOS, opening the app with a new profile shows the same review. Existing users can choose **Review Development Tools** in the application menu or **Setup: Review Development Tools** in the command palette. The scan runs on a background worker only when the review opens.

| Platform | Commands checked | Managed commands | Separate setup | Operating system |
|---|---:|---:|---:|---:|
| Windows | 103 | 90 | 12 | 1 |
| macOS | 124 | 115 | 4 | 5 |
| Linux, APT on Ubuntu or Mint | 123 | 97 | 23 | 3 |

These are commands, not unique packages. One compiler package can supply multiple commands. **Install or update all** uses the listed package channels in a local terminal after the user clicks. It can affect existing projects and download several GB. Package managers can prompt for privileges, licences and other choices. They select the latest available package in their configured channel. Some packages specify a release family. A Python installed through another provider may remain alongside the managed version. Tools unavailable in the configured repository, missing managers and failed installs require attention. No broad system upgrade is requested.

On this Mac an empty profile showed **33 of 124** commands found, including Python and the C and C++ compilers. Continuing to the welcome tour worked without approving installs. The application menu and command palette both reopened the review. The review checks command presence and does not validate every version, remote runtime or project environment. QStar still needs appropriate toolchains to execute and debug code. No package changes were made. A full install or upgrade on a clean computer has not been verified. The Windows and Linux workflows now include launch checks with restricted PATHs. They have not been run here.

### Verification and limitations

- On 21 December the serial and parallel release runs each returned **317 passed, 12 failed and 9 ignored**. Seven Live Share tests, three local HTTP updater tests, one Live Preview test and one instance forwarding test failed to open local listeners with OS error 1. On 22 December the same code could open listeners. Eleven of those tests then passed unchanged. Live Preview exposed a second problem starting the macOS FSEvents watcher. See the resolution and verification at the top of this report and the exact names in `latency/listener-errors.csv` and `latency/listener-rechecks.csv`.
- All 15 selected editor and accessibility tests passed. A new test initially expected a missing newline. The original text included the newline and the implementation preserved it. The corrected test checks both unchanged and edited rows. The AccessKit library passed 341 tests using a minimal offline manifest pointing at the same source because optional Python bindings were unavailable in the local registry.
- Five setup checks passed in isolation, including simulated empty and populated tool lists, invalid package names, Bash syntax and failure recovery with mock managers. Four of those checks are part of the application suite. The other uses an empty search path. Simulations do not confirm package availability or every native installation. The two comparison harness checks passed.
- An input interruption left the first attempt at round three incomplete. Its 15 completed visits are preserved in the telemetry and the separate interrupted dispatch file. Only verified benchmark bytes were reset to the end of round two. The entire third round was repeated. All 192 scored file versions matched the expected bytes. One observer gap overlapped a 104.07 ms QStar workflow. Using modification times instead would still yield six misses for QStar and four for Zed. No scored outlier was removed.
- The working app's normal launch settings and local signature were restored and verified. The installed app and original repository were unchanged. The results do not establish full feature parity, a universal speed lead, or compliance with the first-use limit. Promotional comparisons remain on hold.


## Previous results from the text snapshot pass

**21 December 2026 · The under-100 ms target remains open.** QStar completed 83 of 96 editing workflows in less than 100 ms. Zed completed 92. QStar was quicker in 67 matched pairs and Zed in 29. Both editors exceeded the limit on launch. This run does not establish overall superiority or feature parity.

### Paired comparison

Six rounds alternated launch order. Each editor restored four tabs, visited each twice and wrote 96 verified edits in total. Both editors used the same starting contents and key sequences. The new run inserted x at the start of the file instead of appending it to the first line. This avoids different wrap points. Compare the editors within this run. The changed insertion location and the time gap prevent attributing differences across runs to code alone. Times include delivery of keyboard commands. The editing endpoint is the first read of the correct file bytes. It does not measure physical display latency or a durable disk flush.

| Workflow | Pairs | QStar median / p95 ms | Zed median / p95 ms | QStar ≥100 ms | Zed ≥100 ms |
|---|---:|---:|---:|---:|---:|
| All edits | 96 | 42.82 / 139.58 | 55.61 / 90.91 | 13 | 4 |
| Plain text only | 72 | 44.11 / 144.76 | 55.9 / 100.86 | 13 | 4 |
| Switch, navigate, edit and save | 48 | 67.21 / 150.56 | 73.74 / 138.83 | 13 | 4 |
| Edit and save on active tab | 48 | 27.25 / 42.68 | 41.17 / 55.39 | 0 | 0 |
| Switch to Python | 12 | 53.4 / 72.14 | 66.06 / 90.91 | 0 | 0 |
| Switch to 3 lines | 12 | 55.03 / 66.96 | 70.68 / 88.54 | 0 | 0 |
| Switch to 1,500 lines | 12 | 80.01 / 101.3 | 73.74 / 89.07 | 1 | 0 |
| Switch to 12,000 lines | 12 | 135.75 / 160.12 | 82.29 / 157.32 | 12 | 4 |
| 12,000 lines, first switch | 6 | 147.66 / 160.12 | 119.85 / 157.32 | 6 | 4 |
| 12,000 lines, repeat switch | 6 | 113.46 / 134.91 | 74.93 / 81.62 | 6 | 0 |
| 12,000 lines, active tab | 12 | 39.4 / 50.86 | 41.51 / 55.39 | 0 | 0 |

### What changed since the previous comparison

The editor now reuses the full accessible value while the underlying Ropey text is unchanged. An edit, even a replacement with the same byte length, invalidates the snapshot. The previous size and row caps remain in force. The snapshot shares storage with the document and may retain old chunks until the next refresh. Screen readers still receive every line and the selection. No animation settings changed.

QStar no longer builds a line-offset table when there are no Git changes to show. It skips scope analysis when a document contains no symbols. The breadcrumb index still updates after a background scan, but an unchanged visible path no longer triggers a window redraw. Test discovery compiles each regular expression only on first use of that language.

Across six launches the median interval from app running to toolkit ready went from 5.44 to **5.68 ms**. Entry to first workspace callback went from 180.08 to **167.58 ms**. The external request to QStar's callback took a median **209.34 ms**. Zed's request to its first-frame log took **311.91 ms**. Those endpoints differ. Both include the first launch of the scored series. Both apps had run before scoring.

The same Mac ran both builds, with an isolated profile for QStar and the installed Zed profile in restricted mode. Pyright was available to QStar. Background load and language services were uncontrolled. The memory check is separate from the timing run. The latest results are in the archive's `rerun` folder. The older folder named `final` is retained for reproducibility.

### What still takes too long

**Large-file switching.** All 12 QStar switches into the 12,000-line file and one into the 1,500-line file took at least 100 ms. Zed missed four large-file switches. In the larger file, QStar took a median 101 ms to dispatch the switch, navigation and edit before save, compared with Zed’s 54 ms. From the save command to verified bytes the medians were 34.32 and 30.63 ms. These separate medians do not add to a median total. Once the large tab was active, QStar’s median edit and save took 39.40 ms. Further work should separate input queueing, editor layout and accessibility tree construction during tab changes.

**Rendering.** QStar’s 12 internal large-tab callbacks ranged from 23.03 to 91.73 ms. The complete actions still exceeded the limit. No equivalent Zed callback was collected. Input-to-display latency cannot be inferred from either the callback or a file read.

**Order matters.** QStar won 42 of 48 editing pairs when Zed launched first and 25 of 48 when QStar launched first. Over all six rounds QStar won 40 of 48 active-tab pairs and only two of 12 large-file switch pairs. These are repeated observations in six sessions. The 95th percentile across all edits favoured Zed. The paired median difference favoured QStar by 9.09 ms.

**Memory.** Activity Monitor showed 194.65 MB for QStar versus 224.85 MB for Zed, a 13.4% lower median for QStar’s main process. Four fresh pairs alternated order, visited every tab and returned to Python. The second complete readings ranged from 156.7 to 220.0 MB for QStar and 224.1 to 225.7 MB for Zed. Observation intervals varied and excluded helper processes, including Pyright. QStar’s previous median was 186.4 MB. These runs do not establish a RAM improvement from the changes.

### Checks and exclusions

- Both release test runs returned **313 passed, 12 failed and 9 ignored**. The new Git gutter test passed. All 12 failures matched the pre-change run. Seven Live Share tests, three updater tests, live preview and instance forwarding encountered OS error 1 when opening listeners. A standalone loopback bind failed on ports 0 and 18500. These network features remain unverified. See `rerun/listener-errors.csv` for source locations.
- All 14 selected toolkit tests passed. A first version of the new memory-sharing test used an inline string below the 4 KiB threshold and failed pointer equality. The corrected test uses a 5 KiB Unicode input and retains the original assertions, including same-size replacement. The correction only touched test code.
- One run was interrupted during the second round. A second attempt produced different bytes because the line-end shortcut stopped at different columns. Both are preserved separately and excluded in full. During the interruption Zed reported a settings migration error at line 29, column 1. No Zed settings were edited. The installed profile and the warning limit comparisons to these conditions.
- All 192 scored file versions matched the expected bytes. Using file modification time would change one result for each editor, leaving 12 misses for QStar and three for Zed. One polling gap overlapped a QStar switch that still finished within the limit. Every scored outlier is retained.
- The test profile was removed from the working bundle and its local signature verified. The installed application and original repository were unchanged. The evidence does not support an overall performance claim for publication.


## Previous results from the font optimisation pass

**21 December 2026 · The under-100 ms target remains open.** QStar completed 80 of 96 editing workflows in less than 100 ms. Zed completed 91. QStar was quicker in 56 matched pairs and Zed in 40. Both editors exceeded the limit on launch. This run does not establish overall superiority or feature parity.

## Where the application suite failed

The suite runs automated checks on the QStar code. A failure here counts one test case. It does not count an editor crash or a slow benchmark trial. The latest release had **312 passed, 12 failed and 9 ignored** both in parallel and with one test thread. The same 12 cases failed on the previous build. Each now reports OS error 1, `Operation not permitted`, while opening a TCP listener.

| Area | Tests | Where setup stopped | What remains unverified |
|---|---:|---|---|
| Live Share | 7 | src/collab.rs, Host::start at lines 461–462 or the test listener at 915 | Host and guest synchronisation, file boundaries, access tokens, protocol versions, message integrity, confidentiality and connection floods |
| Updater | 3 | src/update.rs, local HTTP server at 845 | Installing a verified test bundle and rejecting a bad checksum or wrong version |
| Live preview | 1 | src/live_server.rs, Server::http in LiveServer::start | Serving the page, injecting reload support and refreshing it |
| File handoff | 1 | src/instance.rs, TcpListener::bind at 119 | Sending paths to the running instance on Windows and Linux. macOS normally uses Apple Events. |

The execution environment also denied independent loopback binds on an OS-selected port and on port 18500. Serial execution rules out contention between these tests as the explanation for the repeated permission error. The features still need a run on a host that permits the listeners. The live preview test tries ports 18500 through 18519. Its “no free port” summary masks the permission error.

Previously the handoff listener silently returned on failure, so the test reported a later forwarding assertion. QStar now propagates the setup error and logs it on platforms using this listener. A separate test checks paths with spaces and Unicode, line and column numbers, new windows and malformed input without a socket. That extra passing test explains the rise from 311 to 312. All network assertions remain enabled. The trials archive lists every failing case and source location in `diagnostics/listener-errors.csv`.

### Paired comparison

Six rounds alternated launch order. Each editor restored four tabs, visited each twice and wrote 96 verified edits in total. The starting contents, key sequences, file checks and order reversal match the previous run. Times include delivery of keyboard commands. The editing endpoint is the first read of the correct file bytes. It does not measure physical display latency or a durable disk flush.

| Workflow | Pairs | QStar median / p95 ms | Zed median / p95 ms | QStar ≥100 ms | Zed ≥100 ms |
|---|---:|---:|---:|---:|---:|
| All edits | 96 | 50.79 / 160.34 | 52.42 / 114.26 | 16 | 5 |
| Plain text only | 72 | 55.62 / 161.44 | 53.2 / 119.23 | 16 | 5 |
| Switch, navigate, edit and save | 48 | 72.75 / 164.2 | 75.16 / 126.55 | 16 | 5 |
| Edit and save on active tab | 48 | 27.96 / 59.9 | 42.71 / 51.7 | 0 | 0 |
| Switch to Python | 12 | 57.74 / 76.14 | 74.18 / 83.02 | 0 | 0 |
| Switch to 3 lines | 12 | 59.64 / 80.1 | 72.48 / 82.59 | 0 | 0 |
| Switch to 1,500 lines | 12 | 84.75 / 112.08 | 75.75 / 93.98 | 4 | 0 |
| Switch to 12,000 lines | 12 | 132.71 / 191.38 | 91.38 / 167.79 | 12 | 5 |
| 12,000 lines, first switch | 6 | 160.89 / 173.08 | 122.89 / 167.79 | 6 | 5 |
| 12,000 lines, repeat switch | 6 | 116.03 / 191.38 | 73.97 / 91.44 | 6 | 0 |
| 12,000 lines, active tab | 12 | 47.05 / 82.27 | 42.19 / 60.09 | 0 | 0 |

### What changed since the previous comparison

Two unscored launches spent 95.12 and 87.97 ms on theme initialisation. The working macOS build now checks the default monospace family directly with Core Text, verifies the returned name and asks GPUI which system UI font it resolved. Missing or substituted families retain the installed-font fallback. Other platforms retain the empty-font guard. QStar also reuses indentation detection when opening a file and walks visible minimap rows in sequence, capping character counts at the drawable width. Animation settings, accessibility and the editor's font choices are unchanged.

Across six launches the median interval from app running to toolkit ready went from 89.16 to **5.44 ms**. Entry to first workspace callback went from 250.64 to **180.08 ms**. The external request to QStar's callback took a median **221.61 ms**. Zed's request to its first-frame log took **289.14 ms**. Those endpoints differ. Both include the first launch in the series.

The same Mac ran both builds, with an isolated profile for QStar and the installed Zed profile in restricted mode. Pyright was available to QStar. Background load and language services were uncontrolled. The memory check is separate from the timing run. The latest results are in the archive's `followup` folder. The older folder named `final` is retained for reproducibility.

### Why the target remains open

- **Startup improved.** QStar’s median time from program entry to the first workspace callback fell by 28.2%. The app took a median 100.25 ms just to enter the running state. The first launch after signing took 801.49 ms from request to callback, including 207.03 ms from entry. That observation stays in the results. The remaining time includes platform launch and observation overhead.
- **Large-file switching remains slower.** QStar exceeded 100 ms on all 12 switches to 12,000 lines and four switches to 1,500 lines. It took a median 91 ms before save dispatch and 44.68 ms from dispatch to verified bytes on the largest file. Zed took 64 ms and 36.67 ms. Segment medians need not add to the total. The largest repeat-visit difference is before saving, 85.5 versus 32.5 ms. That makes tab activation and input handling the next areas to profile. The six available QStar activation callbacks took 43.82–81.73 ms, but only appeared when QStar opened second. They do not establish a display guarantee.
- **The slowest edits got slower.** Compared with the preceding run, QStar’s overall editing median rose from 45.76 to 50.79 ms and its p95 rose from 143.58 to 160.34 ms. Zed’s corresponding values also rose, from 50.74 to 52.42 ms and 100.66 to 114.26 ms. Neither result isolates the effect of the minimap change. The 72 plain-text pairs split 36 each. Both editors finished every active-tab edit and save under 100 ms.
- **Observer sensitivity.** All 192 edits matched the expected bytes. Counting file modification instead of the first verified read would move two QStar observations below the threshold, from 102.68 and 102.06 ms to 99.96 and 99.92 ms. Zed had one observer gap during a 167.79 ms trial. It also missed at 165.49 ms by modification time. All observations are retained.
- **Memory.** Four separate matched launches alternated order and visited all four tabs before returning to Python. Activity Monitor showed median main-process memory of **186.4 MB for QStar and 224.9 MB for Zed**, 17.1% less for QStar. The follow-up readings ranged from 174.4 to 210.8 MB and 220.4 to 227.1 MB respectively. The first complete and follow-up readings are in `followup/memory.csv`. Sampling intervals varied. Pyright and other helper processes are excluded. The previous build’s reading was 180.65 MB. These samples do not show that the latest change reduced QStar’s memory use.

The working bundle was restored to its normal configuration and its signature verified. The installed application was unchanged. Publication remains on hold pending the performance target and further verification.


## Previous paired comparison on 21 December 2026

QStar finished first in 59 of 96 pairs. Zed finished first in 37. A pass requires less than 100 ms on every trial, including the first visit. The figures below include every scored round and every outlier.

| Workflow | Pairs | QStar median / p95 ms | Zed median / p95 ms | QStar ≥100 ms | Zed ≥100 ms |
|---|---:|---:|---:|---:|---:|
| All edits | 96 | 45.76 / 143.58 | 50.74 / 100.66 | 13 | 5 |
| Switch, navigate, edit, save | 48 | 72.92 / 155.73 | 75.53 / 137.9 | 13 | 5 |
| Edit and save on active tab | 48 | 28.35 / 60.64 | 40.95 / 48.97 | 0 | 0 |
| Save portion of the above | 96 | 22.28 / 56.07 | 31.94 / 46.75 | 1 | 0 |
| Switch workflow, Python | 12 | 53.92 / 74.69 | 69.57 / 96.59 | 0 | 0 |
| Switch workflow, 3 lines | 12 | 57.23 / 80.28 | 68.49 / 97.21 | 0 | 0 |
| Switch workflow, 1,500 lines | 12 | 85.5 / 101.63 | 76.08 / 137.9 | 2 | 1 |
| Switch workflow, 12,000 lines | 12 | 125.6 / 162.01 | 82.35 / 165.04 | 11 | 4 |
| Active edit, 12,000 lines | 12 | 44.43 / 67.47 | 42.84 / 51.89 | 0 | 0 |

### Progress across the three runs

| QStar build tested | QStar / Zed large switch median ms | QStar / Zed workflow misses | QStar / Zed launch marker median ms |
|---|---:|---:|---:|
| Before this work | 257.23 / 83.47 | 26 / 7 | 288.81 / 283.72 |
| Accessibility and saving | 121.89 / 76.1 | 11 / 3 | 292.64 / 305.72 |
| Also session loading and decoration updates | 125.6 / 82.35 | 13 / 5 | 303.58 / 332.96 |

**What changed in the working release**

- QStar indexes accessible text in contiguous arrays. On an edit, it reuses grapheme lengths and word boundaries for byte-identical lines. The original path handles carriage returns, long lines and unsupported clusters. Each eligible editor can keep one snapshot for up to 1 MiB of text and 32,768 logical rows. This costs memory while the snapshot is retained. The full text stays available to accessibility clients.
- Saving reuses one text snapshot when whitespace cleanup makes no edits. Plain UTF-8 with LF line breaks can use borrowed bytes. Other encodings and line endings still use their original conversion path. QStar skips an ineligible local-history copy if there is no smaller previous version to keep. Disk writes still run synchronously.
- The settings worker loads the session manifest during platform initialisation. Identical decoration sets and empty appends leave the interval index and editor notification state unchanged. No animation or rendering-quality setting was altered.

**How to read the results**

The baseline method below also applies to these two follow-up comparisons. Each began with identical synthetic files, two extra x characters per first line and Python active. Each restored session visited all four tabs twice. The same keyboard and file-observer procedure verified all 384 follow-up saves. File visibility includes input dispatch and queueing. Physical key-to-display latency and durable flush remain separate questions.

Both editors used the same Mac. Runs at different times can vary in background activity. Zed kept its installed profile and the project was set up in restricted mode. QStar used its own test profile with Pyright available. Neither the project language servers nor the startup events were equivalent. QStar logs its first workspace callback, while Zed logs a rendered frame. The first launch after signing is included. The final pass additionally records QStar startup phases. These measurements do not establish a startup winner. The earlier RAM and typing results were collected on other builds. They cannot establish current total memory, scrolling, language-server performance or feature parity.

The evidence archive contains separate baseline, first-pass and final folders. Each includes the original dispatch clock, observer data, fixtures, three CSVs and a Python reanalysis script. The final folder also contains startup.csv and stages.py. The test profile is removed from the working bundle after collection.

### Results that still block release

**Large files.** The 12,000-line switch, navigate, edit and save median fell 51.2% from the original 257.23 ms. The first-pass median was 121.89 ms, so the second pass did not demonstrate another improvement on this workload. Final first visits took 151.41 ms for QStar and 116.06 ms for Zed. Repeat visits took 111.26 ms and 77.19 ms. All 13 QStar misses were switches into the two larger files. QStar's median was 86.0 ms before save dispatch and 36.39 ms after it on the largest file. Zed recorded 53.5 ms and 30.50 ms respectively. Segment medians do not add to a median total. On the 72 plain-text workflows alone Zed had the lower median at 51.32 ms against QStar's 55.71 ms.

**Initial response.** All six available QStar activation-to-frame callbacks on the large file fell below 100 ms, ranging from 17.412 to 64.684 ms. Only the three rounds that launched QStar second emitted matching callbacks. There was no equivalent Zed tab trace. These callbacks do not prove a physical key-to-screen guarantee. Both editors completed all 48 active-tab edits and saves within 100 ms.

**Startup.** GPUI Kit finished initialising a median 176.20 ms after QStar entered main. The earliest of six was 159.38 ms. The interval from the app running to toolkit readiness alone had a median of 89.16 ms. Waiting for the profile worker after adding fonts took a median 0.025 ms. The interval from completing keyboard shortcuts and menus to entering the window creation callback took another 41.26 ms at the median. The main-to-first-callback median was 250.64 ms. Reducing file I/O alone cannot clear the startup target in these runs. The next profiling work is inside the toolkit and native window creation.

**Observer sensitivity.** The original strict observer check flagged a polling gap above 10 ms during Zed's second-round first switch to the 1,500-line file. The trial is retained and reported as a flag. It took 137.90 ms to the verified read and 135.44 ms to file modification, a miss by either measure. Switching to modification time would change the overall misses from 13 to 11 for QStar and from 5 to 4 for Zed. The primary results use the verified read throughout. All 192 final file versions matched the expected digest.

### Separate memory check with the final build

Activity Monitor showed a median of **180.65 MB for QStar and 222.75 MB for Zed**, 18.9% lower for QStar. In each of four new paired launches, both editors visited all four test files, including the 12,000-line document, then returned to the Python tab. The table gives the first complete pair of readings and the follow-up used in the median. The sampling interval varied. The Memory column covers each editor's main process only. It excludes Pyright and all other helper processes.

| First editor launched | QStar first / follow-up MB | Zed first / follow-up MB |
|---|---:|---:|
| Zed | 180.7 / 180.8 | 226.3 / 226.2 |
| QStar | 180.7 / 181.0 | 221.2 / 221.1 |
| Zed | 160.7 / 160.9 | 223.8 / 223.3 |
| QStar | 181.0 / 180.5 | 222.9 / 222.2 |

### Verification and scope

The release compiled offline. All 12 targeted GPUI tests passed with the test-support feature, including Unicode cluster navigation, selection, long-line fallback and decoration updates. The application suite reported 311 passes, 12 failures and 9 ignored tests. The same 12 tests failed on the baseline. Eleven reported OS permission errors and the remaining local instance forwarding test failed its assertion. Process enumeration was blocked, preventing the full controlled CPU and language-server protocol. The test environment was removed from the app bundle and its local signature verified. The installed application was left untouched.

## Baseline paired editing trials on 21 December

**Which delay?** The earlier key-to-frame test in section 2 recorded a median of 12.5 ms for Zed and 12.2 ms for QStar. Its approximate 99th percentiles were 35 and 50 ms respectively. This baseline test measures whole actions, including input delivery and writing the expected content. It cannot update the key-to-frame figures.

| Workflow | Pairs | QStar median / p95, ms | Zed median / p95, ms | QStar ≥100 ms | Zed ≥100 ms |
|---|---:|---:|---:|---:|---:|
| All editing workflows | 96 | 55.19 / 270.72 | 49.97 / 110.37 | 26 | 7 |
| Switch tab, navigate, edit and save | 48 | 86.37 / 288.41 | 74.18 / 137.11 | 20 | 6 |
| Edit and save on the active tab | 48 | 32.71 / 112.16 | 38.02 / 49.89 | 6 | 1 |
| From save dispatch only, included above | 96 | 27.87 / 109.23 | 28.42 / 43.24 | 10 | 2 |

Zed was quicker in 51 of 96 pairs. QStar won 45. The worst observed times were 165.98 ms for Zed and 294.03 ms for QStar. In the first circuit QStar missed 14 of 48 and Zed missed 6. In the repeat circuit they missed 12 and 1 respectively. The first circuit measures each tab's first visit after relaunch, with Python already active at startup. No file had a cold-cache guarantee.

| File and seed size | Switch, edit and save median, QStar / Zed ms | Active edit and save median, QStar / Zed ms | QStar switch wins out of 12 |
|---|---:|---:|---:|
| Python, 5 lines, 98 B | 53.55 / 68.99 | 25.59 / 36.34 | 11 |
| Notes, 3 lines, 180 B | 65.36 / 70.18 | 26.56 / 36.54 | 7 |
| Tyres, 1,500 lines, 90,000 B | 114.54 / 75.22 | 43.01 / 36.44 | 2 |
| Timing, 12,000 lines, 720,000 B | 257.23 / 83.47 | 89.50 / 42.10 | 0 |

### Where the large-file delay appears

On the first visit the 12,000-line switch workflow took 282.49 ms for QStar and 109.30 ms for Zed at the median. All six QStar trials and four Zed trials missed. On returning, the medians were 240.54 and 76.59 ms. QStar missed all six again. Zed missed none.

Across the 12 visits, elapsed time **before dispatching save** had medians of 168.0 ms for QStar and 53.5 ms for Zed. From save dispatch to verified bytes the medians were 84.11 and 31.64 ms. These separately calculated medians need not sum to the median total. Pending input, UI automation and queued rendering may contribute to either interval.

QStar also reported activation-to-frame callbacks during the large-file workflows in rounds 1, 3 and 5, when it launched second. First visits took 98.425, 193.952 and 90.527 ms. Repeat visits took 32.491, 105.618 and 151.451 ms. The other rounds lacked matching callbacks. Zed had no equivalent tab trace. The available samples establish a QStar breach even on the narrower internal measure. They cannot establish a cross-editor rendering gap.

In QStar's `src/workspace.rs`, `activate` calls `ensure_loaded` before focus and view updates. The deferred path constructs the buffer synchronously. Repeat visits can bypass that work and still miss. `save_buffer` materialises the full text, and `write_file` encodes and writes synchronously on the normal unformatted path. The 720,000-byte file exceeds local history's 256 KiB limit, which rules out its pre-save history read. Profile visible-line layout, text conversion, accessibility and save work separately before attributing the gap. Keep animation, selection, Unicode and undo behaviour intact.

### Launch and controls

On the M4 MacBook Air with 16 GB and macOS 27.2, six fresh process launches each produced median request-to-log times of **283.72 ms for Zed 1.33.0** and **288.81 ms for the QStar 0.9.6 working release**. Ranges were 274.23–331.09 and 269.55–342.62 ms. All 12 exceeded 100 ms. Zed logged its first rendered frame. QStar logged its next-frame callback after workspace construction. Different events, log flushing and automation overhead preclude a startup ranking or a claim about time to usable pixels.

- Each editor restored its own identical four-file folder. Zed launched first in odd rounds and QStar in even rounds. For each file, the first circuit followed launch order and the second reversed it. The same navigation sequence moved to the end of line one, inserted x and saved. A second x and save followed an active-document check. Two pilot edits per file and a project-trust prompt preceded scoring.
- A local observer slept 2 ms between polls and timestamped each completed read before hashing. All 192 expected byte lengths and SHA-256 digests matched. Final folders were byte-identical. No poll interval over 10 ms overlapped a scored editing workflow. Using file modification time instead of the read timestamp reproduced the 26 and 7 misses. Neither measure tests durable flush.
- QStar used an isolated profile with tour and updates off, demand tracing on and Pyright available. Zed kept its installed settings, a settings migration warning and restricted mode without project language servers. Both apps ran during the edits. Background visibility, accessibility overhead and server activity could differ. Plain text alone yielded 26 misses out of 72 for QStar and 7 for Zed. This comparison leaves the fully controlled protocol in section 1 outstanding.
- The 95th percentile uses nearest rank. These are six paired sessions with repeated observations per process. The results describe this workload. They do not estimate performance across all projects. The sandbox denied process enumeration for the full CPU and language-server harness. Fresh key-to-frame, scrolling, total RAM and feature parity remain unverified.
- **Evidence** is in `QStar-Zed-Trials.zip`. Run `python3 check.py` after extraction to rebuild the three CSVs from dispatch times, observations and seed files. The analysis rejects missing markers and unverified writes. The test used one working app. After restoring its launch configuration, its signature passed verification and its executable SHA-256 matched the pre-test value. That baseline measurement preceded the product changes above.

## Earlier small-file trials on 21 December

QStar led on the two measures below. The earlier small-file feature callbacks stayed under 100 ms in this run. Startup exceeded the limit in all six four-file launches. The larger workload above supersedes any general conclusion about first use.

| Observed median | QStar working release | Zed 1.33.0 | Difference |
|---|---:|---:|---:|
| Save a small text edit, 10 pairs | 10.98 ms | 18.26 ms | 39.9% lower |
| Main process memory, 4 fresh pairs | 173.85 MB | 228.85 MB | 24.0% lower |

**Save test.** The same Mac drove each editor through its normal UI. Each round changed a lap range containing a Unicode dash, then sent ⌘S. Zed went first in odd rounds. The clock started just before dispatch. A file observer polling at 5 ms recorded the start of the read that verified the expected text. All 20 saves matched. The measurement includes automation, scheduling and polling and excludes the earlier paste, physical display latency and durable storage flush. QStar won 9 of 10 pairs. The active file contents matched. The surrounding sessions differed, with the four-file folder restored in QStar and individual files open in Zed.

| Save samples in round order, ms | Values |
|---|---|
| QStar | 13.49, 6.88, 12.31, 11.69, 13.28, 10.08, 9.10, 8.02, 12.76, 10.26 |
| Zed | 12.01, 22.74, 13.71, 12.91, 25.80, 10.63, 16.74, 19.79, 20.71, 23.89 |

An earlier six-pair check in a separate window produced medians of 12.6 ms and 20.2 ms respectively. Those samples are excluded from the final ten.

**Memory test.** Both apps started fresh in each round, restored byte-identical four-file projects, visited strategy.txt, tyres.txt and weather.txt with ⌘⌥→ and returned to delta.py. All tab transitions were checked. Activity Monitor's Memory column supplied the following main-process samples. First readings followed the tab cycle, with a second sample roughly 6–12 seconds later. The table above uses the second sample.

| First editor opened | QStar first / later MB | Zed first / later MB |
|---|---:|---:|
| Zed | 162.5 / 161.9 | 193.0 / 229.2 |
| QStar | 185.3 / 186.0 | 194.8 / 217.8 |
| Zed | 161.8 / 162.2 | 232.8 / 230.1 |
| QStar | 193.3 / 185.5 | 217.9 / 228.5 |

Both apps used their own window geometry. QStar had an isolated profile with the tour and update checks off, default visuals and Pyright visible. Zed used its installed profile and displayed a settings migration warning about trailing characters at line 29. Its settings were left alone. Language-server parity was unverified. The readings exclude every child process. The main-process memory difference varied with launch order. No inference about total RAM or large repositories follows from this test.

### Strict latency check

QStar's opt-in trace times work from its handler to the next GPUI frame callback after the workspace builds the view, except where noted. The first tab activation starts after the initial file load. These timings cannot establish physical input-to-display latency or completion of language-server indexing.

| Working build event | Samples | Median ms | Maximum ms |
|---|---:|---:|---:|
| Main entry to first frame callback | 6 | 243.960 | 317.411 |
| Initial restored Python tab activation | 6 | 91.587 | 98.880 |
| First activation of deferred text tab including load | 18 | 13.788 | 23.628 |
| Quick Open, symbols and command palette | 4 | 9.999 | 23.811 |
| Project TODO results on four files | 1 | 23.527 | 23.527 |
| Terminal panel on first use | 1 | 25.116 | 25.116 |
| First terminal wake-up from terminal construction | 1 | 38.845 | 38.845 |
| Subsequent terminal toggles | 3 | 8.032 | 19.459 |

Startup values in ms were 317.41, 237.52, 263.86, 230.14, 250.40, 236.19. Initial Python activation values were 89.34, 90.84, 92.34, 86.99, 95.29, 98.88. An earlier build recorded 101.162 ms on a different restored Python file. The sessions differ, so this cannot isolate a causal gain. A separate empty-profile launch measured 275.468 ms and was excluded because the app could not read its test settings in Documents. A temporary profile was used for the valid runs. First terminal wake-up signals terminal activity. Shell prompt readiness needs a separate check.

**Reproduction.** Set `QSTAR_CONFIG_DIR` to a writable absolute directory for an isolated QStar session and `QSTAR_TRACE_DEMAND=1` to log intervals. Restore the four files, visit all tabs, open the file and symbol palettes, run TODOs → Show All, then toggle the terminal. Preserve `qstar.log` before relaunch. Run `python3 script/compare-zed/demand.py /path/to/qstar.log` with a complete trace. The check rejects missing required events and delays at or above 100 ms. This run failed on startup. The sandbox denied `ps`, preventing the full controlled CPU, language-server and frame comparison. The separate UI trials above remain exploratory.

### Work deferred until needed

- Shells start on request. Problems, Debug and TODOs can open independently. Hidden panels skip view construction. Active shells continue running when hidden.
- Only a visible TODO panel triggers a project walk. Dismissing it releases the results and signals cancellation between files. In-editor tags stay active.
- Notebook clicks use an active-path channel instead of a 150 ms polling loop. Switching tabs leaves kernel state intact. Test routing with the same notebook open in two windows before release.
- Cursor movement and document changes schedule one cancellable task after 45 ms of rest. The recurring 300 ms timer is gone. Decoration, Git blame and local word scans use shared snapshots on workers. Recovery skips empty passes and checks size before materialising text.
- Cold language-server lookups run on a worker. The status bar reads cached answers. A server can retire after at least 60 seconds with no other client references, checked every 20 seconds. Reopening a project can require fresh indexing.
- Quick Open shares its file list with the workspace and only extracts symbols for a symbol query. Animation timing, glass, minimap, sticky scroll and highlighting remain enabled as configured. Smoothness under sustained load still needs measurement.

## What QStar lacks right now (compared with Zed)

**Speed and resources** (early numbers, see section 2):
1. **Startup.** Historical first frame at 347–395 ms against Zed's 261–269 ms. QStar eagerly constructed every restored editor. The patch defers hidden tabs and overlaps settings I/O with platform initialisation. The cause of the full first-frame gap remains unconfirmed.
2. **Scrolling.** QStar's frames while paging through a long file were slower than Zed's. Cause: every line change redrew the whole window. Fixed in code, not yet re-measured.
3. **Language-server load.** QStar made rust-analyzer do about twice the work while typing (~10–15 s CPU vs ~7–8 s for 264 keys) and use ~100 MB more memory. Cause: QStar sent the whole file on every keystroke. Fixed in code (it now sends only the change), not yet re-measured. Part of the gap is also QStar's semantic highlighting, which is on by default and off in Zed.
4. **Rare slow keystrokes.** 1 key in 100 took ~50 ms to show on screen in QStar vs ~35 ms in Zed. Cause not found yet.
5. **Language sync.** The patch queues changed tab IDs. A 250 ms sync now reads only editors with queued edits and a language server. The performance impact still needs measuring.

**Features:**
6. **Multibuffers.** The patch opens editable results from Find in Files, References and Problems. It uses snapshots and checks for conflicts on save. Live synchronisation between views remains open.
7. **Helix keys.** Selection-first editing is available as an opt-in preview. Full keymap coverage remains open.
8. **AI edits.** The assistant can propose edits across a results tab for review. Autonomous multi-step work and tool execution remain open.
9. **Extension gallery.** The patch adds four searchable offline extensions. Third-party installation still uses Git URLs.
10. **Collaboration.** Live Share already lists participants. The patch adds optional line sharing and following in the same open file. Shared channels, cross-file following and remote selection overlays remain open.
11. **Voice and screen sharing.** Both remain open. A transport, permissions and session controls would need to be designed and tested.

## 1. How to test both, with no partiality

### Rules for a fair test

1. **Same build type.** Both are release builds: QStar from `cargo build --release` (or the release bundle), Zed as shipped (signed by Zed Industries). Neither has debugging, logging or profiling turned on beyond the shared frame timer (rule 4).
2. **Same starting point.** Every run starts each app with a new, empty home folder and settings folder, so neither has caches, history, extensions or indexes from earlier runs. Nothing of the user's own setup is read.
3. **Same settings where the apps differ only by default:**
   - Editor font size 14 in both (QStar's default; Zed's `buffer_font_size: 14`).
   - Updates off in both (QStar `check_for_updates: false`, `auto_update: false`; Zed `auto_update: false`).
   - Telemetry: Zed's turned off (`telemetry.diagnostics/metrics: false`); QStar has none.
   - AI off in both (QStar's is off unless set up; Zed `disable_ai: true`).
   - Zed's folder trusted (`session.trust_all_worktrees: true`). Otherwise Zed doesn't start language servers until you click Trust, and the test would measure Zed doing less.
   - Same language server, the same binary for both: rust-analyzer from `PATH` (QStar finds it there; Zed is pointed at it with `lsp.rust-analyzer.binary.path`).
   - Everything else is each app's own default. This is what a new user gets. Where a default makes one app do more work, it's listed under [Known differences](#known-differences-that-affect-the-numbers), not changed.
4. **Same measuring tools for both.**
   - **Frame time:** both apps are built on GPUI, which has the same timer: `ZED_MEASUREMENTS=1` prints `frame duration` for every frame (`Window::draw` plus `present`). The same code measures both.
   - **Input:** keystrokes come from outside, from `keys` (CGEvent posted to the app's process), with the same text and the same pace for both. Neither app knows it's being tested. Each key is held for 35 ms (20 ms until 23 December), longer than macOS sometimes takes to deliver it.
   - **Latency:** from each key being sent to the end of the first frame after it. This includes waiting for the next display refresh, the same for both.
   - **CPU and memory:** read from the kernel (`proc_pid_rusage`: CPU time and physical footprint), separately for the editor and for its language server. Memory is the middle one of nine readings half a second apart, because the graphics driver takes and gives back some 50 MB as a window draws.
   - **Window on screen:** `winwait` asks the window server, from outside both apps, when the first window appears.
   - **Key to display:** `shown` watches the screen itself for the change a key makes. It checks the frame timer from outside and isn't part of a normal run.
5. **Same window.** Both windows are moved to (100, 60) and sized 1440×900 before measuring. That's the same number of visible lines at the same font size.
6. **Same project.** A Cargo project with a 12,000-line `src/main.rs` and 20 files of 1,500 lines (the same generator as `qstar --bench`). Both open the folder with the cursor at line 6,000 of `main.rs`.
7. **Alternate and repeat.** Runs alternate between the editors, and the one that goes first changes each round, so that heat, battery or background activity hits both the same. Report the median of at least 3 valid runs each, and show every run.
8. **Quiet machine.**
   - Close other apps, plug in power, and **don't touch the Mac while it runs** (about 15 minutes for 3 rounds).
   - macOS stops drawing a window that's covered, and a cursor stops blinking when its window loses focus. If you use the Mac meanwhile, the numbers are wrong.
   - **Keep the screen unlocked.** macOS draws no windows behind the lock screen, for either editor, so a run that meets it is thrown away.
   - The script records which app is in front at the start and end of every phase. A run where the editor wasn't in front, or that drew too few frames, is thrown away and redone.
   - Nothing else heavy (builds, indexing, backups) may run at the same time. An earlier attempt run during a QStar build gave 22 ms frames, which is meaningless.
9. **Report both sides.** Every measure is shown for both apps, including the ones QStar loses.

### What each run measures

| Phase | What happens | Measures |
|---|---|---|
| Startup | Launch with the folder and file | Time to the first frame drawn; time until the window is on screen |
| Settle | 25 s for rust-analyzer to load the project | (not measured) |
| Idle | 20 s doing nothing, editor focused, cursor blinking | Frames drawn, CPU used |
| Typing | 264 keys, "the quick brown fox…" plus Return, 6 times, one key every 40 ms (25 a second) | Frame times (median, p95, p99, max); key→frame latency; editor CPU per key; rust-analyzer CPU |
| Scrolling | Page Down ×40, then Page Up ×40, one every 50 ms | Frame times; key→frame latency; CPU |
| End | After all of the above | Memory (footprint) of the editor and of each process it started |

### Running it

Needs: macOS, Xcode command line tools (for `swiftc`), Python 3, rust-analyzer on `PATH`, Zed in `/Applications`, and QStar built. The terminal app you run it from needs Accessibility permission (System Settings → Privacy & Security → Accessibility) for the keystrokes.

```bash
cargo build --release && script/release-macos.sh   # or point QAPP at any QStar.app
prefix="cmp-$(date +%Y%m%d-%H%M%S)"
QAPP="$PWD/target/release/bundle/QStar.app" bash script/compare-zed/runs.sh "$prefix" 3
python3 -I script/compare-zed/table.py script/compare-zed "$prefix" "${TMPDIR:-/tmp}/qstar-vs-zed/$prefix"-*
```

The scripts are in [`script/compare-zed/`](../script/compare-zed):
- `setup.sh`: the fresh home and settings for each app.
- `launch.sh`: starts it with the frame timer.
- `measure.sh`: one run.
- `runs.sh`: alternating runs, with bad ones redone.
- `analyze.py` and `table.py`: the numbers.
- `keys.swift`, `win.swift`, `cpu.swift`: input, window and kernel readings.
- `pages.swift`, `pages.sh`, `pages.py`: page through the project while the screen is watched, and score it. `runs.sh` builds the tools the first time; to run `pages.sh` on its own, build `pages` with `swiftc -O pages.swift -o pages` first.

Raw files stay in `$TMPDIR/qstar-vs-zed/<run>/` (`frames.txt`, `marks.txt`, `keys-*.txt`, `cpu-*.txt`), so any number can be checked by hand.

### Known differences that affect the numbers

These are left as each app ships, and stated next to the results:

- **Semantic highlighting:** on by default in QStar, off by default in Zed (`semantic_tokens: off`). QStar asks rust-analyzer for more work, which shows up as rust-analyzer CPU and memory. For a like-for-like language-server comparison, add a second set of runs with Zed's `"semantic_tokens": "full"`, or with QStar's semantic highlighting off.
- **Inlay hints:** off by default in Zed.
- The working build starts a shell on first use. Enable **Open terminal on startup** to request one at launch. Record the setting on every run. Keep the default for the primary comparison.
- **What QStar does on its own for the language server.** It starts rust-analyzer with macOS's space-saving memory allocator (`MallocSpaceEfficient=1`), which halves what the server uses, and asks about long files a part at a time. Zed starts the same program without either. These are part of QStar, so they are left on.
- **Even scrolling.** After two equal steps QStar prepares the colors of the next lines between frames. Page Down at a steady pace, as in this test, gets the most out of that. Irregular scrolling gets less.
- **Slowed processor.** Between two keys macOS lowers the processor's speed, so the same frame takes 2 ms during steady work and 8 ms after a pause. This holds for both editors, and it's why frame times here are higher than in a busy loop.
- **Binary:** QStar's release app is universal (Apple silicon + Intel); Zed's download is Apple-silicon only. This matters for size on disk, not speed.
- **First frame:** QStar draws the file at line 6,000 in its first frame. Zed draws its first frame before the file is placed. "Window on screen" is the fairer startup number.

## 2. Early results (not final)

Only runs where both apps stayed in front and drew normally, so few runs. Lower is better everywhere.

| Measure | QStar 0.9.6 | Zed 1.33.0 | Ahead |
|---|---|---|---|
| Startup: first frame | 347–395 ms | 261–269 ms | Zed |
| First frame's own draw time | ~30 ms | ~17 ms | Zed |
| Typing: frame, median | 1.24–1.28 ms | 1.45–1.54 ms | QStar |
| Typing: frame, max | 4.3 ms | 7.5 ms | QStar |
| Typing: key→frame, median | 12.2 ms | 12.5 ms | level |
| Typing: key→frame, p99 | ~50 ms | ~35 ms | Zed |
| Typing: editor CPU per key | ~8.5 ms | ~13.5–15.8 ms | QStar |
| Typing: rust-analyzer CPU (264 keys) | ~10–15 s | ~7–8 s | Zed (see semantic highlighting above) |
| Scrolling: frame, median | 2.6–8.8 ms | 2.1–6.1 ms | Zed |
| Idle 20 s: CPU | ~300 ms | ~100–450 ms | unclear, needs more runs |
| Memory: editor | ~200–290 MB | ~200–255 MB | unclear, needs more runs |
| Memory: rust-analyzer | ~510–530 MB | ~400–440 MB | Zed (see semantic highlighting above) |

## 3. What QStar needs fixed

### Speed and resources

| # | Problem | Cause | Status |
|---|---|---|---|
| 1 | rust-analyzer does about twice the work while typing and holds ~100 MB more | QStar sent the **whole file** (600 KB here) on every change. Zed sends only the edited range. | **Fixed, not yet measured.** `Document::sync` now sends incremental changes when the server takes them (rust-analyzer, clangd and most do). Tests: `incremental_changes_rebuild_the_new_text` (12 fixed cases + 2,000 random edits with multibyte text and CRLF), plus the clangd integration tests. |
| 2 | Scrolling frames slower than Zed's | Moving the cursor to another line redrew the **whole window** (the breadcrumbs and outline follow the line). Page Down changes line every time. | **Fixed, not yet measured.** The window now redraws only when the breadcrumbs' symbols, the test at the cursor or the outline's highlight actually change. |
| 3 | Historical startup gap of 80–100 ms | Eager restoration, file scanning and palette construction all occurred on the UI thread. The settings phase also varied substantially. | Defers hidden tabs, builds selected palettes, overlaps settings loading and moves large scans off the UI thread. Repeat the paired benchmark. |
| 4 | Typing key→frame p99 ~50 ms vs ~35 ms | Root cause unconfirmed | Changed-span detection now compares 256-byte blocks, updates only the differing range of the cached string and calculates one position for insertions. Re-measure p99 before attributing a gain. |
| 5 | Language-sync timer copied every document while typing | The timer called `value()` on untouched LSP buffers | **Fixed in the patch.** Queue changed IDs once per interval. A tab move keeps the ID and a closed tab drops out. Benchmark pending. |
| 6 | Editor memory | Restoring hidden editors and copying UTF-8 input added allocations. | Allocate editors on use and reuse UTF-8 storage. Measure final defaults and memory after visiting every tab. |

### Features Zed has that QStar lacks

Checked against Zed's docs and the Zed 1.33 app itself. The notebook row said "Yes" for Zed until 24 December 2026; its stable version has no notebook editor yet.

| Feature | Zed | QStar now | Plan |
|---|---|---|---|
| Multibuffers: edit search results, references and problems together | Yes | Snapshot editing in the patch | Verify keyboard undo, split views, the references picker and the Problems button end to end. |
| Helix keys | Partial | Selection-first preview | Expand motions, multiple selections, macros and text objects. |
| AI agent panel | Multi-step tools | Chat, inline suggestions and reviewed multi-file proposals | Add multi-step tool handling with explicit permissions and audit history. |
| Extension gallery | Yes | Searchable offline gallery in the patch, plus Git URLs | Add a maintained external catalogue, review and updates. |
| Collaboration and presence | Yes | Participant list and opt-in following of the shared line in the active file | Test two clients, wrapping and folding. Add channels and cross-file following. |
| Voice calls and screen sharing | Yes | No | Evaluate infrastructure, permissions and call controls. |
| Notebook editor (.ipynb) | Planned ([roadmap](https://zed.dev/roadmap)); `# %%` cells in code files run ([REPL](https://zed.dev/docs/repl)) | Yes, for Python | |
| Markdown preview, image viewer, SVG preview | Yes | Yes (Markdown, images, Office files) | |
| Dev containers | Partial ("still in development") | Yes, without Docker Compose or Features | Add Compose and Features. |
| Debugger, Git (stage hunks, blame, conflicts), remote SSH, tasks, Vim, snippets, project search/replace, minimap, outline, breadcrumbs, sticky scroll | Yes | Yes | |

### QStar capabilities worth preserving

The HTTP client, browser, Live Server, Office previews, Settings Sync, interface translations, accessibility support, test at cursor, Unreal Engine C++, file comparison, Code Runner, built-in extensions and spell checking are part of QStar's value. Verify equivalent current Zed workflows before claiming exclusivity.

## Implementation and verification log

This patch builds on the uncommitted work in `feature-pack` at `9d6f8b2`. The original checkout already contained the incremental LSP sender, scroll invalidation changes, startup tracing, comparison scripts and multibuffer text model. The results in section 2 predate this patch. The paired trials above cover a smaller workload than the full suite in section 1.

### Changes in this patch

- **Language services.** `src/workspace.rs` collects changed tab IDs for the existing timer. `src/lsp.rs` avoids replacing the complete cached string on incremental updates. Full-sync servers keep their existing protocol.
- **Editable results.** In Find in Files or Problems, choose **Edit in one tab**. The references picker also offers **Edit references in one tab**. Edit below the headings. ⌘S saves changed files, Save All includes result tabs and ⌥Enter jumps to the source. The headings keep their opening line numbers to preserve undo. Jumps use updated offsets after a save. Save source tabs before opening results.
- **Write protection.** `src/workspace_multibuffer.rs` groups canonical paths, limits source snapshots to 24 MiB per result tab and rejects files outside the workspace. It checks for unsaved source edits, invalid headings, changed bytes and encoding failures. It stages all writes first and checks each file again before replacement. Clean open editors refresh after saving. Saves also update local history and Git status.
- **Offline extensions.** In the command palette, choose **Extensions → Browse Gallery**. Select JSON Tools, Line Tools, Base64 or Text Stats and press Enter. Run the installed commands from the palette on a selection or a whole document. Transforms open a separate output tab. Statistics appear in a notification. These four tools need no download or shell. Existing Git installation remains available.

### Performance and feature work on 21 December

- **Session restore.** Build the strip once, keep pinned ordering and load the active editor. Selecting or moving a deferred tab loads it through the normal opener. Closing a tab skips unreadable neighbours. Existing recovery can still open a file to restore unsaved edits. Skip redundant session writes when the paths and active tab are unchanged.
- **Startup and memory.** Read settings concurrently with platform initialisation and apply them before drawing. Register the selected built-in palette and Orion fallback. The gallery reads swatches from the other palettes. User themes remain available. UTF-8 input reuses its file allocation. Binary previews release the unused tail. Large breadcrumb scans run on a shared text snapshot in the background. Changing tabs or editing cancels the old result.
- **Editing.** Choose **Helix → Toggle Selection Mode (Preview)** in the palette or enable it in Settings. Use `w`, `b`, `e`, `x` or `%` to select, then `d`, `c` or `y`. Use `v` to extend, `i` to type and Escape to leave Insert. Vim and Helix are mutually exclusive. Normal mode no longer reads the system clipboard on each movement.
- **Live Share.** Choose **Share My File and Cursor Line** in the session menu. A participant with the same shared document active can choose **Follow**. Only the viewport scrolls, leaving the local selection intact. No peer-supplied file opens. Sharing is off until enabled for that session. Scrolling uses a line-height estimate, so folded or wrapped files need further testing.
- **Reviewed AI edits.** With an existing AI provider enabled, open editable results, enter a request and choose **Suggest edits**. This sends the prompt, conversation and included excerpts to that provider. Inspect the response, then choose **Apply to unsaved tab** or **Discard**. The active tab and its contents must match the original. Only exact, unique, non-overlapping replacements within known headings are accepted. The limits are 200,000 bytes of source and 64 edits. Undo or save through the normal conflict checks. No shell commands run.
- **Comparison tools.** Preserve rejected runs, require a fresh prefix and identify the launched process by PID. Count every key within its phase, including long delays. Read the footprint of the actual rust-analyzer process. The report requires three complete paired rounds with six foreground checks, correct window geometry and the expected inputs. A synthetic test checks rejection of incomplete data. The shell scripts passed syntax checks. The GUI harness still needs a complete run.

### QStar-only measurements

Three launches per condition used the generated Rust project with the cursor at line 1. The baseline already included the first multibuffer and language-sync patch. The experimental configuration used deferred tabs, selected palette registration, background scans and the terminal disabled. The subsequent working build starts the terminal on demand and overlaps settings I/O. These differences prevent a direct attribution to any single change.

| Median of three | Earlier QStar | Experiment | Change |
|---|---:|---:|---:|
| Restore one tab | 76.55 ms | 69.98 ms | 8.6% less time |
| Restore 21 tabs | 96.23 ms | 66.81 ms | 30.6% less time |
| One tab, editor footprint | 208.42 MiB | 204.83 MiB | 1.7% lower |
| 21 tabs, editor footprint | 252.99 MiB | 203.75 MiB | 19.5% lower |
| One tab, main to next frame callback | 2,967 ms | 3,230 ms | 8.9% slower |
| 21 tabs, main to next frame callback | 4,950 ms | 2,618 ms | 47.1% faster |

The restore interval runs from entry to exit of `restore_tabs`. The callback includes startup and scheduling and differs from the GPUI first-frame metric in section 2. The macOS kernel supplied the editor's physical footprint after a 4.5-second timer. Child processes are excluded. Each 21-tab experiment started with one materialised editor. Opening `extra8.rs` then matched the disk contents in all three runs. Full startup was noisy. One baseline run spent more than 57 seconds between font and theme setup. The additional timestamps placed most of the experimental delay before settings finished loading. The exact reason for that delay remains unresolved.

| Configuration | Restore ms, in run order | Editor MiB | Callback ms |
|---|---|---|---|
| Earlier, 1 | 104.22, 76.55, 72.02 | 236.77, 187.19, 208.42 | 2666.08, 2967.26, 13676.08 |
| Experiment, 1 | 71.57, 69.98, 68.82 | 204.83, 155.77, 205.20 | 2585.91, 3453.08, 3229.91 |
| Earlier, 21 | 83.67, 96.23, 169.54 | 252.99, 258.36, 231.81 | 57782.53, 4950.45, 3273.18 |
| Experiment, 21 | 66.81, 76.03, 57.09 | 156.58, 207.64, 203.75 | 2618.31, 2540.49, 4189.29 |

The earlier pilot without selected palette registration had only one sample per size. One tab took 53.23 ms to restore with 252.11 MiB, and 21 took 78.72 ms with 254.00 MiB. Those samples are separate from the repeated experiment.

**Edit-range calculation.** An optimised Rust harness compared both `changed_span` implementations on 264 single-byte insertions near the middle of the 406,655-byte fixture. Every returned range matched. After one warm-up and seven alternating timed batches, median batch time fell from 40.600 to 2.399 ms. This measures only range calculation. It excludes rendering, typing latency and language-server work.

**Future runs.** Keep just the reference and one working build. Archive raw measurements, settings, source revision, screenshots and recordings before reusing either. Retain default animations, glass, highlighting, minimap and sticky scroll. Exercise the terminal on demand. Check frame-time tails as well as medians.

### Checks on this build

| Check | Observed result |
|---|---|
| macOS release build and host all-targets check | Passed |
| Windows GNU cross-check, all targets | Passed compilation. No Windows runtime test. |
| GPUI input tests in release mode | 511 passed during the earlier pass. The underlying GPUI input sources are unchanged. |
| New tests | Eight passed across UTF-8 storage reuse, startup defaults, Helix selection, following and multi-file proposals. |
| Focused release tests for LSP, result tabs, sync queue and gallery | 28 passed, including clangd and Python language-server tests, multibyte and CRLF changes, edits across two files, conflict refusal and reapplying the original text after save |
| Complete release suite | 310 passed, 12 failed, 9 ignored. The same 12 failures occurred before this pass. Seven Live Share tests, three updater tests and Live Server reported permission failures. Single-instance forwarding failed its assertion. |
| Native QStar capture build, isolated JavaScript fixtures | Search found three files. Saving changed Baku, Monza and Suzuka from laps 17/12/24 to 19/15/26. The already-open Baku tab showed 19. A second save proposed 22/18 after an external Monza edit to 21. QStar refused the save. Disk still held 19/21/26. Jump to Source opened Monza. |

### Remaining limits

A result tab is a snapshot. Reopen it to refresh stale results. A failure during the final replacements can leave earlier files saved. The notification reports how many succeeded. Replacement preserves ordinary permissions but can change file identity and extended metadata. Staging and saving still run on the UI thread. Measure large result sets and check the interaction with remote editing, undo and recovery before release.

The demo drove the search, edit, save and jump handlers using isolated files. It did not test keyboard dispatch or measure latency. Reel 5 now uses Pulsar Orbit with a gentler build-up and reduced bass. All 324 picture frames were preserved. Reel 6 uses Eclipse. Both exports retain the original 1080 × 1920 picture and add 48 kHz stereo AAC.

The quiet-machine comparison, GUI self-tests, language-server matrix, split-pane checks, actual provider calls and live two-client cursor tests remain outstanding. No changes were made to animation timing, rendering cadence or visual effects. Smoothness still needs a frame-time check.

## 4. What has to be tested before any claim

1. Run the full test (section 1) on a quiet machine: 3+ valid rounds, for the current QStar and for each fix.
2. Run QStar's own tests:
   - `cargo test --release`
   - the gpui-base input tests (`cd vendor/gpui-base && cargo test --release --features test-support --lib input::`)
   - every `qstar --selftest-*`
   - the Windows check (`cargo check --target x86_64-pc-windows-gnu --all-targets`)
3. Language servers after the incremental-sync change:
   - typing, completion, rename, formatting and diagnostics with rust-analyzer, clangd, pyright and typescript-language-server;
   - a file with CRLF line endings and one with emoji or CJK text, checking that diagnostics land on the right characters.
4. Scrolling fix: breadcrumbs and the outline highlight still follow the cursor (moving into a new function, out of it, into a test), in one pane and in a split.
5. Multibuffers:
   - edit, add and delete lines in excerpts from several files, save, and check each file;
   - refuse a save when a file changed underneath, or when a heading was edited;
   - undo after saving;
   - open files see the change.
6. Publish nothing (README, site, release notes) until steps 1–5 pass. Then publish every number from step 1, wins and losses alike.
7. v1.0 only once QStar is ahead of or level with Zed on step 1, has the features above, and all tests pass.
