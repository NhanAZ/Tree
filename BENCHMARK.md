# Tree on a live Windows NTFS drive

## Saved index and background refresh

A release build ran twice as a regular user on the same live system drive. The application used an isolated empty cache folder for the first launch. The process was closed completely before the second launch. Both scans used directory enumeration with live updates enabled. The scan included about 2.51 million files and 413,000 directories, with 285 skipped entries.

| In-app measurement | Elapsed |
| --- | ---: |
| Initial scan without a saved index | 11.44 s |
| Index available for browsing after relaunch | 0.61 s |
| Background verification complete, measured from the same relaunch | 8.30 s |

The saved file was 133,306,565 bytes (127.1 MiB). The relaunch process had a working set of about 280 MiB after refresh and a peak of about 502 MiB during this session. The timer starts when Tree begins loading the location. Process startup and window creation are outside that timer. Windows filesystem caches were warm from previous tests. This is one launch pair, with no controlled cold boot or claim about other hardware. A reported wait of more than 200 seconds was not reproduced.

The separate release test harness measured 7.10 s for a full directory scan before the changes. Two full scans after the changes took 7.58 s and 7.26 s. Reloading their saved indexes including validation, aggregation and sorting took 0.63 s and 0.61 s. Saving in the background took 2.17 s and 0.11 s respectively. The practical gain comes from reusing the index. These measurements do not establish a speedup for first-time directory enumeration. Run the regular-user `measure_scan` test described in the README to repeat the scan, save and reload measurements.

## Earlier elevated MFT benchmark

The median full-drive scan of `C:\` took **5.51 seconds** after optimization, down from **7.68 seconds**. That is a 28.3% decrease in this sample. The optimized runs covered approximately 1.88 million files and 394,000 directories each.

## Measurement

A local release-mode Rust harness ran the original and updated scanner on the same machine in one elevated process. All six runs opened the live volume read-only and reported `MFT=true`. The harness called the scanner directly, with no directory fallback. It timed opening the volume, reading the MFT, building the tree, aggregating sizes and ordering rows for browsing and search. These timings exclude UAC, GUI startup, rendering and subsequent search queries.

| Run | Version | MFT read and decode | Final aggregation and sorts | Total | Files | Folders |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | Original | 3.978 s | 0.197 s | 83.1683 s | 1,880,953 | 394,019 |
| 2 | Updated | 3.582 s | 0.153 s | 4.8333 s | 1,880,949 | 394,021 |
| 3 | Updated | 3.868 s | 0.147 s | 5.5527 s | 1,880,950 | 394,021 |
| 4 | Original | 3.400 s | 0.215 s | 6.5998 s | 1,880,950 | 394,024 |
| 5 | Original | 3.253 s | 0.196 s | 7.6819 s | 1,880,953 | 394,024 |
| 6 | Updated | 3.927 s | 0.363 s | 5.5081 s | 1,880,954 | 394,024 |

Total time also includes mapping records to parents, constructing the compact tree and releasing temporary scan data. Each run skipped 217 entries. Counts vary slightly because the system drive remained active.

## What changed

- The MFT path reserves space for nodes and names from the number of grouped entries. This reduces repeated allocations and copying while the decoded records are still live.
- The scanner checks invalid path characters with a byte pass and retains the Unicode replacement-character check.
- Once directory sizes are available, Rayon builds the per-directory order and global search order concurrently.

The first original run spent most of its time after MFT decoding. Its exact cause is unknown. The medians include this outlier. No cache flush or control of background activity was attempted. With only three runs per version, the result describes this machine and workload. Read and decode took 3.58–3.93 seconds in the updated runs and remains the largest measured cost.

The updated scanner used 168.5–169.0 MiB of resident memory immediately after indexing, excluding GPUI. The process-wide peak across both versions was 481 MiB. Median search times on the updated index were 18.96 ms for `kernel32`, 20.26 ms for `a` and 19.88 ms for `.dll`.

See the [build instructions](README.md#build-and-test) to repeat a strict MFT scan.
