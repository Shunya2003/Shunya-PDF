# ShunyaPDF 0.19.0 validation

The native Rust engine produced 4,052 exact matches across 4,071 pages in 396 PDFs (99.53%). The original set remained at 364 of 364 and the extended set rose to 3,688 of 3,707 (99.49%). One mixed Arabic and English page was fixed. No previously exact page regressed. The 19 outstanding pages include 12 in seven rejected documents and seven other text mismatches. No outstanding page differs only in whitespace.

The audit hashes UTF-8 text including all whitespace against the frozen PyMuPDF 1.26.6 reference and verifies the source hashes. Agreement with a reference does not imply human transcription accuracy. Both sets were used in development.

## Timings

Three rotated rounds on Linux x86-64. The original PDFs were merged for CLI timings, which include startup and output. A separate six-round alternating comparison checks v0.18 and v0.19 for identical text and Markdown on that merged input. The host is shared and results vary. The extended speed test uses the historical common subset of 349 files. One worker per engine. Batch extraction includes decoding returned page strings, with hash verification outside the timer. PyMuPDF runs in process on the extended set. Markdown compares each CLI's default output and checks repeatability per engine. Different engines can produce different formatting and output sizes.

Editing uses three 100-page documents per workload. One workload uses generated ReportLab pages. The other two repackage the first 300 original pages and the first 100 pages of each of the three longest extended timing documents. The same inputs go to each engine. Validation checks PyMuPDF text order, three split counts and 90-degree page rotation. It does not establish complete visual, annotation or metadata fidelity. PDFBlood 0.2.1 is an external comparator. Rendering and OCR were outside this run.

The original editing fixture contains signature objects. ShunyaPDF declined to edit it. The widgetfree19 script creates a separate copy of the same pages excluding interactive widgets, with the signature check still active. The original documents remain unchanged. Editing validation reuses text only for byte-identical outputs by SHA-256, outside the timer.

## Median seconds

| Operation | 0.19 | 0.18 | PDFBlood | PyMuPDF |
|---|---:|---:|---:|---:|
| Original text | 0.533 | 0.931 | 1.270 | 3.026 |
| Original Markdown | 0.692 | 0.597 | 2.478 | — |
| Extended text | 10.185 | 9.579 | 17.736 | 31.982 |
| Extended Markdown | 8.706 | 9.766 | 22.567 | — |
| Paired text | 0.534 | 0.746 | — | — |
| Paired Markdown | 0.744 | 0.647 | — | — |
| Original · merge | Signature guard | Signature guard | 0.324 | — |
| Original · rotate | Signature guard | Signature guard | 0.389 | — |
| Original · split | Signature guard | Signature guard | 0.552 | — |
| Original without widgets · merge | 0.453 | 0.355 | 0.224 | — |
| Original without widgets · rotate | 0.327 | 0.314 | 0.201 | — |
| Original without widgets · split | 0.459 | 0.648 | 0.391 | — |
| Extended · merge | 0.071 | 0.081 | 0.079 | — |
| Extended · rotate | 0.067 | 0.091 | 0.172 | — |
| Extended · split | 0.148 | 0.159 | 0.125 | — |
| Generated · merge | 0.019 | 0.121 | 0.032 | — |
| Generated · rotate | 0.049 | 0.029 | 0.024 | — |
| Generated · split | 0.021 | 0.037 | 0.062 | — |

A dash means unmeasured. Inputs and comparators are external. Raw timings and validation flags are in the versioned JSON files. The trials19 directory records intermediate measurements before the last editor changes and is excluded from reported medians. The HTML report lists individual editing runs, including variation on this shared host.


## Separate six-round editing comparison

Each engine occupies each position twice. All figures are medians in milliseconds. CPU time measures combined user and system time in the child process.

| Operation | 0.19 elapsed | 0.18 elapsed | PDFBlood elapsed | 0.19 CPU | 0.18 CPU | PDFBlood CPU |
|---|---:|---:|---:|---:|---:|---:|
| Original¹ · merge | 257 | 559 | 268 | 256 | 559 | 273 |
| Original¹ · rotate | 296 | 403 | 209 | 296 | 400 | 216 |
| Original¹ · split | 562 | 746 | 405 | 560 | 745 | 420 |
| Extended · merge | 80 | 86 | 100 | 78 | 85 | 99 |
| Extended · rotate | 70 | 96 | 136 | 67 | 95 | 146 |
| Extended · split | 144 | 206 | 195 | 144 | 203 | 199 |

¹ Original copies exclude interactive widgets. All six runs per engine passed text, order and operation-specific checks.

In the six-round check v0.19 was faster at the median than v0.18 across all six real editing cases and PDFBlood on four of six. In the three-round run v0.19 led PDFBlood in two cases. Rankings changed for original merge and extended split. Both experiments favored PDFBlood for original rotation and splitting. The performance goal remains open on those operations. Relative to v0.18, original Markdown and extended text also took longer in the extraction comparison.
